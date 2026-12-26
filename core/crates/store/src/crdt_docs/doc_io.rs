use super::{family_as_str, parse_family, CrdtStoreError};
use automerge::{AutoCommit, ChangeHash};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use crdt::DocKey;
use rusqlite::{params, Connection, OptionalExtension};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCrdtDoc {
    pub key: DocKey,
    pub actor_hex: String,
    pub doc_bytes: Vec<u8>,
    pub heads: Vec<String>,
    pub type_version: String,
    pub schema_hash: String,
    pub updated_at: String,
}

pub fn encode_heads_b64(heads: &[ChangeHash]) -> Vec<String> {
    let mut encoded: Vec<String> = heads
        .iter()
        .map(|h| URL_SAFE_NO_PAD.encode(h.as_ref()))
        .collect();
    encoded.sort();
    encoded.dedup();
    encoded
}

pub fn decode_heads_b64(heads: &[String]) -> Result<Vec<ChangeHash>, CrdtStoreError> {
    let mut out = Vec::with_capacity(heads.len());
    for h in heads {
        let bytes = URL_SAFE_NO_PAD
            .decode(h.as_bytes())
            .map_err(|e| CrdtStoreError::Codec(format!("invalid head base64url: {e}")))?;
        let hash = ChangeHash::try_from(bytes.as_slice())
            .map_err(|e| CrdtStoreError::Codec(format!("invalid ChangeHash length: {e}")))?;
        out.push(hash);
    }
    Ok(out)
}

pub fn load_doc(conn: &Connection, key: &DocKey) -> Result<Option<StoredCrdtDoc>, CrdtStoreError> {
    let family = family_as_str(key.family);
    let row = conn
        .query_row(
            "SELECT family, entity_type, entity_id, actor_hex, doc_bytes, heads_json,
                    type_version, schema_hash, updated_at
             FROM crdt_docs
             WHERE family = ?1 AND entity_type = ?2 AND entity_id = ?3",
            params![family, key.entity_type, key.entity_id],
            |row| {
                let family_raw: String = row.get(0)?;
                let entity_type: String = row.get(1)?;
                let entity_id: String = row.get(2)?;
                let actor_hex: String = row.get(3)?;
                let doc_bytes: Vec<u8> = row.get(4)?;
                let heads_json: String = row.get(5)?;
                let type_version: String = row.get(6)?;
                let schema_hash: String = row.get(7)?;
                let updated_at: String = row.get(8)?;
                Ok((
                    family_raw,
                    entity_type,
                    entity_id,
                    actor_hex,
                    doc_bytes,
                    heads_json,
                    type_version,
                    schema_hash,
                    updated_at,
                ))
            },
        )
        .optional()?;

    let Some((
        family_raw,
        entity_type,
        entity_id,
        actor_hex,
        doc_bytes,
        heads_json,
        type_version,
        schema_hash,
        updated_at,
    )) = row
    else {
        return Ok(None);
    };

    let heads: Vec<String> = serde_json::from_str(&heads_json)
        .map_err(|e| CrdtStoreError::Codec(format!("invalid heads_json: {e}")))?;

    Ok(Some(StoredCrdtDoc {
        key: DocKey {
            family: parse_family(&family_raw)?,
            entity_type,
            entity_id,
        },
        actor_hex,
        doc_bytes,
        heads,
        type_version,
        schema_hash,
        updated_at,
    }))
}

#[allow(clippy::too_many_arguments)]
pub fn save_doc_in_tx(
    conn: &Connection,
    key: &DocKey,
    actor_hex: &str,
    doc_bytes: &[u8],
    heads_override: Option<&[String]>,
    type_version: &str,
    schema_hash: &str,
    local_device_id: &str,
    updated_at: &str,
) -> Result<Vec<String>, CrdtStoreError> {
    let family = family_as_str(key.family);
    let existing_actor: Option<String> = conn
        .query_row(
            "SELECT actor_hex FROM crdt_docs
             WHERE family = ?1 AND entity_type = ?2 AND entity_id = ?3",
            params![family, key.entity_type, key.entity_id],
            |row| row.get(0),
        )
        .optional()?;

    if let Some(expected) = existing_actor {
        if expected != actor_hex {
            return Err(CrdtStoreError::ActorMismatch {
                doc_id: key.entity_id.clone(),
                expected,
                found: actor_hex.to_string(),
            });
        }
    }

    let mut doc = AutoCommit::load(doc_bytes)
        .map_err(|e| CrdtStoreError::Codec(format!("automerge load failed: {e}")))?;
    let heads = match heads_override {
        Some(h) => {
            let _ = decode_heads_b64(h)?;
            h.to_vec()
        }
        None => encode_heads_b64(&doc.get_heads()),
    };
    let heads_json = serde_json::to_string(&heads)
        .map_err(|e| CrdtStoreError::Codec(format!("heads_json serialize: {e}")))?;

    conn.execute(
        "INSERT INTO crdt_docs (
            family, entity_type, entity_id, actor_hex, doc_bytes, heads_json,
            type_version, schema_hash, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(family, entity_type, entity_id) DO UPDATE SET
            doc_bytes = excluded.doc_bytes,
            heads_json = excluded.heads_json,
            type_version = excluded.type_version,
            schema_hash = excluded.schema_hash,
            updated_at = excluded.updated_at",
        params![
            family,
            key.entity_type,
            key.entity_id,
            actor_hex,
            doc_bytes,
            heads_json,
            type_version,
            schema_hash,
            updated_at,
        ],
    )?;

    let version_entity_type = match key.family {
        crdt::SyncFamily::Object | crdt::SyncFamily::Legacy | crdt::SyncFamily::TaskMerge => {
            "object"
        }
        _ => key.entity_type.as_str(),
    };
    crate::sync_versions::bump_sync_version_vector(
        conn,
        version_entity_type,
        &key.entity_id,
        local_device_id,
        false,
    )
    .map_err(CrdtStoreError::Sql)?;

    Ok(heads)
}

pub fn list_docs(conn: &Connection) -> Result<Vec<StoredCrdtDoc>, CrdtStoreError> {
    let mut stmt = conn.prepare(
        "SELECT family, entity_type, entity_id, actor_hex, doc_bytes, heads_json,
                type_version, schema_hash, updated_at
         FROM crdt_docs
         ORDER BY family, entity_type, entity_id",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Vec<u8>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut out = Vec::with_capacity(rows.len());
    for (
        family_raw,
        entity_type,
        entity_id,
        actor_hex,
        doc_bytes,
        heads_json,
        type_version,
        schema_hash,
        updated_at,
    ) in rows
    {
        let heads: Vec<String> = serde_json::from_str(&heads_json)
            .map_err(|e| CrdtStoreError::Codec(format!("invalid heads_json: {e}")))?;
        out.push(StoredCrdtDoc {
            key: DocKey {
                family: parse_family(&family_raw)?,
                entity_type,
                entity_id,
            },
            actor_hex,
            doc_bytes,
            heads,
            type_version,
            schema_hash,
            updated_at,
        });
    }
    Ok(out)
}
