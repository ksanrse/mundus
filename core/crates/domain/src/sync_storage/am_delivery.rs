use crate::sync_contracts::wire::{AmChangeChunk, AmDocHeads, AmDocKey};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmChangesFrame {
    pub doc_key: AmDocKey,
    pub type_version: String,
    pub schema_hash: String,
    pub base_heads: Vec<String>,
    pub through_heads: Vec<String>,
    pub changes: Vec<String>,
    pub digest: String,
    pub is_last: bool,
    pub chunk: Option<AmChangeChunk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmInboundOutcome {
    Applied { through_heads: Vec<String> },
    BufferedChunk,
    RejectedBadDigest,
}

#[async_trait::async_trait]
pub trait AutomergeDeliveryPort: Send + Sync {
    async fn list_am_doc_heads(&self) -> Result<Vec<AmDocHeads>, String> {
        Ok(Vec::new())
    }

    async fn reconcile_am_hello(
        &self,
        _peer_device_id: &str,
        _remote_docs: &[AmDocHeads],
    ) -> Result<(), String> {
        Ok(())
    }

    async fn prepare_am_outbound_batches(
        &self,
        _peer_device_id: &str,
        _max_batch_bytes: usize,
    ) -> Result<Vec<AmChangesFrame>, String> {
        Ok(Vec::new())
    }

    async fn apply_am_inbound_changes(
        &self,
        _peer_device_id: &str,
        _local_device_id: &str,
        _frame: &AmChangesFrame,
    ) -> Result<AmInboundOutcome, String> {
        Err("automerge_delivery_unsupported".to_owned())
    }

    async fn acknowledge_am_outbound(
        &self,
        _peer_device_id: &str,
        _doc_key: &AmDocKey,
        _through_heads: &[String],
        _batch_digest: &str,
    ) -> Result<bool, String> {
        Ok(false)
    }
}
