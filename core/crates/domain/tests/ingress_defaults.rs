//! Ingress compatibility tests for `prepare_resolved_object`: the reviewed
//! defaults allowlist and the legacy deleted-payload compatibility.

use domain::r#type::definitions::canonical_type_registrations;
use domain::r#type::{prepare_resolved_object, CanonicalIngressError, TypeRegistration};
use domain::types::{MundusCoreObject, MundusCoreObjectWrite};
use serde_json::{json, Value};

fn registration(type_id: &str, version: &str) -> TypeRegistration {
    canonical_type_registrations()
        .expect("canonical registry loads")
        .into_iter()
        .find(|registration| registration.type_id == type_id && registration.version == version)
        .expect("registration exists")
}

fn write(type_id: &str, version: &str, props: Value) -> MundusCoreObjectWrite {
    MundusCoreObjectWrite {
        id: "object-1".into(),
        type_id: type_id.into(),
        type_version: Some(version.into()),
        title: "Object".into(),
        content_json: json!({"type": "doc", "content": [{"type": "paragraph"}]}),
        props_json: props,
        created_at: "2026-01-01T00:00:00.000Z".into(),
        updated_at: "2026-01-01T00:00:00.000Z".into(),
        deleted_at: None,
    }
}

fn prepare(write: MundusCoreObjectWrite) -> Result<MundusCoreObject, CanonicalIngressError> {
    let version = write.type_version.clone().expect("write carries a version");
    let registration = registration(&write.type_id, &version);
    let type_id = registration.type_id.clone();
    let version = registration.version.clone();
    prepare_resolved_object(write, &type_id, &version, Some(&registration))
}

fn time_entry_props() -> Value {
    json!({
        "startedAt": "2026-01-01T10:00:00.000Z",
        "endedAt": null,
        "billable": false,
        "source": "manual",
        "taskTitle": null
    })
}

#[test]
fn legacy_time_entry_without_extensions_ingresses_with_the_reviewed_default() {
    let object = prepare(write("core.time-entry", "0.1.0", time_entry_props()))
        .expect("legacy time-entry ingresses");
    assert_eq!(
        object.props_json,
        json!({
            "startedAt": "2026-01-01T10:00:00.000Z",
            "endedAt": null,
            "billable": false,
            "source": "manual",
            "taskTitle": null,
            "extensions": {}
        })
    );
}

#[test]
fn time_entry_with_extensions_keeps_them_and_present_values_win() {
    let mut props = time_entry_props();
    props["extensions"] = json!({"kept": true});
    props["source"] = json!("pomodoro");
    props["billable"] = json!(true);
    let object = prepare(write("core.time-entry", "0.1.0", props.clone()))
        .expect("time-entry with extensions ingresses");
    assert_eq!(
        object.props_json, props,
        "present values are never overwritten"
    );
}

#[test]
fn time_entry_with_a_wrong_field_type_is_still_rejected() {
    let mut props = time_entry_props();
    props["extensions"] = json!({});
    props["billable"] = json!("yes");
    let error = prepare(write("core.time-entry", "0.1.0", props))
        .expect_err("a wrong field type is rejected");
    assert_eq!(error.category, "invalid_request");
    assert_eq!(error.code, "canonical_field");
    assert_eq!(error.pointer.as_deref(), Some("/billable"));
}

#[test]
fn time_entry_missing_a_required_field_without_default_is_still_rejected() {
    let mut props = time_entry_props();
    props["extensions"] = json!({});
    props
        .as_object_mut()
        .expect("props object")
        .remove("startedAt");
    let error = prepare(write("core.time-entry", "0.1.0", props))
        .expect_err("startedAt has no default and stays required");
    assert_eq!(error.code, "canonical_field");
    assert_eq!(error.pointer.as_deref(), Some("/startedAt"));
}

#[test]
fn a_payload_that_already_validates_is_returned_unchanged() {
    let mut props = time_entry_props();
    props["extensions"] = json!({});
    let object = prepare(write("core.time-entry", "0.1.0", props.clone()))
        .expect("valid time-entry ingresses");
    assert_eq!(object.props_json, props);
}

#[test]
fn a_new_note_missing_a_required_field_is_still_rejected() {
    let error = prepare(write(
        "core.note",
        "0.2.0",
        json!({"kind": "note", "voice": null}),
    ))
    .expect_err("a live note without description is rejected");
    assert_eq!(error.code, "canonical_field");
    assert_eq!(error.pointer.as_deref(), Some("/description"));
}

#[test]
fn a_deleted_payload_is_still_validated_strictly_at_the_domain_funnel() {
    // The legacy soft-delete exception lives in the store ingress path only;
    // prepare_resolved_object itself must keep validating deleted payloads.
    let mut deleted = write("core.time-entry", "0.1.0", time_entry_props());
    deleted.props_json["extensions"] = json!({});
    deleted.props_json["billable"] = json!("yes");
    deleted.deleted_at = Some("2026-01-02T00:00:00.000Z".into());
    let error = prepare(deleted).expect_err("a deleted payload with a wrong type is rejected");
    assert_eq!(error.code, "canonical_field");
    assert_eq!(error.pointer.as_deref(), Some("/billable"));

    let mut deleted_note = write(
        "core.note",
        "0.2.0",
        json!({"kind": "note", "voice": null, "mobilePlainText": "old body"}),
    );
    deleted_note.deleted_at = Some("2026-01-02T00:00:00.000Z".into());
    let error = prepare(deleted_note).expect_err("a deleted note with old props is rejected here");
    assert_eq!(error.code, "canonical_field");
}
