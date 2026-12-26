use super::doc_io::{decode_heads_b64, load_doc, save_doc_in_tx};
use super::enroll::{actor_hex_for_device, project_to_tables_in_tx};
use super::progress::record_inbound_in_tx;
use super::{family_as_str, CrdtStoreError};
use automerge::{ActorId, AutoCommit, Change};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use crdt::{CrdtTypeAdapter, DocKey, SyncFamily};
use domain::sync_contracts::wire::{
    compute_am_batch_digest, compute_am_change_digest, AmChangeChunk,
};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboundApplyOutcome {
    Applied { through_heads: Vec<String> },
    BufferedChunk,
    RejectedBadDigest,
}

#[allow(clippy::too_many_arguments)]
pub fn apply_inbound_am_changes_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    peer_device_id: &str,
    key: &DocKey,
    local_device_id: &str,
    base_heads: &[String],
    through_heads: &[String],
    changes_b64: &[String],
    digest: &str,
    chunk: Option<&AmChangeChunk>,
    updated_at: &str,
) -> Result<InboundApplyOutcome, CrdtStoreError> {
    if (key.family == SyncFamily::TaskMerge || key.entity_type == "core.task")
        && crate::task_merge::has_bootstrap(conn, &key.entity_id)
            .map_err(|e| CrdtStoreError::Sql(e.to_string()))?
    {
        return Err(CrdtStoreError::TaskMergeActive(key.entity_id.clone()));
    }

    let expected_digest = compute_am_batch_digest(base_heads, through_heads, changes_b64);
    if expected_digest != digest {
        return Ok(InboundApplyOutcome::RejectedBadDigest);
    }

    let parsed_changes = match chunk {
        Some(c) => {
            if changes_b64.len() != 1 || c.index >= c.total || c.total == 0 {
                return Ok(InboundApplyOutcome::RejectedBadDigest);
            }
            let Some(reassembled) = buffer_and_maybe_reassemble_chunk(
                conn,
                peer_device_id,
                key,
                c,
                &changes_b64[0],
                updated_at,
            )?
            else {
                return Ok(InboundApplyOutcome::BufferedChunk);
            };
            if compute_am_change_digest(&reassembled) != c.change_digest {
                return Ok(InboundApplyOutcome::RejectedBadDigest);
            }
            let change = Change::from_bytes(reassembled)
                .map_err(|e| CrdtStoreError::Codec(format!("invalid automerge change: {e}")))?;
            vec![change]
        }
        None => {
            let mut out = Vec::with_capacity(changes_b64.len());
            for b64 in changes_b64 {
                let raw = URL_SAFE_NO_PAD
                    .decode(b64.as_bytes())
                    .map_err(|e| CrdtStoreError::Codec(format!("invalid change base64url: {e}")))?;
                let change = Change::from_bytes(raw)
                    .map_err(|e| CrdtStoreError::Codec(format!("invalid automerge change: {e}")))?;
                out.push(change);
            }
            out
        }
    };

    let actor_hex = actor_hex_for_device(local_device_id);
    let mut doc = match load_doc(conn, key)? {
        Some(stored) => AutoCommit::load(&stored.doc_bytes)
            .map_err(|e| CrdtStoreError::Codec(format!("automerge load failed: {e}")))?,
        None => {
            let mut fresh = AutoCommit::new();
            let digest = Sha256::digest(local_device_id.as_bytes());
            fresh.set_actor(ActorId::from(&digest[..16]));
            fresh
        }
    };

    doc.apply_changes(parsed_changes)
        .map_err(|e| CrdtStoreError::Codec(format!("apply_changes failed: {e}")))?;
    let next_bytes = doc.save();

    let reg = adapter.registration();
    save_doc_in_tx(
        conn,
        key,
        &actor_hex,
        &next_bytes,
        None,
        &reg.type_version,
        &reg.schema_hash,
        local_device_id,
        updated_at,
    )?;
    project_to_tables_in_tx(conn, adapter, key, &next_bytes, updated_at)?;

    let applied_through: Vec<String> = decode_heads_b64(through_heads)?
        .into_iter()
        .filter(|h| doc.get_change_by_hash(h).is_some())
        .map(|h| URL_SAFE_NO_PAD.encode(h.as_ref()))
        .collect();
    record_inbound_in_tx(
        conn,
        peer_device_id,
        key,
        through_heads,
        digest,
        &applied_through,
        updated_at,
    )?;

    Ok(InboundApplyOutcome::Applied {
        through_heads: through_heads.to_vec(),
    })
}

fn buffer_and_maybe_reassemble_chunk(
    conn: &Connection,
    peer_device_id: &str,
    key: &DocKey,
    chunk: &AmChangeChunk,
    chunk_b64: &str,
    updated_at: &str,
) -> Result<Option<Vec<u8>>, CrdtStoreError> {
    let family = family_as_str(key.family);
    conn.execute(
        "INSERT INTO crdt_inbound_chunks (
            peer_device_id, family, entity_type, entity_id,
            change_digest, chunk_index, total_chunks, chunk_b64, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(peer_device_id, family, entity_type, entity_id, change_digest, chunk_index)
         DO UPDATE SET chunk_b64 = excluded.chunk_b64, updated_at = excluded.updated_at",
        params![
            peer_device_id,
            family,
            key.entity_type,
            key.entity_id,
            chunk.change_digest,
            chunk.index,
            chunk.total,
            chunk_b64,
            updated_at,
        ],
    )?;

    let count: u32 = conn.query_row(
        "SELECT COUNT(*) FROM crdt_inbound_chunks
         WHERE peer_device_id = ?1 AND family = ?2 AND entity_type = ?3
           AND entity_id = ?4 AND change_digest = ?5",
        params![
            peer_device_id,
            family,
            key.entity_type,
            key.entity_id,
            chunk.change_digest,
        ],
        |row| row.get(0),
    )?;
    if count < chunk.total {
        return Ok(None);
    }

    let mut stmt = conn.prepare(
        "SELECT chunk_b64 FROM crdt_inbound_chunks
         WHERE peer_device_id = ?1 AND family = ?2 AND entity_type = ?3
           AND entity_id = ?4 AND change_digest = ?5
         ORDER BY chunk_index ASC",
    )?;
    let parts = stmt
        .query_map(
            params![
                peer_device_id,
                family,
                key.entity_type,
                key.entity_id,
                chunk.change_digest,
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;

    conn.execute(
        "DELETE FROM crdt_inbound_chunks
         WHERE peer_device_id = ?1 AND family = ?2 AND entity_type = ?3
           AND entity_id = ?4 AND change_digest = ?5",
        params![
            peer_device_id,
            family,
            key.entity_type,
            key.entity_id,
            chunk.change_digest,
        ],
    )?;

    let mut reassembled = Vec::new();
    for part in parts {
        let bytes = URL_SAFE_NO_PAD
            .decode(part.as_bytes())
            .map_err(|e| CrdtStoreError::Codec(format!("invalid chunk base64url: {e}")))?;
        reassembled.extend_from_slice(&bytes);
    }
    Ok(Some(reassembled))
}
