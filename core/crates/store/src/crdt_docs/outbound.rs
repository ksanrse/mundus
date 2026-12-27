use super::doc_io::{decode_heads_b64, encode_heads_b64, load_doc};
use super::progress::{confirmed_heads, merge_frontier};
use super::CrdtStoreError;
use automerge::{AutoCommit, ChangeHash};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use crdt::DocKey;
use domain::sync_contracts::wire::{
    compute_am_batch_digest, compute_am_change_digest, AmChangeChunk,
};
use rusqlite::Connection;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundBatch {
    pub base_heads: Vec<String>,
    pub through_heads: Vec<String>,
    pub changes: Vec<String>,
    pub digest: String,
    pub is_last: bool,
    pub chunk: Option<AmChangeChunk>,
}

/// Prepares outbound `am_changes` batches from `get_changes(confirmed_heads)`
/// (never `save_incremental`), splitting changes larger than `max_batch_bytes`
/// into chunked frames.
pub fn prepare_outbound_batches(
    conn: &Connection,
    peer_device_id: &str,
    key: &DocKey,
    max_batch_bytes: usize,
) -> Result<Vec<OutboundBatch>, CrdtStoreError> {
    let Some(stored) = load_doc(conn, key)? else {
        return Ok(Vec::new());
    };
    let mut doc = AutoCommit::load(&stored.doc_bytes)
        .map_err(|e| CrdtStoreError::Codec(format!("automerge load failed: {e}")))?;
    let base_b64 = confirmed_heads(conn, peer_device_id, key)?;
    let base_hashes = decode_heads_b64(&base_b64)?;
    let changes = doc.get_changes(&base_hashes);
    if changes.is_empty() {
        return Ok(Vec::new());
    }

    let cap = max_batch_bytes.max(1024);
    let mut batches = Vec::new();
    let mut cur_base_hashes = base_hashes;
    let mut pending_changes: Vec<String> = Vec::new();
    let mut pending_hashes: Vec<ChangeHash> = Vec::new();
    let mut pending_bytes: usize = 0;

    for change in changes {
        let raw = change.raw_bytes();
        let hash = change.hash();
        if raw.len() > cap {
            if !pending_changes.is_empty() {
                let batch = flush_batch(
                    &mut doc,
                    &mut cur_base_hashes,
                    &mut pending_changes,
                    &mut pending_hashes,
                    false,
                );
                batches.push(batch);
                pending_bytes = 0;
            }
            let change_digest = compute_am_change_digest(raw);
            let total_chunks = raw.len().div_ceil(cap) as u32;
            let base_str = encode_heads_b64(&cur_base_hashes);
            let next_frontier = merge_frontier(&mut doc, &cur_base_hashes, &[hash]);
            let through_str = encode_heads_b64(&next_frontier);
            for (idx, slice) in raw.chunks(cap).enumerate() {
                let chunk_vec = vec![URL_SAFE_NO_PAD.encode(slice)];
                let digest = compute_am_batch_digest(&base_str, &through_str, &chunk_vec);
                batches.push(OutboundBatch {
                    base_heads: base_str.clone(),
                    through_heads: through_str.clone(),
                    changes: chunk_vec,
                    digest,
                    is_last: false,
                    chunk: Some(AmChangeChunk {
                        index: idx as u32,
                        total: total_chunks,
                        change_digest: change_digest.clone(),
                    }),
                });
            }
            cur_base_hashes = next_frontier;
            continue;
        }

        let b64 = URL_SAFE_NO_PAD.encode(raw);
        if !pending_changes.is_empty() && pending_bytes + b64.len() > cap {
            let batch = flush_batch(
                &mut doc,
                &mut cur_base_hashes,
                &mut pending_changes,
                &mut pending_hashes,
                false,
            );
            batches.push(batch);
            pending_bytes = 0;
        }
        pending_bytes += b64.len();
        pending_changes.push(b64);
        pending_hashes.push(hash);
    }

    if !pending_changes.is_empty() {
        batches.push(flush_batch(
            &mut doc,
            &mut cur_base_hashes,
            &mut pending_changes,
            &mut pending_hashes,
            true,
        ));
    } else if let Some(last) = batches.last_mut() {
        last.is_last = true;
    }

    Ok(batches)
}

fn flush_batch(
    doc: &mut AutoCommit,
    cur_base_hashes: &mut Vec<ChangeHash>,
    pending_changes: &mut Vec<String>,
    pending_hashes: &mut Vec<ChangeHash>,
    is_last: bool,
) -> OutboundBatch {
    let base_str = encode_heads_b64(cur_base_hashes);
    let next_frontier = merge_frontier(doc, cur_base_hashes, pending_hashes);
    let through_str = encode_heads_b64(&next_frontier);
    let changes = std::mem::take(pending_changes);
    let digest = compute_am_batch_digest(&base_str, &through_str, &changes);
    *cur_base_hashes = next_frontier;
    pending_hashes.clear();
    OutboundBatch {
        base_heads: base_str,
        through_heads: through_str,
        changes,
        digest,
        is_last,
        chunk: None,
    }
}
