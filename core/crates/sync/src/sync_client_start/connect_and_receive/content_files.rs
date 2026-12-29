use std::sync::Arc;

use domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use domain::sync_contracts::wire::{ContentFileFrame, LanSyncMessage};
use domain::sync_storage::SyncRuntimeStorage;

use crate::client_session::DirectClientSession;
use crate::content_file_exchange::ContentFileExchange;
use crate::sync_client::{AuthenticatedTx, ClientMessageSender};

/// The content file side of one client session.
#[derive(Default)]
pub(super) struct Files(ContentFileExchange);

impl Files {
    pub(super) fn observe(&mut self, message: &crate::client_session::DirectClientMessage) {
        use crate::client_session::DirectClientMessage as Message;
        if matches!(
            message,
            Message::SyncChanges { .. }
                | Message::LiveChange { .. }
                | Message::TaskMergeBatch(_)
                | Message::AmChanges(_)
        ) {
            self.0.note_changes();
        }
    }

    pub(super) async fn poll(
        &mut self,
        storage: &Arc<dyn SyncRuntimeStorage>,
        session: &DirectClientSession,
        authenticated_tx: &AuthenticatedTx,
        tx: &ClientMessageSender,
    ) {
        if exchanges(session, authenticated_tx).await {
            send(self.0.poll(storage.as_ref()).await, tx).await;
        }
    }

    pub(super) async fn handle(
        &mut self,
        storage: &Arc<dyn SyncRuntimeStorage>,
        session: &DirectClientSession,
        authenticated_tx: &AuthenticatedTx,
        tx: &ClientMessageSender,
        frame: ContentFileFrame,
    ) {
        if exchanges(session, authenticated_tx).await {
            let peer = session.peer_device_id();
            send(self.0.handle(storage.as_ref(), peer, frame).await, tx).await;
        }
    }
}

/// Files move only once the peer's sync policy is in force, which the sent
/// snapshot proves.
async fn exchanges(session: &DirectClientSession, authenticated_tx: &AuthenticatedTx) -> bool {
    session.is_ready()
        && authenticated_tx.lock().await.as_ref().is_some_and(|peer| {
            peer.peer_id == session.peer_device_id()
                && peer.outbound_snapshot.has_been_sent()
                && peer
                    .protocol
                    .capabilities
                    .contains(&ProtocolCapability::ContentFilesV1)
        })
}

async fn send(message: Option<LanSyncMessage>, tx: &ClientMessageSender) {
    let Some(message) = message else {
        return;
    };
    // A closed connection ends the session through its receive side.
    if let Err(error) = tx.send_snapshot_batch(message).await {
        eprintln!("[ContentFiles] send failed: {error}");
    }
}
