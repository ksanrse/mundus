use domain::sync_contracts::wire::{AmDocHeads, AmDocKey, LanSyncMessage};
use domain::sync_storage::{AmChangesFrame, AmInboundOutcome, SyncRuntimeStorage};

pub const AM_MAX_BATCH_BYTES: usize = 1024 * 1024;

pub async fn prepare_am_hello(storage: &dyn SyncRuntimeStorage) -> Result<LanSyncMessage, String> {
    let doc_keys = storage.list_am_doc_heads().await?;
    Ok(LanSyncMessage::AmHello { doc_keys })
}

pub async fn handle_am_hello(
    storage: &dyn SyncRuntimeStorage,
    peer_device_id: &str,
    doc_keys: &[AmDocHeads],
) -> Result<(), String> {
    storage.reconcile_am_hello(peer_device_id, doc_keys).await
}

pub async fn prepare_am_outbound_messages(
    storage: &dyn SyncRuntimeStorage,
    peer_device_id: &str,
) -> Result<Vec<LanSyncMessage>, String> {
    let frames = storage
        .prepare_am_outbound_batches(peer_device_id, AM_MAX_BATCH_BYTES)
        .await?;
    Ok(frames
        .into_iter()
        .map(|frame| LanSyncMessage::AmChanges {
            doc_key: frame.doc_key,
            type_version: frame.type_version,
            schema_hash: frame.schema_hash,
            base_heads: frame.base_heads,
            through_heads: frame.through_heads,
            changes: frame.changes,
            digest: frame.digest,
            is_last: frame.is_last,
            chunk: frame.chunk,
        })
        .collect())
}

pub async fn apply_am_inbound_changes(
    storage: &dyn SyncRuntimeStorage,
    peer_device_id: &str,
    local_device_id: &str,
    frame: AmChangesFrame,
) -> Result<Option<LanSyncMessage>, String> {
    match storage
        .apply_am_inbound_changes(peer_device_id, local_device_id, &frame)
        .await?
    {
        AmInboundOutcome::Applied { through_heads } => Ok(Some(LanSyncMessage::AmAck {
            doc_key: frame.doc_key,
            through_heads,
            applied: true,
            batch_digest: frame.digest,
        })),
        AmInboundOutcome::BufferedChunk | AmInboundOutcome::RejectedBadDigest => Ok(None),
    }
}

pub async fn acknowledge_am_outbound(
    storage: &dyn SyncRuntimeStorage,
    peer_device_id: &str,
    doc_key: &AmDocKey,
    through_heads: &[String],
    batch_digest: &str,
) -> Result<bool, String> {
    storage
        .acknowledge_am_outbound(peer_device_id, doc_key, through_heads, batch_digest)
        .await
}
