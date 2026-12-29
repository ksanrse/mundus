//! Content files over the addressed peer session. A relay without per-device
//! sends never negotiates them: one device's file must not reach the others.

use std::sync::Arc;

use ::domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use ::domain::sync_contracts::wire::{ContentFileFrame, LanSyncMessage};
use ::sync::content_file_exchange::ContentFileExchange;
use tokio::sync::Mutex;

use super::{SyncSession, TAG};

impl SyncSession {
    pub(super) async fn pump_content_files(&self) {
        for peer in self.content_file_peers().await {
            let exchange = self.content_file_exchange(&peer).await;
            let request = exchange.lock().await.poll(self.storage.as_ref()).await;
            self.send_content_file(&peer, request).await;
        }
    }

    pub(super) async fn handle_content_file(&self, peer: &str, frame: ContentFileFrame) {
        if !self.content_file_peers().await.iter().any(|id| id == peer) {
            return;
        }
        let exchange = self.content_file_exchange(peer).await;
        let reply = exchange
            .lock()
            .await
            .handle(self.storage.as_ref(), peer, frame)
            .await;
        self.send_content_file(peer, reply).await;
    }

    /// Each peer has its own lock: one peer's disk work does not hold up the
    /// messages of the others.
    async fn content_file_exchange(&self, peer: &str) -> Arc<Mutex<ContentFileExchange>> {
        let mut exchanges = self.content_files.lock().await;
        exchanges.entry(peer.to_owned()).or_default().clone()
    }

    pub(super) async fn forget_content_files(&self, peer: &str) {
        self.content_files.lock().await.remove(peer);
    }

    /// Peers that negotiated files and finished registry admission.
    async fn content_file_peers(&self) -> Vec<String> {
        if self.data_plane_paused() {
            return Vec::new();
        }
        let negotiated: Vec<String> = self
            .peers
            .lock()
            .await
            .iter()
            .filter(|(_, peer)| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::ContentFilesV1)
                    })
            })
            .map(|(id, _)| id.clone())
            .collect();
        let mut ready = Vec::new();
        for peer in negotiated {
            if self.registry_ready_for_connected_peer(&peer).await {
                ready.push(peer);
            }
        }
        ready
    }

    async fn send_content_file(&self, peer: &str, message: Option<LanSyncMessage>) {
        let (Some(message), Some(session)) = (message, self.transport.session()) else {
            return;
        };
        if let Err(error) = session.send_to(peer, message).await {
            eprintln!("{TAG} content file send to {peer} failed: {error}");
        }
    }
}
