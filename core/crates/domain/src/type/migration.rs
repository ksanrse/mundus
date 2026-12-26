//! Rewrite objects onto the live version of their `core.*` type.
//!
//! Mundus keeps exactly one live version per builtin type. Stored objects and
//! objects arriving over sync may still carry an older version or the older
//! prop shape, so one function — [`migrate`] — brings them forward. It is
//! idempotent: a second call on a migrated object reports no change.
//!
//! Only the types with a recorded rewrite are touched. `core.note` and
//! `core.person` lose the `extensions` bag (their 0.2.0 schemas forbid it) and
//! `core.task` only changes its version: links keep pointing at the same
//! objects, and relation targets are derived from the target's own `type_id`.

use crate::types::{MundusCoreObject, MundusCoreObjectWrite};
use serde_json::{Map, Value};

/// Version and props of an object payload after migration.
pub struct MigratedPayload {
    pub type_version: String,
    pub props_json: Value,
}

/// Current version and rewritten props for one object payload.
///
/// `None` when the type has no rewrite rule, i.e. the payload must be left
/// exactly as it is.
pub fn migrate_payload(
    type_id: &str,
    props_json: &Value,
) -> Result<Option<MigratedPayload>, String> {
    if !has_rewrite(type_id) {
        return Ok(None);
    }
    let type_version = crate::r#type::definitions::current_canonical_version(type_id)?
        .ok_or_else(|| format!("no live version is registered for '{type_id}'"))?;
    let mut props = props_json
        .as_object()
        .cloned()
        .ok_or_else(|| format!("'{type_id}' props must be a JSON object"))?;
    reshape_props(type_id, &mut props);
    Ok(Some(MigratedPayload {
        type_version,
        props_json: Value::Object(props),
    }))
}

/// Rewrite a stored or freshly decoded object in place. Returns whether
/// anything changed, so a caller can skip a row that is already current.
pub fn migrate(object: &mut MundusCoreObject) -> Result<bool, String> {
    let Some(payload) = migrate_payload(&object.type_id, &object.props_json)? else {
        return Ok(false);
    };
    if object.type_version == payload.type_version && object.props_json == payload.props_json {
        return Ok(false);
    }
    object.type_version = payload.type_version;
    object.props_json = payload.props_json;
    Ok(true)
}

/// Rewrite an inbound object write in place, before its type is resolved and
/// its props are validated. Returns whether anything changed.
pub fn migrate_write(object: &mut MundusCoreObjectWrite) -> Result<bool, String> {
    let Some(payload) = migrate_payload(&object.type_id, &object.props_json)? else {
        return Ok(false);
    };
    if object.type_version.as_deref() == Some(payload.type_version.as_str())
        && object.props_json == payload.props_json
    {
        return Ok(false);
    }
    object.type_version = Some(payload.type_version);
    object.props_json = payload.props_json;
    Ok(true)
}

/// Types with a props rewrite. Every other `core.*` type is left alone: its
/// version and props already describe the live contract.
fn has_rewrite(type_id: &str) -> bool {
    matches!(type_id, "core.note" | "core.person" | "core.task")
}

fn reshape_props(type_id: &str, props: &mut Map<String, Value>) -> bool {
    if !matches!(type_id, "core.note" | "core.person") {
        // `core.task` keeps its `extensions` bag: 0.2.0 still declares it.
        return false;
    }
    let mut changed = false;
    let extensions = match props.remove("extensions") {
        Some(Value::Object(extensions)) => {
            changed = true;
            Some(extensions)
        }
        Some(_) => {
            changed = true;
            None
        }
        None => None,
    };
    if type_id == "core.note" {
        if !props.contains_key("kind") {
            let kind = extensions
                .as_ref()
                .and_then(|extensions| extensions.get("entry_kind"))
                .and_then(Value::as_str)
                .filter(|kind| *kind == "journal")
                .unwrap_or("note");
            props.insert("kind".into(), Value::String(kind.to_owned()));
            changed = true;
        }
        if !props.contains_key("voice") {
            let voice = extensions
                .as_ref()
                .and_then(|extensions| extensions.get("voice"))
                .cloned()
                .unwrap_or(Value::Null);
            props.insert("voice".into(), voice);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::{migrate, migrate_write};
    use crate::types::{MundusCoreObject, MundusCoreObjectWrite};
    use serde_json::{json, Value};

    fn object(type_id: &str, type_version: &str, props: Value) -> MundusCoreObject {
        MundusCoreObject {
            id: "object-1".into(),
            type_id: type_id.into(),
            type_version: type_version.into(),
            title: "Object".into(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: props,
            created_at: "2026-01-01T00:00:00.000Z".into(),
            updated_at: "2026-01-01T00:00:00.000Z".into(),
            deleted_at: None,
        }
    }

    fn voice() -> Value {
        json!({"durationMs": 1200, "peaks": [0.1, 0.4], "data": "AAAA"})
    }

    #[test]
    fn note_migration_moves_the_journal_mark_and_the_voice_out_of_extensions() {
        let mut journal = object(
            "core.note",
            "0.1.0",
            json!({"description": null, "extensions": {"entry_kind": "journal", "voice": voice()}}),
        );
        assert!(migrate(&mut journal).expect("journal migrates"));
        assert_eq!(journal.type_version, "0.2.0");
        assert_eq!(
            journal.props_json,
            json!({"description": null, "kind": "journal", "voice": voice()})
        );

        let mut plain = object(
            "core.note",
            "0.1.0",
            json!({"description": "text", "extensions": {"entry_kind": "note"}}),
        );
        assert!(migrate(&mut plain).expect("note migrates"));
        assert_eq!(
            plain.props_json,
            json!({"description": "text", "kind": "note", "voice": null})
        );
    }

    #[test]
    fn note_migration_rewrites_the_old_shape_even_when_the_version_is_current() {
        // Atlas can set `typeVersion: 0.2.0` while the props still carry the
        // 0.1.0 `extensions` bag.
        let mut drifted = object(
            "core.note",
            "0.2.0",
            json!({"description": null, "extensions": {"entry_kind": "journal"}}),
        );
        assert!(migrate(&mut drifted).expect("drifted note migrates"));
        assert_eq!(
            drifted.props_json,
            json!({"description": null, "kind": "journal", "voice": null})
        );
    }

    #[test]
    fn migration_is_idempotent() {
        let mut note = object(
            "core.note",
            "0.1.0",
            json!({"description": null, "extensions": {"entry_kind": "journal", "voice": voice()}}),
        );
        assert!(migrate(&mut note).expect("note migrates"));
        let migrated = note.clone();
        assert!(!migrate(&mut note).expect("second call is a no-op"));
        assert_eq!(note, migrated);
    }

    #[test]
    fn migration_keeps_a_present_kind_and_drops_a_stale_extensions_bag() {
        let mut note = object(
            "core.note",
            "0.2.0",
            json!({"description": null, "kind": "note", "voice": voice(), "extensions": {}}),
        );
        assert!(migrate(&mut note).expect("note migrates"));
        assert_eq!(
            note.props_json,
            json!({"description": null, "kind": "note", "voice": voice()})
        );
    }

    #[test]
    fn person_migration_only_drops_extensions() {
        let mut person = object(
            "core.person",
            "0.1.0",
            json!({
                "firstName": "Джон", "lastName": "Доу", "patronymic": null,
                "birthDate": null, "extensions": {"phone": "+1"}
            }),
        );
        assert!(migrate(&mut person).expect("person migrates"));
        assert_eq!(person.type_version, "0.2.0");
        assert_eq!(
            person.props_json,
            json!({
                "firstName": "Джон", "lastName": "Доу", "patronymic": null, "birthDate": null
            })
        );
        assert!(!migrate(&mut person).expect("second call is a no-op"));
    }

    #[test]
    fn task_migration_only_changes_the_version() {
        let props = json!({"state": {"kind": "open", "at": null}, "extensions": {}});
        let mut task = object("core.task", "0.1.0", props.clone());
        assert!(migrate(&mut task).expect("task migrates"));
        assert_eq!(task.type_version, "0.2.0");
        assert_eq!(task.props_json, props, "task props keep their extensions");
        assert!(!migrate(&mut task).expect("second call is a no-op"));
    }

    #[test]
    fn types_without_a_rewrite_rule_are_untouched() {
        let props = json!({"color": null, "extensions": {"a": 1}});
        let mut tag = object("core.tag", "0.0.0-legacy", props.clone());
        assert!(!migrate(&mut tag).expect("tag is not migrated"));
        assert_eq!(tag.type_version, "0.0.0-legacy");
        assert_eq!(tag.props_json, props);

        let mut custom = object("com.example.custom", "0.1.0", json!({}));
        assert!(!migrate(&mut custom).expect("application types are not migrated"));
        assert_eq!(custom.type_version, "0.1.0");
    }

    #[test]
    fn write_migration_rewrites_the_payload_before_resolution() {
        let mut write = MundusCoreObjectWrite {
            id: "object-1".into(),
            type_id: "core.note".into(),
            type_version: Some("0.1.0".into()),
            title: "Note".into(),
            content_json: json!({"type": "doc", "content": []}),
            props_json: json!({"description": null, "extensions": {"entry_kind": "journal"}}),
            created_at: "2026-01-01T00:00:00.000Z".into(),
            updated_at: "2026-01-01T00:00:00.000Z".into(),
            deleted_at: None,
        };
        assert!(migrate_write(&mut write).expect("write migrates"));
        assert_eq!(write.type_version.as_deref(), Some("0.2.0"));
        assert_eq!(
            write.props_json,
            json!({"description": null, "kind": "journal", "voice": null})
        );
        assert!(!migrate_write(&mut write).expect("second call is a no-op"));
    }
}
