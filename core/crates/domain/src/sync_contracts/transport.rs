use crate::sync_contracts::wire::LanSyncMessage;
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum TransportEvent {
    Connected {
        device_id: String,
    },
    Disconnected {
        device_id: String,
    },
    TransportDropped,
    MessageReceived {
        from_device_id: String,
        msg: LanSyncMessage,
    },
    MessageReceivedFromTransport {
        from_device_id: String,
        transport_public_key: String,
        msg: LanSyncMessage,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddressedSendOutcome {
    Sent,
    PeerOffline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerDisconnectOutcome {
    PeerClosed,
    AlreadyOffline,
    SharedRelayUnaffected,
}

#[async_trait::async_trait]
pub trait SyncTransport: Send + Sync {
    async fn start(&self, event_tx: mpsc::UnboundedSender<TransportEvent>) -> Result<(), String>;
    fn send(&self, msg: LanSyncMessage) -> Result<(), String>;
    async fn stop(&self);
}

#[async_trait::async_trait]
pub trait PeerSessionTransport: SyncTransport {
    async fn send_to(&self, device_id: &str, msg: LanSyncMessage) -> Result<(), String>;
    fn bind_peer_for_control(
        &self,
        device_id: &str,
        transport_public_key: &str,
    ) -> Result<(), String>;
    fn mark_peer_data_ready(
        &self,
        device_id: &str,
        transport_public_key: &str,
    ) -> Result<(), String>;
    fn unbind_peer(&self, device_id: &str) -> Result<(), String>;
    async fn send_to_transport_peer(
        &self,
        transport_public_key: &str,
        msg: LanSyncMessage,
    ) -> Result<AddressedSendOutcome, String>;
    fn disconnect_peer(&self, device_id: &str) -> Result<PeerDisconnectOutcome, String>;
    fn disconnect_transport_peer(
        &self,
        transport_public_key: &str,
    ) -> Result<PeerDisconnectOutcome, String>;
    /// Cut a connection that failed, unlike `disconnect_transport_peer`
    /// leaving the endpoint free to redial and authenticate again.
    fn drop_transport_peer(
        &self,
        transport_public_key: &str,
    ) -> Result<PeerDisconnectOutcome, String> {
        self.disconnect_transport_peer(transport_public_key)
    }
    /// Add a peer's pairing ticket to the transport's live dial pool without
    /// restarting the endpoint or disrupting existing connections.
    fn add_peer_ticket(&self, _ticket: &str) -> Result<(), String> {
        Ok(())
    }
    /// Stop dialing a peer's endpoint and close any active connection to it.
    fn remove_peer_endpoint(&self, _transport_public_key: &str) -> Result<(), String> {
        Ok(())
    }
}
