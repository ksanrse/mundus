use super::super::current_ready_peer;
use super::server_session_cleanup::finish_rejected_session;
use super::server_session_host::ServerSessionHostAdapter;
use super::*;
use ::sync::server_session::{ConnectedServerSessionDriver, ConnectedServerSessionHost};
use tokio::sync::oneshot;

struct ServerPeerOutboundGuard {
    storage: Arc<dyn SyncRuntimeStorage>,
    peers: Arc<Mutex<HashMap<usize, PeerState>>>,
    peer_id: usize,
}

#[async_trait::async_trait]
impl ::domain::sync_contracts::session_io::SessionOutboundGuard for ServerPeerOutboundGuard {
    async fn allow(&self, message: &LanSyncMessage) -> bool {
        let ready_peer = if ::domain::sync_contracts::wire::requires_registry_admission(message) {
            current_ready_peer(self.storage.as_ref(), &self.peers, self.peer_id).await
        } else {
            None
        };
        !(::domain::sync_contracts::wire::requires_registry_admission(message)
            && ready_peer.is_none())
    }
}

impl ServerPeerOutboundGuard {
    fn new(
        storage: Arc<dyn SyncRuntimeStorage>,
        peers: Arc<Mutex<HashMap<usize, PeerState>>>,
        peer_id: usize,
    ) -> Self {
        Self {
            storage,
            peers,
            peer_id,
        }
    }
}

impl SyncServer {
    /// Start the WS server on an explicit bind address for embedders and tests.
    /// Returns the bound address, so a caller may ask for port 0.
    pub async fn start_with_addr(
        &self,
        space_id: &str,
        device_id: &str,
        device_name: Option<&str>,
        own_addresses: Option<Vec<String>>,
        bind_addr: &str,
    ) -> Result<std::net::SocketAddr, String> {
        *self.space_id.write().await = space_id.to_string();
        *self.device_id.write().await = device_id.to_string();
        if let Some(name) = device_name {
            *self.device_name.write().await = name.to_string();
        }
        if let Some(addrs) = own_addresses {
            *self.own_addresses.write().await = addrs;
        }

        // Load known peers and evict stale self-references.
        self.load_known_peers().await?;
        self.purge_self_peers().await?;

        let listener = ::net::websocket::Listener::bind(bind_addr)
            .await
            .map_err(|e| format!("Failed to bind {bind_addr}: {e}"))?;
        let bound = listener
            .local_addr()
            .map_err(|e| format!("Failed to read the address bound for {bind_addr}: {e}"))?;

        eprintln!("{TAG} Server listening on {bind_addr}");

        let (shutdown_tx, mut shutdown_rx) = mpsc::channel::<()>(1);
        *self.shutdown_tx.lock().await = Some(shutdown_tx);

        let peers = self.peers.clone();
        let storage = self.storage.clone();
        let space_id = self.space_id.clone();
        let device_id = self.device_id.clone();
        let device_name = self.device_name.clone();
        let own_addresses = self.own_addresses.clone();
        let auth_secret = self.auth_secret.clone();
        let task_merge_bootstrap_v2 = self.task_merge_bootstrap_v2;
        let enable_automerge_sync = self.enable_automerge_sync;
        let known_peer_records = self.known_peer_records.clone();
        let on_change = self.on_change.clone();
        let on_peer_connect = self.on_peer_connect.clone();
        let on_peer_disconnect = self.on_peer_disconnect.clone();
        let on_new_peer_discovered = self.on_new_peer_discovered.clone();
        let on_registry_events = self.on_registry_events.clone();
        let next_peer_id = self.next_peer_id.clone();
        let conn_tasks = self.conn_tasks.clone();
        let transport_tasks = self.transport_tasks.clone();
        let session_host: Arc<dyn ConnectedServerSessionHost> =
            Arc::new(ServerSessionHostAdapter {
                peers: peers.clone(),
                known_peer_records: known_peer_records.clone(),
                storage: storage.clone(),
                device_id: device_id.clone(),
                own_addresses: own_addresses.clone(),
                on_peer_connect: on_peer_connect.clone(),
                on_registry_events: on_registry_events.clone(),
                on_change: on_change.clone(),
                on_new_peer_discovered: on_new_peer_discovered.clone(),
            });
        let (accept_ready_tx, accept_ready_rx) = oneshot::channel();

        // Ping ticker shares the accept task: a separate ping task had no
        // shutdown path and leaked (plus duplicated pings) on every restart.
        let accept_task = crate::task_set::spawn(async move {
            let mut ticker = interval(Duration::from_millis(PING_INTERVAL_MS));
            ticker.tick().await;
            let _ = accept_ready_tx.send(());
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let sessions = {
                            let peers_guard = peers.lock().await;
                            for peer in peers_guard.values() {
                            if peer.is_ready() {
                                let ts = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_millis() as u64;
                                let _ = peer.tx.try_send(LanSyncMessage::Ping { ts });
                            }
                            }
                            peers_guard
                                .values()
                                .filter(|peer| peer.is_ready())
                                .map(|peer| peer.session.clone())
                                .collect::<Vec<_>>()
                        };
                        for session in sessions {
                            let _ = session.try_send(
                                ::sync::server_session::ServerSessionIntent::WakeCommittedFeed,
                            );
                            let _ = session.try_send(
                                ::sync::server_session::ServerSessionIntent::WakeTaskMerge,
                            );
                        }
                    }
                    result = listener.accept() => {
                        match result {
                            Ok((ws_stream, _)) => {
                                let ordering = std::sync::atomic::Ordering::Relaxed;
                                let peer_id = next_peer_id.fetch_add(1, ordering);

                                let outbound_guard = Arc::new(ServerPeerOutboundGuard::new(
                                    storage.clone(),
                                    peers.clone(),
                                    peer_id,
                                ));
                                let mut session_io =
                                    match ::net::websocket::session_io_with_guard(
                                        ws_stream,
                                        Some(outbound_guard),
                                    ) {
                                    Ok(session_io) => session_io,
                                    Err(error) => {
                                        eprintln!(
                                            "{TAG} could not start peer transport: {error:?}"
                                        );
                                        continue;
                                    }
                                };
                                if let Some(transport_task) = session_io.take_transport_task() {
                                    track_task(&transport_tasks, transport_task);
                                }
                                let session_sender = session_io.sender();
                                let tx = PeerMessageSender::session(session_sender.clone());
                                let hello_request =
                                    ::sync::server_session::ResponderHelloRequest {
                                        device_id: device_id.read().await.clone(),
                                        device_name: device_name.read().await.clone(),
                                        space_id: space_id.read().await.clone(),
                                        addresses: own_addresses.read().await.clone(),
                                        auth_secret: auth_secret.read().await.clone(),
                                        task_merge_bootstrap_v2,
                                        automerge_sync_v1: enable_automerge_sync,
                                        platform: Some(::net::host::local_platform()),
                                        app_version: ::net::host::app_version(),
                                    };
                                let (session, mut session_driver, mut activation) =
                                    match ConnectedServerSessionDriver::channel(
                                        std::num::NonZeroUsize::new(64)
                                            .expect("session intent capacity is nonzero"),
                                        hello_request,
                                        storage.clone(),
                                        session_host.clone(),
                                    ) {
                                        Ok(session) => session,
                                        Err(error) => {
                                            eprintln!(
                                            "{TAG} session lease allocation failed: {error:?}"
                                            );
                                            let finish_result =
                                                finish_rejected_session(session_io, &session_sender)
                                                    .await;
                                            if let Err(finish_error) = finish_result {
                                                eprintln!(
                                                    "{TAG} rejected peer shutdown: {:?}",
                                                    finish_error
                                                );
                                            }
                                            continue;
                                        }
                                    };
                                let peer_state = PeerState {
                                    session: session.clone(),
                                    tx: tx.clone(),
                                };
                                let activated = {
                                    let mut peers = peers.lock().await;
                                    peers.insert(peer_id, peer_state);
                                    if let Err(error) = activation.activate() {
                                        peers.remove(&peer_id);
                                        eprintln!(
                                            "{TAG} could not activate peer session: {error:?}"
                                        );
                                        false
                                    } else {
                                        true
                                    }
                                };
                                if !activated {
                                    let finish_result =
                                        finish_rejected_session(session_io, &session_sender).await;
                                    if let Err(error) = finish_result {
                                        eprintln!(
                                            "{TAG} rejected peer shutdown: {:?}",
                                            error
                                        );
                                    }
                                    continue;
                                }

                                // Reader task
                                let peers_reader = peers.clone();
                                let on_peer_disconnect_reader = on_peer_disconnect.clone();

                                track_task(&conn_tasks, crate::task_set::spawn(async move {
                                    let result = session_driver
                                        .run_controlled(&mut session_io)
                                        .await;
                                    if let ::sync::server_session::DirectServerSessionEnd::Failed(
                                        error,
                                    ) = result
                                    {
                                        eprintln!("{TAG} peer session transport failed: {error}");
                                    }
                                    if let Err(error) = session_io.finish().await {
                                        eprintln!(
                                            "{TAG} peer transport shutdown failed: {error:?}"
                                        );
                                    }

                                    // Peer disconnected
                                    let mut peers_guard = peers_reader.lock().await;
                                    if let Some(peer) = peers_guard.remove(&peer_id) {
                                        if peer.is_ready() {
                                            let projection = peer.session.projection();
                                            let device_id =
                                                projection.device_id.unwrap_or_default();
                                            let device_name =
                                                projection.device_name.unwrap_or_default();
                                            eprintln!(
                                                "{TAG} Peer disconnected: {} ({})",
                                                device_name, device_id
                                            );
                                            let remaining = peers_guard
                                                .values()
                                                .filter(|p| p.is_ready())
                                                .count();
                                            drop(peers_guard);
                                            let disconnect_reader =
                                                on_peer_disconnect_reader.lock().await;
                                            if let Some(handler) = disconnect_reader.as_ref() {
                                                handler(device_id, remaining);
                                            }
                                        }
                                    }
                                }));
                            }
                            Err(e) => {
                                eprintln!("{TAG} Accept error: {e}");
                            }
                        }
                    }
                    _ = shutdown_rx.recv() => {
                        break;
                    }
                }
            }
        });
        *self.accept_task.lock().await = Some(accept_task);
        accept_ready_rx
            .await
            .map_err(|_| "Sync server stopped before accepting connections".to_owned())?;

        Ok(bound)
    }
}
