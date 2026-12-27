pub use ::domain::sync_contracts::peer_control::{PeerControlSendOutcome, PeerSessionControl};
pub use ::domain::sync_contracts::transport::*;
pub use ::domain::sync_contracts::wire::LanSyncMessage;

use std::sync::Arc;

/// The selected transport family and the capabilities guaranteed by it.
///
/// Relay has only shared lifecycle/broadcast operations. A peer session carries
/// the complete peer-session contract. Transport-specific callers must match the
/// variant before invoking peer-session operations.
#[derive(Clone)]
pub enum SyncTransportHandle {
    Relay(Arc<dyn SyncTransport>),
    Session {
        transport: Arc<dyn PeerSessionTransport>,
        peer_control: Arc<dyn PeerSessionControl>,
    },
}

impl SyncTransportHandle {
    pub fn session_with_peer_control(
        transport: Arc<dyn PeerSessionTransport>,
        peer_control: Arc<dyn PeerSessionControl>,
    ) -> Self {
        Self::Session {
            transport,
            peer_control,
        }
    }

    pub fn relay(transport: Arc<dyn SyncTransport>) -> Self {
        Self::Relay(transport)
    }

    pub fn peer_control(&self) -> Option<Arc<dyn PeerSessionControl>> {
        match self {
            Self::Relay(_) => None,
            Self::Session { peer_control, .. } => Some(peer_control.clone()),
        }
    }

    pub fn session(&self) -> Option<Arc<dyn PeerSessionTransport>> {
        match self {
            Self::Relay(_) => None,
            Self::Session { transport, .. } => Some(transport.clone()),
        }
    }

    pub async fn start(
        &self,
        events: tokio::sync::mpsc::UnboundedSender<TransportEvent>,
    ) -> Result<(), String> {
        match self {
            Self::Relay(transport) => transport.start(events).await,
            Self::Session { transport, .. } => transport.start(events).await,
        }
    }

    pub fn send(&self, message: LanSyncMessage) -> Result<(), String> {
        match self {
            Self::Relay(transport) => transport.send(message),
            Self::Session { transport, .. } => transport.send(message),
        }
    }

    pub async fn stop(&self) {
        match self {
            Self::Relay(transport) => transport.stop().await,
            Self::Session { transport, .. } => transport.stop().await,
        }
    }
}

impl<T> From<Arc<T>> for SyncTransportHandle
where
    T: SyncTransport + 'static,
{
    fn from(transport: Arc<T>) -> Self {
        Self::Relay(transport)
    }
}

impl From<Arc<dyn SyncTransport>> for SyncTransportHandle {
    fn from(transport: Arc<dyn SyncTransport>) -> Self {
        Self::Relay(transport)
    }
}
