use super::{family_as_str, CrdtStoreError};
use crdt::{
    builtin_object_adapters, AdapterRegistration, CrdtTypeAdapter, ObjectTypeAdapter,
    TaskCrdtAdapter,
};
use domain::r#type::{canonical_value, TypeRegistration};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Hooks CRDT seed/enroll/transition failures into the existing
/// `object_migration_quarantine` table instead of inventing a parallel table.
pub fn quarantine_in_tx(
    conn: &Connection,
    object_id: &str,
    contract_version: &str,
    source_type_id: &str,
    fields_json: &str,
    source_hash: &str,
    updated_at: &str,
) -> Result<(), CrdtStoreError> {
    crate::objects::upsert_migration_quarantine(
        conn,
        object_id,
        contract_version,
        source_type_id,
        fields_json,
        source_hash,
        updated_at,
    )
    .map_err(CrdtStoreError::Sql)
}

pub fn register_type_adapter_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    status: &str,
) -> Result<(), CrdtStoreError> {
    let reg = adapter.registration();
    let declared = serde_json::json!({
        "registration": reg,
        "docSchema": adapter.doc_schema(),
        "fieldExclusions": adapter.field_exclusions(),
        "deletionModel": "SoftDeleteAsData",
        "serviceFields": adapter.service_fields(),
        "references": adapter.references(),
        "transitions": adapter.transitions(),
    });
    let canonical_bytes = serde_json::to_vec(&canonical_value(&declared))
        .map_err(|e| CrdtStoreError::Codec(format!("canonical adapter json: {e}")))?;
    let declared_json = String::from_utf8(canonical_bytes.clone())
        .map_err(|e| CrdtStoreError::Codec(format!("utf8 adapter json: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(b"ark-crdt-adapter-v1\0");
    hasher.update(&canonical_bytes);
    let payload_sha256 = format!("sha256:{:x}", hasher.finalize());

    conn.execute(
        "INSERT INTO crdt_type_adapters (
            type_id, type_version, schema_hash, adapter_version,
            family, declared_json, payload_sha256, status
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(type_id, type_version, schema_hash, adapter_version) DO UPDATE SET
            declared_json = excluded.declared_json,
            payload_sha256 = excluded.payload_sha256,
            status = excluded.status",
        params![
            reg.type_id,
            reg.type_version,
            reg.schema_hash,
            reg.adapter_version,
            family_as_str(reg.family),
            declared_json,
            payload_sha256,
            status,
        ],
    )?;
    Ok(())
}

/// Registers all Phase 2 built-in object adapters (`M3`–`M7`) and `core.task`
/// (`M2`) idempotently into `crdt_type_adapters`.
pub fn register_builtin_adapters_in_tx(
    conn: &Connection,
    status: &str,
) -> Result<Vec<AdapterRegistration>, CrdtStoreError> {
    let mut registered = Vec::new();
    for adapter in builtin_object_adapters()? {
        register_type_adapter_in_tx(conn, &adapter, status)?;
        registered.push(adapter.registration().clone());
    }
    let task_adapter = TaskCrdtAdapter::from_builtin()?;
    register_type_adapter_in_tx(conn, &task_adapter, status)?;
    registered.push(task_adapter.registration().clone());
    Ok(registered)
}

/// Registers Phase 3 sequenced usage adapters (`usage_day`, `usage_session`,
/// `usage_event`) idempotently into `crdt_type_adapters`.
pub fn register_usage_adapters_in_tx(
    conn: &Connection,
    status: &str,
) -> Result<Vec<AdapterRegistration>, CrdtStoreError> {
    let day = crdt::UsageDayAdapter::new();
    let session = crdt::UsageSessionAdapter::new();
    let event = crdt::UsageEventAdapter::new();
    let adapters: [&dyn CrdtTypeAdapter; 3] = [&day, &session, &event];
    let mut registered = Vec::with_capacity(adapters.len());
    for adapter in adapters {
        register_type_adapter_in_tx(conn, adapter, status)?;
        registered.push(adapter.registration().clone());
    }
    Ok(registered)
}

/// Resolves a runtime `TypeRegistration` from `object_types` (and
/// `object_type_versions` / `object_type_aliases` when present) and builds a
/// `CrdtTypeAdapter`, enforcing the `syncPolicy` security gate.
pub fn resolve_runtime_adapter(
    conn: &Connection,
    type_id: &str,
) -> Result<Box<dyn CrdtTypeAdapter>, CrdtStoreError> {
    let mut alias_map = BTreeMap::new();
    let has_aliases: bool = conn.query_row(
        concat!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master ",
            "WHERE type='table' AND name='object_type_aliases')"
        ),
        [],
        |row| row.get::<_, i64>(0),
    )? != 0;
    if has_aliases {
        let mut stmt = conn.prepare("SELECT alias, canonical_type_id FROM object_type_aliases")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (alias, canonical) = row?;
            alias_map.insert(alias, canonical);
        }
    }

    let resolved_id = alias_map
        .get(type_id)
        .cloned()
        .unwrap_or_else(|| type_id.to_string());

    match resolved_id.as_str() {
        crdt::USAGE_DAY_TYPE_ID => return Ok(Box::new(crdt::UsageDayAdapter::new())),
        crdt::USAGE_SESSION_TYPE_ID => return Ok(Box::new(crdt::UsageSessionAdapter::new())),
        crdt::USAGE_EVENT_TYPE_ID => return Ok(Box::new(crdt::UsageEventAdapter::new())),
        _ => {}
    }

    let reg = load_runtime_type_registration(conn, &resolved_id)?;
    if reg.type_id == "core.task" {
        return Ok(Box::new(TaskCrdtAdapter::from_type_registration(
            &reg,
            &alias_map,
            Vec::new(),
        )?));
    }
    Ok(Box::new(ObjectTypeAdapter::from_type_registration(
        &reg,
        &alias_map,
        Vec::new(),
    )?))
}

fn load_runtime_type_registration(
    conn: &Connection,
    type_id: &str,
) -> Result<TypeRegistration, CrdtStoreError> {
    let row = conn
        .query_row(
            "SELECT id, name, schema_json, ui_schema_json, current_version, system_locked
             FROM object_types WHERE id = ?1",
            params![type_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CrdtStoreError::ObjectNotFound(format!("object_type {type_id}")))?;

    let (id, name, schema_json, ui_schema_json, current_version, system_locked) = row;
    let has_versions: bool = conn.query_row(
        concat!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master ",
            "WHERE type='table' AND name='object_type_versions')"
        ),
        [],
        |row| row.get::<_, i64>(0),
    )? != 0;

    let version_row: Option<(String, String, String, String, String)> = if has_versions {
        let exact: Option<(String, String, String, String, String)> = conn
            .query_row(
                concat!(
                    "SELECT version, content_contract_json, relations_json, ",
                    "sync_policy_json, schema_hash ",
                    "FROM object_type_versions WHERE type_id = ?1 AND version = ?2"
                ),
                params![id, current_version],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        match exact {
            Some((_, _, _, ref sp, _)) if sp.trim() == "{}" || sp.trim().is_empty() => conn
                .query_row(
                    concat!(
                        "SELECT version, content_contract_json, relations_json, ",
                        "sync_policy_json, schema_hash ",
                        "FROM object_type_versions ",
                        "WHERE type_id = ?1 AND sync_policy_json != '{}' ",
                        "AND sync_policy_json != '' ORDER BY created_at DESC LIMIT 1"
                    ),
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?
                .or(exact),
            other => other,
        }
    } else {
        None
    };

    let (version, content_contract_json, relations_json, sync_policy_json, schema_hash) =
        if let Some(v) = version_row {
            v
        } else {
            let mut hasher = Sha256::new();
            hasher.update(schema_json.as_bytes());
            let hash = format!("sha256:{:x}", hasher.finalize());
            (
                current_version,
                "{}".to_string(),
                "[]".to_string(),
                "{}".to_string(),
                hash,
            )
        };

    let owner_kind = if system_locked != 0 {
        "core".to_string()
    } else if version.contains("legacy") || !id.contains('.') {
        "legacy".to_string()
    } else {
        "app".to_string()
    };

    Ok(TypeRegistration {
        type_id: id,
        name,
        version,
        owner_kind,
        owner_id: None,
        base_type_id: None,
        schema_json,
        ui_schema_json,
        content_contract_json,
        relations_json,
        sync_policy_json,
        schema_hash,
        aliases: Vec::new(),
        status: "active".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
    })
}
