use super::SqliteStorageBackend;
use crate::db::{
    AcknowledgeAmOutboundCommand, ApplyAmInboundChangesCommand, CommandClass, CommandContext,
    CrdtDocHeadsQuery, PrepareAmOutboundBatchesQuery, ReconcileAmHelloCommand,
};
use ::domain::sync_contracts::wire::{AmDocHeads, AmDocKey};
use ::domain::sync_storage::{AmChangesFrame, AmInboundOutcome, AutomergeDeliveryPort};

#[async_trait::async_trait]
impl AutomergeDeliveryPort for SqliteStorageBackend {
    async fn list_am_doc_heads(&self) -> Result<Vec<AmDocHeads>, String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                CrdtDocHeadsQuery,
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn reconcile_am_hello(
        &self,
        peer_device_id: &str,
        remote_docs: &[AmDocHeads],
    ) -> Result<(), String> {
        self.db
            .reconcile_am_hello(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                ReconcileAmHelloCommand {
                    peer_device_id: peer_device_id.to_owned(),
                    remote_docs: remote_docs.to_vec(),
                },
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn prepare_am_outbound_batches(
        &self,
        peer_device_id: &str,
        max_batch_bytes: usize,
    ) -> Result<Vec<AmChangesFrame>, String> {
        self.db
            .query_with_store(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                PrepareAmOutboundBatchesQuery {
                    peer_device_id: peer_device_id.to_owned(),
                    max_batch_bytes,
                },
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn apply_am_inbound_changes(
        &self,
        peer_device_id: &str,
        local_device_id: &str,
        frame: &AmChangesFrame,
    ) -> Result<AmInboundOutcome, String> {
        self.db
            .apply_am_inbound_changes(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                ApplyAmInboundChangesCommand {
                    peer_device_id: peer_device_id.to_owned(),
                    local_device_id: local_device_id.to_owned(),
                    frame: frame.clone(),
                },
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn acknowledge_am_outbound(
        &self,
        peer_device_id: &str,
        doc_key: &AmDocKey,
        through_heads: &[String],
        batch_digest: &str,
    ) -> Result<bool, String> {
        self.db
            .acknowledge_am_outbound(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                AcknowledgeAmOutboundCommand {
                    peer_device_id: peer_device_id.to_owned(),
                    doc_key: doc_key.clone(),
                    through_heads: through_heads.to_vec(),
                    batch_digest: batch_digest.to_owned(),
                },
            )
            .await
            .map_err(|error| error.to_string())
    }
}
