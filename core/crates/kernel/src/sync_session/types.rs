use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::replication_storage::SyncRuntimeStorage;
use crate::sync_server::{OnChangeCallback, OnPeerConnectCallback, OnPeerDisconnectCallback};
use crate::sync_transport::SyncTransportHandle;
use crate::types::VersionVector;
use ::domain::sync_contracts::wire::LanSyncMessage;

use super::mgmt::{MgmtExecutorCallback, MgmtPendingMap, MgmtResponseCache};

pub(super) const TAG: &str = "[SyncSession]";
pub(super) const SYNC_LOAD_PAGE_SIZE: usize = 100;

#[derive(Debug, Clone)]
pub struct SyncSessionConfig {
    pub relay_url: String,
    pub relay_api_key: Option<String>,
    pub space_id: String,
    pub device_id: String,
    pub device_name: String,
    pub auth_secret: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct SyncPeerState {
    pub(super) device_name: String,
    /// OS / product version the peer advertised in its Hello.
    pub(super) platform: Option<String>,
    pub(super) app_version: Option<String>,
    pub(super) authenticated: bool,
    pub(super) negotiated_protocol:
        Option<::domain::sync_contracts::protocol_negotiation::NegotiatedProtocol>,
}

pub(super) struct IncomingSyncState {
    pub(super) vector: VersionVector,
    pub(super) changed: bool,
    pub(super) last_update: Instant,
}

/// A first-contact Hello parked for explicit user consent. The
/// stored Hello is replayed through `handle_message` on «Принять», so
/// acceptance applies exactly the same checks and persistence as a live
/// Hello; «Отклонить» answers `PairingRejected` and closes the connection.
pub(super) struct PendingPairingRequest {
    pub(super) device_name: String,
    pub(super) platform: Option<String>,
    pub(super) app_version: Option<String>,
    pub(super) transport_public_key: String,
    pub(super) hello: LanSyncMessage,
}

#[derive(Clone)]
pub(super) struct OutgoingPairing {
    pub(super) endpoint: String,
    /// The ticket the user entered; persisted as a trusted dial ticket once
    /// the responder accepts so a restart redials this peer.
    pub(super) ticket: String,
    pub(super) started_at: Instant,
    pub(super) declined: bool,
    pub(super) accepted: bool,
}

/// How long the initiator's snapshot keeps reporting `pending` before the
/// Manager calls it a timeout. The dial itself keeps retrying — a late
/// «Принять» still completes the pairing; the bound is purely for the UI.
pub(super) const PAIRING_DECISION_TIMEOUT: Duration = Duration::from_secs(120);

/// After «Отклонить» the same device id's Hellos are dropped without a new
/// prompt for this long — old-version initiators keep redialing and would
/// otherwise resurrect the dialog every backoff tick.
pub(super) const PAIRING_DECLINE_SUPPRESS: Duration = Duration::from_secs(120);

pub type OnPairingChangedCallback = Arc<dyn Fn() + Send + Sync>;
pub type OnRegistryEventsCallback =
    Arc<dyn Fn(Vec<::domain::device_registry::RegistryEvent>) + Send + Sync>;

pub struct SyncSession {
    pub(super) storage: Arc<dyn SyncRuntimeStorage>,
    pub(super) transport: SyncTransportHandle,
    pub(super) registry:
        Option<::sync::relay_registry::RelayRegistryCoordinator<dyn SyncRuntimeStorage>>,
    pub(super) config: SyncSessionConfig,
    pub(super) auth_secret: Option<String>,
    pub(super) peers: Arc<Mutex<HashMap<String, SyncPeerState>>>,
    pub(super) transport_keys: Arc<Mutex<HashMap<String, String>>>,
    /// First-contact Hellos awaiting «Принять / Отклонить», keyed by the
    /// claimed device id.
    pub(super) pending_pairing: Mutex<HashMap<String, PendingPairingRequest>>,
    pub(super) pending_responder_hellos: Mutex<HashMap<String, LanSyncMessage>>,
    /// Recently declined device ids — their Hellos are dropped without
    /// re-prompting until the suppression lapses.
    pub(super) declined_pairing: Mutex<HashMap<String, Instant>>,
    /// Our outbound attempt after «Подключить» — consents the ticketed
    /// endpoint's Hello and reports the outcome to the snapshot.
    pub(super) outgoing_pairing: Mutex<Option<OutgoingPairing>>,
    /// Our own signed iroh pairing ticket, populated once `our_ticket()` resolves
    /// and gossiped to mesh-capable peers.
    pub(super) local_signed_ticket: Mutex<Option<::domain::sync_contracts::wire::SignedPeerTicket>>,
    /// Origin-side correlation map for outgoing management requests and the
    /// target-side idempotency cache for answered ones (see `mgmt.rs`).
    pub(super) mgmt_pending: Mutex<MgmtPendingMap>,
    pub(super) mgmt_cache: Mutex<MgmtResponseCache>,
    /// Target-side execution bridge for management operations that wrap
    /// kernel handlers, wired by the service layer when it starts the
    /// session (see `mgmt::ops::MgmtExecutorCallback`).
    pub(super) mgmt_executor: Mutex<Option<MgmtExecutorCallback>>,
    /// Data-plane pause flag (`sync.pause`/`sync.resume`): while set, inbound
    /// data frames are dropped and outbound data sends are suppressed, but
    /// the transport, peer session and management channel stay alive.
    pub(super) data_plane_paused: AtomicBool,
    pub(super) enable_automerge_sync: AtomicBool,
    pub(super) incoming_sync: Arc<Mutex<Option<IncomingSyncState>>>,
    pub(super) on_change: Arc<Mutex<Option<OnChangeCallback>>>,
    pub(super) on_peer_connect: Arc<Mutex<Option<OnPeerConnectCallback>>>,
    pub(super) on_peer_disconnect: Arc<Mutex<Option<OnPeerDisconnectCallback>>>,
    pub(super) on_pairing_changed: Arc<Mutex<Option<OnPairingChangedCallback>>>,
    pub(super) on_registry_events: Arc<Mutex<Option<OnRegistryEventsCallback>>>,
    /// One file exchange per peer (see `content_files.rs`).
    pub(super) content_files:
        Mutex<HashMap<String, Arc<Mutex<::sync::content_file_exchange::ContentFileExchange>>>>,
    /// Background tasks spawned by `start()` — aborted and joined by
    /// `stop()` so a task holding `storage` (the shared db connection)
    /// cannot outlive teardown.
    pub(super) tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}
