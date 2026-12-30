use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use domain::sync_contracts::transport::{SyncTransport, TransportEvent};
use domain::sync_contracts::wire::LanSyncMessage;
use iroh::endpoint::{presets, BindOpts};
use iroh::{Endpoint, RelayMode};
use tokio::sync::mpsc;

use super::connections::{handle_connection, ConnectionParams};
use super::relay_watch::spawn_relay_connectivity_watch;
use super::transport::IrohTransport;
use super::transport_types::{OutgoingMessage, MUNDUS_CORE_SYNC_ALPN};
use super::EndpointId;
use crate::sync_bind::SyncBind;

#[async_trait::async_trait]
impl SyncTransport for IrohTransport {
    /// Запускает транспорт: байндит `Endpoint`, поднимает accept-loop для
    /// входящих соединений и (если `config.peer_addr/peer_ticket`) dial-loop
    /// с экспоненциальным backoff.
    async fn start(&self, event_tx: mpsc::UnboundedSender<TransportEvent>) -> Result<(), String> {
        *self.events.lock().unwrap_or_else(|e| e.into_inner()) = Some(event_tx.downgrade());
        let relay_mode = self.config.relay_mode.clone().unwrap_or(RelayMode::Default);

        let mut builder = Endpoint::builder(presets::Minimal)
            .relay_mode(relay_mode)
            .alpns(vec![MUNDUS_CORE_SYNC_ALPN.to_vec()]);

        if let Some(secret_key) = self.config.secret_key.clone() {
            builder = builder.secret_key(secret_key);
        }

        // The builder comes pre-configured to bind 0.0.0.0 and [::]; in
        // loopback mode replace both per-family defaults with loopback
        // sockets so the endpoint never listens on a LAN interface. The
        // IPv6 bind is not required: hosts without an IPv6 stack must
        // still start.
        if self.config.bind == SyncBind::Loopback || self.config.bind_port.is_some() {
            let (v4, v6) = self.config.bind.iroh_bind_addrs();
            let v4 = self
                .config
                .bind_port
                .map(|port| SocketAddr::new(v4.ip(), port))
                .unwrap_or(v4);
            let v6 = self
                .config
                .bind_port
                .map(|port| SocketAddr::new(v6.ip(), port))
                .unwrap_or(v6);
            builder = builder
                .bind_addr(v4)
                .map_err(|e| format!("iroh transport: invalid bind {v4}: {e}"))?
                .bind_addr_with_opts(v6, BindOpts::default().set_is_required(false))
                .map_err(|e| format!("iroh transport: invalid bind {v6}: {e}"))?;
        }

        let endpoint = builder
            .bind()
            .await
            .map_err(|e| format!("iroh transport: endpoint bind failed: {e}"))?;

        let our_endpoint_id = endpoint.id();
        eprintln!(
            "[iroh] start: endpoint={our_endpoint_id} device={} role=listening",
            self.config.device_id
        );

        *self.endpoint.lock().unwrap_or_else(|e| e.into_inner()) = Some(endpoint.clone());

        // ── Relay connectivity watcher ───────────────────────────────────────
        // iroh's relay actor retries internally and warns per attempt — the
        // Engine filters those to error (runtime `init_tracing`), so one WARN
        // per up→down / down→up transition is the signal that survives.
        if let Some(watch_task) = spawn_relay_connectivity_watch(
            &endpoint,
            self.config.relay_mode.as_ref(),
            self.stop_rx.clone(),
        ) {
            self.track(watch_task);
        }

        // ── Accept-loop ───────────────────────────────────────────────────────
        // Каждое входящее соединение порождает `handle_connection(is_dialer=false)`.
        {
            let accept_endpoint = endpoint.clone();
            let accept_event_tx = event_tx.clone();
            let accept_registry = self.registry.clone();
            let accept_connections = self.connections.clone();
            let accept_connection_generation = self.connection_generation.clone();
            let mut accept_stop = self.stop_rx.clone();
            let out_tx = self.out_tx.clone();
            let hello = self.make_hello();
            let tasks = self.tasks.clone();

            self.track(tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = accept_stop.changed() => {
                            if *accept_stop.borrow() { return; }
                        }
                        incoming = accept_endpoint.accept() => {
                            let Some(incoming) = incoming else {
                                // Endpoint закрыт.
                                return;
                            };
                            let event_tx = accept_event_tx.clone();
                            let registry = accept_registry.clone();
                            let connections = accept_connections.clone();
                            let connection_generation = accept_connection_generation.clone();
                            let out_rx = out_tx.subscribe();
                            let stop_rx = accept_stop.clone();
                            let hello = hello.clone();

                            let connection_task = tokio::spawn(async move {
                                let conn = match incoming.await {
                                    Ok(conn) => conn,
                                    Err(e) => {
                                        eprintln!("[iroh] incoming connection failed: {e}");
                                        return;
                                    }
                                };
                                eprintln!(
                                    "[iroh] accepted incoming connection remote={}",
                                    conn.remote_id(),
                                );
                                handle_connection(ConnectionParams {
                                    conn,
                                    is_dialer: false,
                                    hello,
                                    out_rx,
                                    stop_rx,
                                    event_tx,
                                    registry,
                                    connections,
                                    connection_generation,
                                })
                                .await;
                            });
                            // Same synchronous stretch as the spawn — see
                            // `IrohTransport::track`.
                            tasks
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(connection_task);
                        }
                    }
                }
            }));
        }

        // ── Dial-loop (если задан peer) ───────────────────────────────────────
        // Подключается к пиру, запускает `handle_connection(is_dialer=true)`,
        // при разрыве переподключается с экспоненциальным backoff.
        if self.config.peer_addr.is_some() || self.config.peer_ticket.is_some() {
            let peer_addr = self.resolve_peer_addr()?;
            eprintln!(
                "[iroh] start: dialing peer={} device={}",
                peer_addr.id, self.config.device_id
            );
            let dial_endpoint = endpoint.clone();
            let dial_event_tx = event_tx.clone();
            let dial_registry = self.registry.clone();
            let dial_connections = self.connections.clone();
            let dial_connection_generation = self.connection_generation.clone();
            let dial_suppressed = self.suppressed_endpoints.clone();
            let mut dial_stop = self.stop_rx.clone();
            let out_tx = self.out_tx.clone();
            let hello = self.make_hello();

            self.track(tokio::spawn(async move {
                let mut backoff_secs: u64 = 1;

                loop {
                    // Проверяем stop до попытки коннекта.
                    if *dial_stop.borrow() {
                        return;
                    }
                    // A declined/cancelled pairing suppresses the endpoint:
                    // redialing would just re-trigger the consent prompt.
                    if dial_suppressed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .contains(&peer_addr.id)
                    {
                        return;
                    }

                    eprintln!(
                        "[iroh] dial attempt peer={} (retry_in={backoff_secs}s if fail)",
                        peer_addr.id
                    );
                    match dial_endpoint
                        .connect(peer_addr.clone(), MUNDUS_CORE_SYNC_ALPN)
                        .await
                    {
                        Err(e) => {
                            eprintln!(
                                "[iroh] connect to peer={} failed: {e}; retry in {backoff_secs}s",
                                peer_addr.id
                            );
                            tokio::select! {
                                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                                _ = dial_stop.changed() => {
                                    if *dial_stop.borrow() { return; }
                                }
                            }
                            backoff_secs = (backoff_secs * 2).min(60);
                        }
                        Ok(conn) => {
                            eprintln!("[iroh] connected to peer={}", conn.remote_id());
                            backoff_secs = 1; // сбрасываем backoff при успехе
                            let out_rx = out_tx.subscribe();
                            let stop_rx = dial_stop.clone();
                            handle_connection(ConnectionParams {
                                conn,
                                is_dialer: true,
                                hello: hello.clone(),
                                out_rx,
                                stop_rx,
                                event_tx: dial_event_tx.clone(),
                                registry: dial_registry.clone(),
                                connections: dial_connections.clone(),
                                connection_generation: dial_connection_generation.clone(),
                            })
                            .await;

                            // handle_connection вернулась — соединение закрыто.
                            // Переподключаемся с backoff (если не остановлены).
                            if *dial_stop.borrow() {
                                return;
                            }
                            tokio::select! {
                                _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {}
                                _ = dial_stop.changed() => {
                                    if *dial_stop.borrow() { return; }
                                }
                            }
                            backoff_secs = (backoff_secs * 2).min(60);
                        }
                    }
                }
            }));
        }

        Ok(())
    }

    /// Ставит сообщение в broadcast-канал исходящих. Все активные соединения
    /// получат его через свои `out_rx`. Если подписчиков нет (соединение ещё
    /// не установлено), сообщение молча дропается: pre-connect live-changes
    /// будут скомпенсированы VersionVector обменом при (ре)коннекте.
    fn send(&self, msg: LanSyncMessage) -> Result<(), String> {
        let _ = self.out_tx.send(OutgoingMessage {
            target: None,
            msg,
            completion: None,
        });
        Ok(())
    }

    /// Останавливает транспорт: сигналит фоновым задачам, закрывает
    /// `Endpoint` (это будит `accept()` и рвёт чтение в reader-тасках), затем
    /// abort+join всего зарегистрированного.
    async fn stop(&self) {
        let _ = self.stop_tx.send(true);
        // Закрываем endpoint явно — это разбудит accept_endpoint.accept().
        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(ep) = endpoint {
            ep.close().await;
        }
        // Drain in a loop: a task aborted before its first poll never runs,
        // but an aborted accept iteration could have spawned a connection
        // task between our drain and its own abort — sweep until empty.
        loop {
            let tasks: Vec<tokio::task::JoinHandle<()>> = self
                .tasks
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain(..)
                .collect();
            if tasks.is_empty() {
                break;
            }
            for task in &tasks {
                task.abort();
            }
            for task in tasks {
                let _ = task.await;
            }
        }
    }
}

fn parse_transport_key(transport_public_key: &str) -> Result<EndpointId, String> {
    transport_public_key
        .parse()
        .map_err(|_| "iroh transport key is not an endpoint id".to_string())
}

#[async_trait::async_trait]
impl domain::sync_contracts::transport::PeerSessionTransport for IrohTransport {
    async fn send_to(&self, device_id: &str, msg: LanSyncMessage) -> Result<(), String> {
        let target = self
            .registry
            .data_ready_endpoint(device_id)
            .ok_or_else(|| "iroh addressed peer is not data-ready".to_string())?;
        let target = parse_transport_key(&target)?;
        if !matches!(
            &msg,
            LanSyncMessage::TaskMergeBatch { .. }
                | LanSyncMessage::TaskMergeBatchAck { .. }
                // Management frames ride the same addressed channel; the
                // kernel only ever sends them to peers that negotiated
                // mgmt_v1.
                | LanSyncMessage::MgmtRequest { .. }
                | LanSyncMessage::MgmtResponse { .. }
        ) {
            return Err("iroh send_to only supports addressed messages".into());
        }
        let (completion_tx, completion_rx) = tokio::sync::oneshot::channel();
        self.out_tx
            .send(OutgoingMessage {
                target: Some(target),
                msg,
                completion: Some(Arc::new(std::sync::Mutex::new(Some(completion_tx)))),
            })
            .map_err(|_| "iroh addressed peer is not connected".to_string())?;
        tokio::time::timeout(Duration::from_secs(5), completion_rx)
            .await
            .map_err(|_| "iroh addressed writer timed out".to_string())?
            .map_err(|_| "iroh addressed writer stopped".to_string())?
    }

    fn bind_peer_for_control(
        &self,
        device_id: &str,
        transport_public_key: &str,
    ) -> Result<(), String> {
        parse_transport_key(transport_public_key)?;
        if self
            .registry
            .bind_peer_for_control(device_id, transport_public_key)
        {
            Ok(())
        } else {
            Err("iroh transport identity does not match peer endpoint".into())
        }
    }

    fn mark_peer_data_ready(
        &self,
        device_id: &str,
        transport_public_key: &str,
    ) -> Result<(), String> {
        parse_transport_key(transport_public_key)?;
        if self
            .registry
            .mark_data_ready(device_id, transport_public_key)
        {
            Ok(())
        } else {
            Err("iroh peer binding is not ready for data admission".into())
        }
    }

    async fn send_to_transport_peer(
        &self,
        transport_public_key: &str,
        msg: LanSyncMessage,
    ) -> Result<domain::sync_contracts::transport::AddressedSendOutcome, String> {
        if !matches!(
            msg,
            LanSyncMessage::PairingRejected { .. }
                | LanSyncMessage::PairingAccepted { .. }
                | LanSyncMessage::RegistrySyncStart { .. }
                | LanSyncMessage::RegistryEventsPage { .. }
                | LanSyncMessage::RegistrySyncReady { .. }
                | LanSyncMessage::RegistryEventUpdate { .. }
                | LanSyncMessage::SyncPolicy { .. }
                | LanSyncMessage::VersionVector { .. }
        ) {
            return Err("iroh transport-key send only supports addressed messages".into());
        }
        let endpoint_id = parse_transport_key(transport_public_key)?;
        // Await the write: the caller (decline) closes the connection right
        // after, so a fire-and-forget rejection would be lost.
        let (completion_tx, completion_rx) = tokio::sync::oneshot::channel();
        if self
            .out_tx
            .send(OutgoingMessage {
                target: Some(endpoint_id),
                msg,
                completion: Some(Arc::new(std::sync::Mutex::new(Some(completion_tx)))),
            })
            .is_err()
        {
            return Ok(domain::sync_contracts::transport::AddressedSendOutcome::PeerOffline);
        }
        tokio::time::timeout(Duration::from_secs(5), completion_rx)
            .await
            .map_err(|_| "iroh addressed writer timed out".to_string())?
            .map_err(|_| "iroh addressed writer stopped".to_string())?
            .map(|()| domain::sync_contracts::transport::AddressedSendOutcome::Sent)
    }

    fn unbind_peer(&self, device_id: &str) -> Result<(), String> {
        self.registry.unbind_peer(device_id);
        Ok(())
    }

    fn disconnect_peer(
        &self,
        device_id: &str,
    ) -> Result<domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        let Some(endpoint) = self.registry.endpoint_id_for(device_id) else {
            return Ok(domain::sync_contracts::transport::PeerDisconnectOutcome::AlreadyOffline);
        };
        self.disconnect_transport_peer(&endpoint)
    }

    fn disconnect_transport_peer(
        &self,
        transport_public_key: &str,
    ) -> Result<domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        // Deliberate cut: also stop the dial loop from bringing this
        // endpoint back (declined/cancelled pairing, «Отключить»).
        self.suppressed_endpoints
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(parse_transport_key(transport_public_key)?);
        self.drop_transport_peer(transport_public_key)
    }

    fn drop_transport_peer(
        &self,
        transport_public_key: &str,
    ) -> Result<domain::sync_contracts::transport::PeerDisconnectOutcome, String> {
        let endpoint_id = parse_transport_key(transport_public_key)?;
        let conn = self
            .connections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&endpoint_id)
            .map(|(_, connection)| connection);
        match conn {
            Some(conn) => {
                conn.close(0u32.into(), b"peer removed");
                // Its connection task no longer finds it in the map and stays
                // silent, so the session learns about the end from here.
                let device_id = self.registry.device_id_for(transport_public_key);
                let events = self.events.lock().unwrap_or_else(|e| e.into_inner());
                let events = events.as_ref().and_then(|weak| weak.upgrade());
                if let (Some(device_id), Some(events)) = (device_id, events) {
                    let _ = events.send(TransportEvent::Disconnected { device_id });
                }
                self.registry.remove_endpoint(transport_public_key);
                Ok(domain::sync_contracts::transport::PeerDisconnectOutcome::PeerClosed)
            }
            None => {
                self.registry.remove_endpoint(transport_public_key);
                Ok(domain::sync_contracts::transport::PeerDisconnectOutcome::AlreadyOffline)
            }
        }
    }
}
