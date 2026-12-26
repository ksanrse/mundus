use super::doc_io::{load_doc, save_doc_in_tx};
use super::quarantine::quarantine_in_tx;
use super::{family_as_str, CrdtStoreError};
use automerge::ActorId;
use crdt::{CanonicalPayload, CrdtMutation, CrdtTypeAdapter, DocKey, SyncFamily};
use domain::types::{MundusCoreObject, ObjectLink};
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub fn actor_hex_for_device(device_id: &str) -> String {
    let digest = Sha256::digest(device_id.as_bytes());
    ActorId::from(&digest[..16]).to_hex_string()
}

pub fn enroll_object_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    key: &DocKey,
    local_device_id: &str,
    updated_at: &str,
) -> Result<bool, CrdtStoreError> {
    if key.family == SyncFamily::Sequenced {
        let payload = super::sequenced::load_sequenced_payload(conn, key)?;
        let reg = adapter.registration();
        let doc_bytes = adapter.seed(&payload, local_device_id)?;
        let actor_hex = actor_hex_for_device(local_device_id);
        save_doc_in_tx(
            conn,
            key,
            &actor_hex,
            &doc_bytes,
            None,
            &reg.type_version,
            &reg.schema_hash,
            local_device_id,
            updated_at,
        )?;
        return Ok(true);
    }

    let obj = crate::objects::get_object(conn, &key.entity_id)
        .map_err(CrdtStoreError::Sql)?
        .ok_or_else(|| CrdtStoreError::ObjectNotFound(key.entity_id.clone()))?;

    if (obj.type_id == "core.task" || adapter.registration().family == SyncFamily::TaskMerge)
        && crate::task_merge::has_bootstrap(conn, &key.entity_id)
            .map_err(|e| CrdtStoreError::Sql(e.to_string()))?
    {
        return Err(CrdtStoreError::TaskMergeActive(key.entity_id.clone()));
    }

    let links_vec = crate::objects::list_object_links_for_source(conn, &key.entity_id)
        .map_err(CrdtStoreError::Sql)?;
    let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for l in links_vec {
        links
            .entry(l.link_type)
            .or_default()
            .push(l.target_object_id);
    }

    let payload = CanonicalPayload {
        id: obj.id.clone(),
        type_id: obj.type_id.clone(),
        type_version: obj.type_version.clone(),
        title: obj.title.clone(),
        content_json: obj.content_json.clone(),
        props_json: obj.props_json.clone(),
        links,
        created_at: obj.created_at.clone(),
        updated_at: obj.updated_at.clone(),
        deleted_at: obj.deleted_at.clone(),
    };

    let reg = adapter.registration();
    let seed_result = adapter
        .validate_write(&payload.props_json)
        .and_then(|()| adapter.seed(&payload, local_device_id));
    let doc_bytes = match seed_result {
        Ok(bytes) => bytes,
        Err(err) => {
            let q_json = serde_json::json!({
                "error": err.to_string(),
                "title": obj.title,
                "props": obj.props_json,
            })
            .to_string();
            quarantine_in_tx(
                conn,
                &obj.id,
                "crdt-phase1",
                &obj.type_id,
                &q_json,
                &reg.schema_hash,
                updated_at,
            )?;
            return Ok(false);
        }
    };

    let actor_hex = actor_hex_for_device(local_device_id);
    save_doc_in_tx(
        conn,
        key,
        &actor_hex,
        &doc_bytes,
        None,
        &reg.type_version,
        &reg.schema_hash,
        local_device_id,
        updated_at,
    )?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
pub fn apply_crdt_mutation_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    key: &DocKey,
    local_device_id: &str,
    mutation: &CrdtMutation,
    expected_conflict_digest: Option<&str>,
    updated_at: &str,
) -> Result<Vec<u8>, CrdtStoreError> {
    let stored =
        load_doc(conn, key)?.ok_or_else(|| CrdtStoreError::DocNotFound(key.entity_id.clone()))?;

    if let CrdtMutation::ResolveConflict {
        conflict_digest,
        resolution_id,
        ..
    } = mutation
    {
        if let Some(expected) = expected_conflict_digest {
            if expected != conflict_digest {
                return Err(CrdtStoreError::StaleConflictDigest {
                    resolution_id: resolution_id.clone(),
                    expected: expected.to_string(),
                    found: conflict_digest.clone(),
                });
            }
        }
        let current_sets = adapter.conflict_sets(&stored.doc_bytes)?;
        let active = current_sets.iter().any(|c| &c.digest == conflict_digest);
        if !active {
            let found = current_sets
                .first()
                .map(|c| c.digest.clone())
                .unwrap_or_else(|| "none".to_string());
            return Err(CrdtStoreError::StaleConflictDigest {
                resolution_id: resolution_id.clone(),
                expected: conflict_digest.clone(),
                found,
            });
        }
        conn.execute(
            "INSERT INTO crdt_resolution_guards (
                resolution_id, family, entity_type, entity_id, expected_conflict_digest, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(resolution_id) DO UPDATE SET
                expected_conflict_digest = excluded.expected_conflict_digest,
                updated_at = excluded.updated_at",
            params![
                resolution_id,
                family_as_str(key.family),
                key.entity_type,
                key.entity_id,
                conflict_digest,
                updated_at,
            ],
        )?;
    }

    let next_bytes = adapter.apply_mutation(&stored.doc_bytes, local_device_id, mutation)?;
    let reg = adapter.registration();
    let actor_hex = actor_hex_for_device(local_device_id);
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
    Ok(next_bytes)
}

pub(crate) fn project_to_tables_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    key: &DocKey,
    doc_bytes: &[u8],
    updated_at: &str,
) -> Result<(), CrdtStoreError> {
    if key.family == SyncFamily::Sequenced {
        return super::sequenced::project_sequenced_in_tx(
            conn, adapter, key, doc_bytes, updated_at,
        );
    }
    let mut payload = adapter.project(doc_bytes, &key.entity_id)?;
    if !adapter.field_exclusions().is_empty() {
        if let Some(existing) =
            crate::objects::get_object(conn, &key.entity_id).map_err(CrdtStoreError::Sql)?
        {
            if let (Some(dst), Some(src)) = (
                payload.props_json.as_object_mut(),
                existing.props_json.as_object(),
            ) {
                for excl in adapter.field_exclusions() {
                    let prop_name = excl.strip_prefix("props.").unwrap_or(excl);
                    if let Some(val) = src.get(prop_name) {
                        dst.insert(prop_name.to_string(), val.clone());
                    }
                }
            }
        }
    }
    let obj = MundusCoreObject {
        id: payload.id.clone(),
        type_id: payload.type_id.clone(),
        type_version: payload.type_version.clone(),
        title: payload.title.clone(),
        content_json: payload.content_json.clone(),
        props_json: payload.props_json.clone(),
        created_at: payload.created_at.clone(),
        updated_at: payload.updated_at.clone(),
        deleted_at: payload.deleted_at.clone(),
    };
    crate::objects::upsert_object(conn, &obj).map_err(CrdtStoreError::Sql)?;

    let existing_links = crate::objects::list_object_links_for_source(conn, &key.entity_id)
        .map_err(CrdtStoreError::Sql)?;
    for existing in &existing_links {
        let still_present = payload
            .links
            .get(&existing.link_type)
            .is_some_and(|targets| targets.contains(&existing.target_object_id));
        if !still_present {
            crate::objects::delete_object_link(conn, &existing.id).map_err(CrdtStoreError::Sql)?;
        }
    }
    for (rel_type, targets) in &payload.links {
        for target_id in targets {
            let target_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM objects WHERE id = ?1)",
                params![target_id],
                |row| row.get(0),
            )?;
            if !target_exists {
                continue;
            }
            let link = ObjectLink {
                id: format!("link:{}:{}:{}", key.entity_id, rel_type, target_id),
                source_object_id: key.entity_id.clone(),
                target_object_id: target_id.clone(),
                link_type: rel_type.clone(),
                created_at: updated_at.to_string(),
            };
            crate::objects::upsert_object_link_preserving_created_at(conn, &link)
                .map_err(CrdtStoreError::Sql)?;
        }
    }
    Ok(())
}
