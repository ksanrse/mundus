use super::{is_readable_stored_version, migrate, migrate_write};
use crate::r#type::definitions::canonical_version_transitions;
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
fn undeclared_versions_are_not_version_bumped() {
    // Only a transition the type author declared moves a payload onto the
    // live version; an undeclared version is left exactly as it was written.
    let props = json!({"state": {"kind": "open", "at": null}, "extensions": {}});
    let mut task = object("core.task", "0.0.9", props.clone());
    assert!(!migrate(&mut task).expect("undeclared version is left alone"));
    assert_eq!(task.type_version, "0.0.9");
    assert_eq!(task.props_json, props);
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

#[test]
fn rewritten_types_declare_their_010_to_020_transition() {
    let transitions = canonical_version_transitions().expect("transitions parse");
    for type_id in ["core.task", "core.note", "core.person"] {
        assert!(
            transitions.iter().any(|transition| {
                transition.type_id == type_id
                    && transition.from_version == "0.1.0"
                    && transition.to_version == "0.2.0"
            }),
            "{type_id} declares its 0.1.0 -> 0.2.0 transition"
        );
    }
    assert!(
        !transitions
            .iter()
            .any(|transition| transition.type_id == "core.tag"),
        "core.tag declares no transition"
    );
}

#[test]
fn readable_versions_cover_the_live_version_and_declared_legacy_ones() {
    assert!(is_readable_stored_version("core.task", "0.2.0"));
    assert!(is_readable_stored_version("core.task", "0.1.0"));
    assert!(!is_readable_stored_version("core.task", "0.0.9"));
    assert!(!is_readable_stored_version("com.example.custom", "0.1.0"));
}
