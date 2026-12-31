use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use domain::sync_contracts::protocol_negotiation::{
    compute_hello_auth_hmac, generate_auth_nonce, normalize_auth_secret, ProtocolOffer,
};
use domain::sync_contracts::wire::{LanSyncMessage, PROTOCOL_VERSION};
use iroh::{Endpoint, RelayMode};
use tokio::sync::{broadcast, watch};

use super::config::{from_pairing_ticket, ticket_string, IrohConfig};
use super::registry::DeviceRegistry;
use super::transport_types::{OutgoingMessage, OUTGOING_BROADCAST_CAPACITY};
use super::{EndpointAddr, EndpointId};

pub struct IrohTransport {
    pub(super) config: IrohConfig,
    /// Запущенный `Endpoint` после `start()`. `None` до старта.
    pub(super) endpoint: Mutex<Option<Endpoint>>,
    /// Broadcast-канал исходящих сообщений — `send()` кладёт сюда, каждая
    /// активная connection-задача подписывается и пишет в свой QUIC bi-стрим.
    pub(super) out_tx: broadcast::Sender<OutgoingMessage>,
    /// Shutdown watch channel. `true` = нужно остановиться.
    pub(super) stop_tx: watch::Sender<bool>,
    pub(super) stop_rx: watch::Receiver<bool>,
    /// Шаг 3: device_id ↔ EndpointId реестр, заполняется по входящим Hello.
    pub(super) registry: Arc<DeviceRegistry>,
    /// Live connections by remote endpoint so «Отключить» can actually
    /// close the QUIC link, not just evict the peer's auth state.
    pub(super) connections: Arc<Mutex<HashMap<EndpointId, (u64, iroh::endpoint::Connection)>>>,
    pub(super) connection_generation: Arc<std::sync::atomic::AtomicU64>,
    /// Endpoints we deliberately cut (`disconnect_transport_peer`) — the
    /// dial loop must not resurrect them on its own: a declined or
    /// cancelled pairing attempt would re-prompt the responder forever.
    pub(super) suppressed_endpoints: Arc<Mutex<std::collections::HashSet<EndpointId>>>,
    /// The session's event channel, for the ends of connections this side
    /// cuts itself. Weak, so it does not keep the channel open after `stop()`.
    pub(super) events: Mutex<
        Option<
            tokio::sync::mpsc::WeakUnboundedSender<
                domain::sync_contracts::transport::TransportEvent,
            >,
        >,
    >,
    /// Every spawned task (relay watch, accept loop, per-connection pumps) —
    /// aborted and joined by `stop()`.
    pub(super) tasks: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
    /// Additional peer addresses queued before `start()` (multi-peer mesh).
    pub(super) extra_peer_addrs: Mutex<Vec<EndpointAddr>>,
    /// Active per-peer dial-loop tasks, keyed by remote `EndpointId`.
    pub(super) dial_tasks: Arc<Mutex<HashMap<EndpointId, tokio::task::JoinHandle<()>>>>,
    /// The newest address known for each dialed peer. A refreshed ticket for
    /// the same endpoint replaces it, and the running dial-loop retries with
    /// the fresh address instead of holding the stale one forever.
    pub(super) peer_addrs: Arc<Mutex<HashMap<EndpointId, EndpointAddr>>>,
    /// Wakes dial-loops when a peer's address was refreshed.
    pub(super) peer_addrs_changed: Arc<tokio::sync::Notify>,
    /// Wakes idle dial-loops whenever an active connection closes.
    pub(super) connection_closed: Arc<tokio::sync::Notify>,
}

impl IrohTransport {
    pub fn new(config: IrohConfig) -> Self {
        let (out_tx, _) = broadcast::channel(OUTGOING_BROADCAST_CAPACITY);
        let (stop_tx, stop_rx) = watch::channel(false);
        IrohTransport {
            config,
            endpoint: Mutex::new(None),
            out_tx,
            stop_tx,
            stop_rx,
            registry: std::sync::Arc::new(DeviceRegistry::new()),
            connections: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
            connection_generation: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            suppressed_endpoints: std::sync::Arc::new(std::sync::Mutex::new(
                std::collections::HashSet::new(),
            )),
            events: Mutex::new(None),
            tasks: Arc::new(Mutex::new(Vec::new())),
            extra_peer_addrs: Mutex::new(Vec::new()),
            dial_tasks: Arc::new(Mutex::new(HashMap::new())),
            peer_addrs: Arc::new(Mutex::new(HashMap::new())),
            peer_addrs_changed: Arc::new(tokio::sync::Notify::new()),
            connection_closed: Arc::new(tokio::sync::Notify::new()),
        }
    }

    /// Queue additional peer addresses to dial once `start()` runs.
    pub fn with_peer_addrs(self, addrs: Vec<EndpointAddr>) -> Self {
        *self
            .extra_peer_addrs
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = addrs;
        self
    }

    /// Register a spawned task for `stop()`'s abort-and-join sweep. Spawn
    /// sites must push the handle in the same synchronous stretch as the
    /// `tokio::spawn` call — an abort only lands at the next await, so a
    /// task that has started but not yet registered would escape the join.
    pub fn track(&self, handle: tokio::task::JoinHandle<()>) {
        self.tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(handle);
    }

    /// Текущий снимок реестра device_id ↔ EndpointId (для тестов/диагностики).
    #[doc(hidden)]
    pub fn registry(&self) -> &DeviceRegistry {
        &self.registry
    }

    /// Тестовый хук: то же кодирование, что использует `our_ticket()`, но
    /// без необходимости поднимать реальный `Endpoint`.
    #[doc(hidden)]
    pub fn ticket_string_for_addr(addr: &EndpointAddr) -> String {
        ticket_string(addr)
    }

    /// Возвращает нашу ticket-строку — то, что нужно передать другому
    /// устройству для pairing. Требует, чтобы транспорт уже был запущен.
    ///
    /// BUG 2 FIX: `endpoint.online().await` может висеть ~50s на реальной сети
    /// (relay homing). Оборачиваем в 8-секундный таймаут. При таймауте логируем
    /// предупреждение и используем `endpoint.addr()` best-effort — прямые адреса
    /// могут сработать даже без relay homing. Не возвращаем ошибку: это не
    /// блокирующий путь. Relay homing может завершиться позже.
    pub async fn our_ticket(&self) -> Result<String, String> {
        let relay_disabled = matches!(self.config.relay_mode, Some(RelayMode::Disabled));
        if relay_disabled {
            let addr = self
                .endpoint_addr()
                .ok_or_else(|| "iroh transport: our_ticket() called before start()".to_string())?;
            return Ok(ticket_string(&addr));
        }

        let endpoint = self
            .endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| "iroh transport: our_ticket() called before start()".to_string())?;

        // Wait for relay homing with an 8-second timeout to avoid blocking
        // unrelated RPC calls (e.g. app_index.list_all)
        // which would time out at 30s if our_ticket() hangs here for ~50s.
        match tokio::time::timeout(Duration::from_secs(8), endpoint.online()).await {
            Ok(()) => {
                // Relay homing completed — addr now includes relay URL.
            }
            Err(_elapsed) => {
                eprintln!(
                    "[iroh] WARNING: endpoint.online() timed out after 8s; \
                     building ticket from best-effort local addr (relay homing may complete \
                     later)"
                );
            }
        }
        Ok(ticket_string(&endpoint.addr()))
    }

    /// Резолвит эффективный адрес пира: явный `peer_addr` имеет приоритет,
    /// иначе парсим `peer_ticket`.
    pub(super) fn resolve_peer_addr(&self) -> Result<EndpointAddr, String> {
        if let Some(addr) = self.config.peer_addr.clone() {
            return Ok(addr);
        }
        let ticket = self.config.peer_ticket.as_deref().ok_or_else(|| {
            "iroh transport: send() requires config.peer_addr or config.peer_ticket".to_string()
        })?;
        from_pairing_ticket(ticket)
    }

    /// Возвращает локальный `EndpointId` транспорта, если он уже запущен.
    pub fn endpoint_id(&self) -> Option<EndpointId> {
        self.endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|ep| ep.id())
    }

    /// Возвращает локальный адрес транспорта (для ручной передачи пиру в
    /// фазе 0, без pairing UI/discovery). Использует `bound_sockets()` +
    /// явную подстановку `127.0.0.1`.
    pub fn endpoint_addr(&self) -> Option<EndpointAddr> {
        let guard = self.endpoint.lock().unwrap_or_else(|e| e.into_inner());
        let ep = guard.as_ref()?;
        let port = ep
            .bound_sockets()
            .iter()
            .find(|addr| addr.is_ipv4())
            .map(|addr| addr.port())?;
        let socket: SocketAddr = (Ipv4Addr::LOCALHOST, port).into();
        Some(EndpointAddr::new(ep.id()).with_ip_addr(socket))
    }

    /// Строит аутентифицированный `Hello` для инжекции при подключении.
    /// Зеркалит `relay_transport.rs` строки 128-148.
    pub(super) fn make_hello(&self) -> LanSyncMessage {
        let auth_secret = normalize_auth_secret(self.config.auth_secret.clone());
        let (auth_nonce, auth_hmac) = match auth_secret.as_ref() {
            Some(secret) => {
                let nonce = generate_auth_nonce();
                let hmac = compute_hello_auth_hmac(
                    secret,
                    &self.config.space_id,
                    &self.config.device_id,
                    &nonce,
                );
                (Some(nonce), Some(hmac))
            }
            None => (None, None),
        };
        let offer = ProtocolOffer::current_with_registry_history(true)
            .with_task_merge_bootstrap_v2()
            .with_mgmt_v1()
            .with_content_files_v1()
            .with_mesh_peer_tickets_v1()
            .with_pairing_negotiation_auth();
        let negotiation_hmac =
            auth_secret
                .as_deref()
                .zip(auth_nonce.as_deref())
                .map(|(secret, nonce)| {
                    domain::sync_contracts::protocol_negotiation::compute_negotiation_offer_hmac(
                        secret,
                        &self.config.space_id,
                        &self.config.device_id,
                        nonce,
                        &offer,
                    )
                });
        LanSyncMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: self.config.device_id.clone(),
            device_name: self.config.device_name.clone(),
            space_id: self.config.space_id.clone(),
            addresses: None,
            auth_nonce,
            auth_hmac,
            platform: Some(crate::host::local_platform()),
            app_version: crate::host::app_version(),
            supported_protocol_versions: Some(offer.version_ids()),
            supported_capabilities: Some(offer.capability_ids()),
            negotiated_capabilities: None,
            negotiation_hmac,
        }
    }
}
