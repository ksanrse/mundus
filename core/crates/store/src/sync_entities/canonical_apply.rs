use domain::hlc::HLC;
use domain::types::{MundusCoreObject, MundusCoreObjectWrite, ObjectLink, SyncEntity};
use rusqlite::{params, Connection};
use serde_json::{Map, Value};

use super::InboundObjectRevision;

/// Migrated copy of an inbound object entity: the live type version and the
/// rewritten props when the type has a rewrite rule, otherwise the entity as
/// it arrived.
///
/// Sync is the second caller of `domain::r#type::migrate`: a peer that has not
/// been upgraded yet still sends 0.1.0 payloads, and they must land on the
/// live version instead of being parked as pending or rejected.
pub fn migrate_inbound_object_entity(entity: &SyncEntity) -> Result<SyncEntity, String> {
    if entity.entity_type != "object" || entity.deleted == Some(true) {
        return Ok(entity.clone());
    }
    let Some(type_id) = entity.data.get("typeId").and_then(Value::as_str) else {
        return Ok(entity.clone());
    };
    let Some(props) = entity.data.get("propsJson") else {
        return Ok(entity.clone());
    };
    let type_version = entity
        .data
        .get("typeVersion")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(payload) = domain::r#type::migration::migrate_payload(type_id, type_version, props)?
    else {
        return Ok(entity.clone());
    };
    let mut migrated = entity.clone();
    migrated
        .data
        .insert("typeVersion".into(), Value::String(payload.type_version));
    migrated.data.insert("propsJson".into(), payload.props_json);
    Ok(migrated)
}

/// Prop fields a verified legacy soft-delete note may carry: the 0.2.0
/// `kind`/`voice`/`description` plus the old field names found on legacy
/// deleted notes (`__untitledTitle`, `mobilePlainText`, `source`,
/// `mobileType`). Anything else means the payload is not a known legacy
/// shape and keeps the strict validation.
const LEGACY_SOFT_DELETE_NOTE_PROPS: &[&str] = &[
    "kind",
    "voice",
    "description",
    "__untitledTitle",
    "mobilePlainText",
    "source",
    "mobileType",
];

/// Whether an inbound object entity is a verified legacy soft-delete note:
/// `core.note`, a well-formed `deletedAt` marker, and only known legacy prop
/// fields. Such payloads froze the prop (and sometimes content) shape of
/// their time, so strict validation rejected the deletion on every sync
/// cycle. The exception is ingress-only — local writes never come through
/// here — and note-only; every other type and every malformed marker keeps
/// the full strict validation.
fn is_legacy_soft_delete_note(data: &Map<String, Value>) -> bool {
    if data.get("typeId").and_then(Value::as_str) != Some("core.note") {
        return false;
    }
    let Some(deleted_at) = data.get("deletedAt").and_then(Value::as_str) else {
        return false;
    };
    if chrono::DateTime::parse_from_rfc3339(deleted_at).is_err() {
        return false;
    }
    let Some(props) = data.get("propsJson").and_then(Value::as_object) else {
        return false;
    };
    props
        .keys()
        .all(|key| LEGACY_SOFT_DELETE_NOTE_PROPS.contains(&key.as_str()))
}

/// Prepare a verified legacy soft-delete note without strict props/content
/// validation. Identity resolution is identical to `prepare_object`; the
/// registration is deliberately not passed to `prepare_resolved_object`,
/// whose canonical validation is what rejected these deletions. The object
/// keeps its `deleted_at` marker and payload data, and the caller applies it
/// through the ordinary soft-delete snapshot flow (sync version `deleted=0`,
/// no tombstone), exactly like the device that produced the payload.
fn prepare_legacy_soft_delete_note(
    connection: &Connection,
    input: MundusCoreObjectWrite,
) -> Result<MundusCoreObject, domain::r#type::CanonicalIngressError> {
    let requested_version = input.type_version.clone();
    let (canonical_type_id, resolved_version) = crate::type_registry::resolve_object_type_identity(
        connection,
        &input.type_id,
        requested_version.as_deref(),
    )
    .map_err(|_| domain::r#type::CanonicalIngressError::invalid("unknown_type_or_version"))?;
    domain::r#type::prepare_resolved_object(input, &canonical_type_id, &resolved_version, None)
}

pub fn apply_canonical_object_entity(
    connection: &Connection,
    entity: &SyncEntity,
) -> Result<domain::sync_storage::InboundApplyOutcome, String> {
    let entity = migrate_inbound_object_entity(entity)?;
    let type_id = entity
        .data
        .get("typeId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .map(Some)
        .unwrap_or(
            crate::objects::get_object(connection, &entity.id)?.map(|object| object.type_id),
        );
    let task_session = crate::task_merge::SqliteTaskMutationSession::new(connection);
    if entity.deleted == Some(true) && type_id.as_deref() == Some("core.task") {
        return apply_remote_task_delete(connection, &entity);
    }
    let current = crate::sync_versions::object_revision(connection, &entity.id)?;
    if current
        .as_deref()
        .is_some_and(|hlc| HLC::compare_str(&entity.hlc, hlc) != std::cmp::Ordering::Greater)
    {
        return Ok(domain::sync_storage::InboundApplyOutcome::Stale);
    }
    connection
        .execute_batch("SAVEPOINT canonical_sync_object")
        .map_err(|error| error.to_string())?;
    let result = (|| {
        if entity.deleted == Some(true) {
            crate::objects::delete_object(connection, &entity.id)?;
            connection
                .execute(
                    concat!(
                        "INSERT INTO object_sync_versions(object_id,hlc,deleted) VALUES(?1,?2,1) ",
                        "ON ",
                        "CONFLICT(object_id) DO UPDATE SET hlc=excluded.hlc,deleted=1 WHERE ",
                        "excluded.hlc > object_sync_versions.hlc"
                    ),
                    params![entity.id, entity.hlc],
                )
                .map_err(|error| error.to_string())?;
            crate::sync_tombstones::upsert(connection, &entity)?;
            return Ok(None);
        }

        let mut data = entity.data.clone();
        data.insert("id".into(), Value::String(entity.id.clone()));
        let input: MundusCoreObjectWrite = serde_json::from_value(Value::Object(data.clone()))
            .map_err(|error| error.to_string())?;
        let input_type_version = input.type_version.clone();
        let object = if domain::r#type::definitions::canonical_type_registrations()
            .map_err(|error| error.to_string())?
            .iter()
            .any(|registration| registration.type_id == input.type_id)
        {
            if is_legacy_soft_delete_note(&data) {
                prepare_legacy_soft_delete_note(connection, input)
                    .map_err(|error| error.to_string())?
            } else {
                crate::object_write::prepare_object(connection, input)
                    .map_err(|error| error.to_string())?
            }
        } else {
            // Preserve the wire version for generic Phase 2 objects.
            input.with_type_version(
                input_type_version
                    .unwrap_or_else(|| domain::r#type::registry::LEGACY_VERSION.to_string()),
            )
        };

        let links: Vec<ObjectLink> = data
            .get("links")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map_err(|error| error.to_string())?
            .unwrap_or_default();
        if object.type_id == "core.task" {
            let outcome = crate::task_mutation::apply_inbound_task_mutation(
                &task_session,
                crate::task_mutation::InboundTaskMutation::CanonicalEntitySnapshot {
                    object: &object,
                    links: &links,
                    source_hlc: &entity.hlc,
                },
            )
            .map_err(|error| error.to_string())?;
            return Ok(Some(match outcome {
                crate::task_mutation::InboundTaskMutationOutcome::Applied => {
                    domain::sync_storage::InboundApplyOutcome::Applied
                }
                crate::task_mutation::InboundTaskMutationOutcome::Stale => {
                    domain::sync_storage::InboundApplyOutcome::Stale
                }
            }));
        }
        let outcome = crate::sync_entities::apply_inbound_object_snapshot(
            connection,
            &object,
            &links,
            &entity.hlc,
            InboundObjectRevision::Canonical,
        )?;
        Ok((outcome != domain::sync_storage::InboundApplyOutcome::Applied).then_some(outcome))
    })();

    match result {
        Ok(outcome) => connection
            .execute_batch("RELEASE canonical_sync_object")
            .map(|()| outcome.unwrap_or(domain::sync_storage::InboundApplyOutcome::Applied))
            .map_err(|error| error.to_string()),
        Err(error) => {
            let _ = connection
                .execute_batch("ROLLBACK TO canonical_sync_object; RELEASE canonical_sync_object");
            Err(error)
        }
    }
}

pub fn apply_remote_task_delete(
    connection: &Connection,
    entity: &SyncEntity,
) -> Result<domain::sync_storage::InboundApplyOutcome, String> {
    connection
        .execute_batch("SAVEPOINT canonical_sync_task_delete")
        .map_err(|error| error.to_string())?;
    let session = crate::task_merge::SqliteTaskMutationSession::new(connection);
    let result = crate::task_mutation::apply_inbound_task_mutation(
        &session,
        crate::task_mutation::InboundTaskMutation::RemoteHardDelete { entity },
    )
    .map_err(|error| error.to_string());
    match result {
        Ok(outcome) => {
            connection
                .execute_batch("RELEASE canonical_sync_task_delete")
                .map_err(|error| error.to_string())?;
            Ok(match outcome {
                crate::task_mutation::InboundTaskMutationOutcome::Applied => {
                    domain::sync_storage::InboundApplyOutcome::Applied
                }
                crate::task_mutation::InboundTaskMutationOutcome::Stale => {
                    domain::sync_storage::InboundApplyOutcome::Stale
                }
            })
        }
        Err(error) => {
            let _ = connection.execute_batch(
                "ROLLBACK TO canonical_sync_task_delete; RELEASE canonical_sync_task_delete",
            );
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::apply_canonical_object_entity;
    use crate::schema::CREATE_TABLES;
    use domain::sync_storage::InboundApplyOutcome;
    use domain::types::SyncEntity;
    use rusqlite::Connection;
    use serde_json::{json, Map};

    #[test]
    fn canonical_entity_apply_keeps_wire_version_for_generic_types() {
        let connection = Connection::open_in_memory().expect("open in-memory database");
        connection
            .execute_batch(CREATE_TABLES)
            .expect("create schema");
        connection
            .execute_batch(
                "CREATE TABLE object_sync_versions (
                    object_id TEXT PRIMARY KEY,
                    hlc TEXT NOT NULL,
                    deleted INTEGER NOT NULL DEFAULT 0
                );",
            )
            .expect("create object sync versions");
        connection
            .execute(
                concat!(
                    "INSERT INTO object_types(id,name,schema_json,ui_schema_json,",
                    "created_at,updated_at) VALUES('custom','Custom','{}','{}','now','now')"
                ),
                [],
            )
            .expect("insert custom type");
        let entity = SyncEntity {
            entity_type: "object".into(),
            id: "custom-1".into(),
            data: Map::from_iter([
                ("typeId".into(), json!("custom")),
                ("typeVersion".into(), json!("2.3.4")),
                ("title".into(), json!("Custom object")),
                ("props".into(), json!({})),
                ("links".into(), json!([])),
                ("createdAt".into(), json!("2026-10-20T10:00:00.000Z")),
                ("updatedAt".into(), json!("2026-10-20T10:00:00.000Z")),
            ]),
            hlc: "2026-10-20T10:00:00.000Z-0000000000@device".into(),
            deleted: None,
            origin_device_id: None,
            origin_seq: None,
        };
        assert_eq!(
            apply_canonical_object_entity(&connection, &entity).expect("apply object"),
            InboundApplyOutcome::Applied
        );
        let version: String = connection
            .query_row(
                "SELECT type_version FROM objects WHERE id='custom-1'",
                [],
                |row| row.get(0),
            )
            .expect("read persisted version");
        assert_eq!(version, "2.3.4");
    }
}
