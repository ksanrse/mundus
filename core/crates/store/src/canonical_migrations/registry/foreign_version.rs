//! A builtin type owns the definition stored under its live version.
//!
//! `types.register` writes a definition row for the version an application
//! speaks, so a profile can already carry someone else's content under the
//! label a later release adopts for its own schema. Refusing to open the
//! database over that leaves the user without an Engine, so the foreign row is
//! parked in `legacy_type_definition_archive` and the canonical definition
//! takes the label. Stored objects are unaffected here:
//! `canonical_migrations::core_objects` rewrites props by shape, not by the
//! version label they carry.

use super::*;
use chrono::Utc;
use domain::r#type::registry::canonicalize_type_version;
use domain::r#type::{TypeRegistration, TypeVersion};
use rusqlite::{params, Connection, OptionalExtension};

/// The definition columns of one `object_type_versions` row, in table order.
type StoredDefinition = (String, String, String, String, String, String);

/// Park a definition stored under `registration.version` that is not the
/// canonical one, so `install_definition` can write the shipped definition.
///
/// A database that keeps drifting must still open, so the archive keeps the
/// first foreign row it saw under `(type, version)` and a repeated divergence
/// only replaces the row in place.
pub(crate) fn replace_foreign_live_version(
    conn: &Connection,
    registration: &TypeRegistration,
) -> Result<(), RegistryError> {
    let Some(stored) = stored_definition(conn, registration)? else {
        return Ok(());
    };
    if stored == canonical_definition(registration)? {
        return Ok(());
    }
    archive_foreign_definition(conn, registration, &stored)?;
    conn.execute(
        "DELETE FROM object_type_versions WHERE type_id=?1 AND version=?2",
        params![registration.type_id, registration.version],
    )
    .map_err(storage)?;
    Ok(())
}

fn stored_definition(
    conn: &Connection,
    registration: &TypeRegistration,
) -> Result<Option<StoredDefinition>, RegistryError> {
    conn.query_row(
        concat!(
            "SELECT schema_json,ui_schema_json,content_contract_json,relations_json,",
            "sync_policy_json,schema_hash FROM object_type_versions WHERE type_id=?1 AND ",
            "version=?2"
        ),
        params![registration.type_id, registration.version],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        },
    )
    .optional()
    .map_err(storage)
}

fn canonical_definition(
    registration: &TypeRegistration,
) -> Result<StoredDefinition, RegistryError> {
    let canonical = canonicalize_type_version(&TypeVersion {
        type_id: registration.type_id.clone(),
        version: registration.version.clone(),
        schema_json: registration.schema_json.clone(),
        ui_schema_json: registration.ui_schema_json.clone(),
        content_contract_json: registration.content_contract_json.clone(),
        relations_json: registration.relations_json.clone(),
        sync_policy_json: registration.sync_policy_json.clone(),
        schema_hash: registration.schema_hash.clone(),
        created_at: registration.created_at.clone(),
    })
    .map_err(|detail| RegistryError::InvariantViolation { detail })?;
    Ok((
        canonical.schema_json,
        canonical.ui_schema_json,
        canonical.content_contract_json,
        canonical.relations_json,
        canonical.sync_policy_json,
        canonical.schema_hash,
    ))
}

/// The archive key of a parked definition. `@` keeps it out of the
/// `owner.type.name` namespace, so it cannot collide with a legacy type id.
fn foreign_definition_id(registration: &TypeRegistration) -> String {
    format!("{}@{}", registration.type_id, registration.version)
}

fn archive_foreign_definition(
    conn: &Connection,
    registration: &TypeRegistration,
    stored: &StoredDefinition,
) -> Result<(), RegistryError> {
    let payload = serde_json::json!({
        "typeId": registration.type_id,
        "version": registration.version,
        "schemaJson": stored.0,
        "uiSchemaJson": stored.1,
        "contentContractJson": stored.2,
        "relationsJson": stored.3,
        "syncPolicyJson": stored.4,
        "schemaHash": stored.5,
    });
    let summary = serde_json::json!({
        "reason": "foreignLiveVersion",
        "typeId": registration.type_id,
        "version": registration.version,
    });
    let summary_json = serde_json::to_string(&summary).map_err(storage)?;
    let versions_json = serde_json::to_string(&serde_json::json!([payload])).map_err(storage)?;
    conn.execute(
        concat!(
            "INSERT OR IGNORE INTO legacy_type_definition_archive(contract_version,",
            "legacy_type_id,canonical_type_id,summary_json,versions_json,",
            "inbound_aliases_json,source_hash,archived_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)"
        ),
        params![
            CONTRACT_VERSION,
            foreign_definition_id(registration),
            registration.type_id,
            summary_json,
            versions_json,
            "[]",
            hash(&payload)?,
            Utc::now().to_rfc3339()
        ],
    )
    .map(|_| ())
    .map_err(storage)
}
