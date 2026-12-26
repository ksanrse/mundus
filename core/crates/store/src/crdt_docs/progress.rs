use super::doc_io::{decode_heads_b64, encode_heads_b64, load_doc};
use super::{family_as_str, CrdtStoreError};
use automerge::{AutoCommit, ChangeHash};
use crdt::DocKey;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashSet, VecDeque};

pub fn confirmed_heads(
    conn: &Connection,
    peer_device_id: &str,
    key: &DocKey,
) -> Result<Vec<String>, CrdtStoreError> {
    let family = family_as_str(key.family);
    let raw: Option<String> = conn
        .query_row(
            "SELECT confirmed_heads_json FROM crdt_outbound_progress
             WHERE peer_device_id = ?1 AND family = ?2 AND entity_type = ?3 AND entity_id = ?4",
            params![peer_device_id, family, key.entity_type, key.entity_id],
            |row| row.get(0),
        )
        .optional()?;
    match raw {
        Some(json) => serde_json::from_str(&json)
            .map_err(|e| CrdtStoreError::Codec(format!("invalid confirmed_heads_json: {e}"))),
        None => Ok(Vec::new()),
    }
}

/// Computes the causal frontier of `a ∪ b` using the local Automerge change graph.
pub(crate) fn merge_frontier(
    doc: &mut AutoCommit,
    a: &[ChangeHash],
    b: &[ChangeHash],
) -> Vec<ChangeHash> {
    let mut union: Vec<ChangeHash> = Vec::with_capacity(a.len() + b.len());
    for h in a.iter().chain(b.iter()) {
        if !union.contains(h) {
            union.push(*h);
        }
    }
    let mut strict_ancestors: HashSet<ChangeHash> = HashSet::new();
    let mut queue: VecDeque<ChangeHash> = VecDeque::new();
    for h in &union {
        if let Some(change) = doc.get_change_by_hash(h) {
            for dep in change.deps() {
                if strict_ancestors.insert(*dep) {
                    queue.push_back(*dep);
                }
            }
        }
    }
    while let Some(curr) = queue.pop_front() {
        if let Some(change) = doc.get_change_by_hash(&curr) {
            for dep in change.deps() {
                if strict_ancestors.insert(*dep) {
                    queue.push_back(*dep);
                }
            }
        }
    }
    union
        .into_iter()
        .filter(|h| !strict_ancestors.contains(h))
        .collect()
}

/// Advances `crdt_outbound_progress` monotonically after verifying every hash
/// in `through_heads` is known locally. Unknown hashes cause the ACK to be
/// ignored (`Ok(false)`) so the cursor never regresses or degrades.
pub fn advance_confirmed_heads_in_tx(
    conn: &Connection,
    peer_device_id: &str,
    key: &DocKey,
    through_heads: &[String],
    ack_digest: Option<&str>,
    updated_at: &str,
) -> Result<bool, CrdtStoreError> {
    let Some(stored) = load_doc(conn, key)? else {
        return Ok(false);
    };
    let mut doc = AutoCommit::load(&stored.doc_bytes)
        .map_err(|e| CrdtStoreError::Codec(format!("automerge load failed: {e}")))?;

    let through_hashes = decode_heads_b64(through_heads)?;
    for h in &through_hashes {
        if doc.get_change_by_hash(h).is_none() {
            return Ok(false);
        }
    }

    let current = decode_heads_b64(&confirmed_heads(conn, peer_device_id, key)?)?;
    let merged = merge_frontier(&mut doc, &current, &through_hashes);
    let merged_b64 = encode_heads_b64(&merged);
    let merged_json = serde_json::to_string(&merged_b64)
        .map_err(|e| CrdtStoreError::Codec(format!("heads serialize: {e}")))?;

    let family = family_as_str(key.family);
    conn.execute(
        "INSERT INTO crdt_outbound_progress (
            peer_device_id, family, entity_type, entity_id,
            confirmed_heads_json, last_ack_digest, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(peer_device_id, family, entity_type, entity_id) DO UPDATE SET
            confirmed_heads_json = excluded.confirmed_heads_json,
            last_ack_digest = COALESCE(
                excluded.last_ack_digest,
                crdt_outbound_progress.last_ack_digest
            ),
            updated_at = excluded.updated_at",
        params![
            peer_device_id,
            family,
            key.entity_type,
            key.entity_id,
            merged_json,
            ack_digest,
            updated_at,
        ],
    )?;
    Ok(true)
}

/// Records inbound progress and propagates applied `through_heads` to the
/// outbound cursor for `peer_device_id` to prevent echo.
pub fn record_inbound_in_tx(
    conn: &Connection,
    peer_device_id: &str,
    key: &DocKey,
    through_heads: &[String],
    batch_digest: &str,
    applied_through_heads: &[String],
    updated_at: &str,
) -> Result<(), CrdtStoreError> {
    let family = family_as_str(key.family);
    let existing_raw: Option<String> = conn
        .query_row(
            "SELECT received_heads_json FROM crdt_inbound_progress
             WHERE peer_device_id = ?1 AND family = ?2 AND entity_type = ?3 AND entity_id = ?4",
            params![peer_device_id, family, key.entity_type, key.entity_id],
            |row| row.get(0),
        )
        .optional()?;

    let existing_heads: Vec<String> = match existing_raw {
        Some(json) => serde_json::from_str(&json)
            .map_err(|e| CrdtStoreError::Codec(format!("invalid received_heads_json: {e}")))?,
        None => Vec::new(),
    };

    let merged_heads = if let Some(stored) = load_doc(conn, key)? {
        let mut doc = AutoCommit::load(&stored.doc_bytes)
            .map_err(|e| CrdtStoreError::Codec(format!("automerge load failed: {e}")))?;
        let cur = decode_heads_b64(&existing_heads)?;
        let inc = decode_heads_b64(through_heads)?;
        encode_heads_b64(&merge_frontier(&mut doc, &cur, &inc))
    } else {
        through_heads.to_vec()
    };

    let merged_json = serde_json::to_string(&merged_heads)
        .map_err(|e| CrdtStoreError::Codec(format!("heads serialize: {e}")))?;

    conn.execute(
        "INSERT INTO crdt_inbound_progress (
            peer_device_id, family, entity_type, entity_id,
            received_heads_json, last_batch_digest, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(peer_device_id, family, entity_type, entity_id) DO UPDATE SET
            received_heads_json = excluded.received_heads_json,
            last_batch_digest = excluded.last_batch_digest,
            updated_at = excluded.updated_at",
        params![
            peer_device_id,
            family,
            key.entity_type,
            key.entity_id,
            merged_json,
            batch_digest,
            updated_at,
        ],
    )?;

    if !applied_through_heads.is_empty() {
        let _ = advance_confirmed_heads_in_tx(
            conn,
            peer_device_id,
            key,
            applied_through_heads,
            None,
            updated_at,
        )?;
    }
    Ok(())
}

/// Reconciles `crdt_outbound_progress` against the peer's advertised heads in
/// `am_hello`: if any locally confirmed head is missing from `remote_heads`,
/// shrinks `confirmed_heads` to the intersection so the next outbound pump
/// resends the missing history (bootstrap / gap recovery).
pub fn reconcile_peer_heads_in_tx(
    conn: &Connection,
    peer_device_id: &str,
    key: &DocKey,
    remote_heads: &[String],
    updated_at: &str,
) -> Result<(), CrdtStoreError> {
    let current = confirmed_heads(conn, peer_device_id, key)?;
    if current.is_empty() {
        return Ok(());
    }
    let remote_set: HashSet<&str> = remote_heads.iter().map(String::as_str).collect();
    if current.iter().all(|h| remote_set.contains(h.as_str())) {
        return Ok(());
    }
    let retained: Vec<String> = current
        .into_iter()
        .filter(|h| remote_set.contains(h.as_str()))
        .collect();
    let retained_json = serde_json::to_string(&retained)
        .map_err(|e| CrdtStoreError::Codec(format!("heads serialize: {e}")))?;
    let family = family_as_str(key.family);
    conn.execute(
        "UPDATE crdt_outbound_progress
         SET confirmed_heads_json = ?5, updated_at = ?6
         WHERE peer_device_id = ?1 AND family = ?2 AND entity_type = ?3 AND entity_id = ?4",
        params![
            peer_device_id,
            family,
            key.entity_type,
            key.entity_id,
            retained_json,
            updated_at,
        ],
    )?;
    Ok(())
}
