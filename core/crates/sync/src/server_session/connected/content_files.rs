use super::ConnectedServerSession;
use domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use domain::sync_contracts::session_io::SessionIoSender;
use domain::sync_contracts::wire::{ContentFileFrame, LanSyncMessage};

impl ConnectedServerSession {
    /// Files move only once the peer's sync policy is in force, which the
    /// acknowledged snapshot proves.
    pub(in crate::server_session) fn exchanges_content_files(&self) -> bool {
        self.snapshot_ready() && self.supports(ProtocolCapability::ContentFilesV1)
    }

    pub(super) async fn handle_content_file(
        &mut self,
        frame: ContentFileFrame,
        sender: &SessionIoSender,
    ) -> bool {
        let Some(device_id) = self.peer.device_id.as_deref() else {
            return false;
        };
        if !self.exchanges_content_files() {
            self.content_files.hold(device_id, frame);
            return true;
        }
        let reply = self
            .content_files
            .handle(self.storage.as_ref(), device_id, frame)
            .await;
        send(reply, sender).await
    }

    pub(in crate::server_session) async fn pump_content_files(
        &mut self,
        sender: &SessionIoSender,
    ) -> bool {
        if !self.exchanges_content_files() {
            return true;
        }
        let request = self.content_files.poll(self.storage.as_ref()).await;
        send(request, sender).await
    }
}

async fn send(message: Option<LanSyncMessage>, sender: &SessionIoSender) -> bool {
    match message {
        Some(message) => sender.send_bulk_wait(message).await.is_ok(),
        None => true,
    }
}
