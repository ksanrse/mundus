mod td;

use crate::service_layout::{SERVICE_NAMESPACE, SERVICE_SCHEMA_VERSION};
use crate::{
    CanonicalPayload, ConflictSet, ContentMode, ContractError, CrdtMutation, CrdtTypeAdapter,
    DeletionModel, ObjectTypeAdapter,
};
use automerge::AutoCommit;
use domain::r#type::definitions::canonical_type_registrations;
use domain::r#type::TypeRegistration;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn find_builtin(type_id: &str) -> TypeRegistration {
    canonical_type_registrations()
        .expect("canonical type registrations")
        .into_iter()
        .find(|r| r.type_id == type_id)
        .expect("builtin type registration must exist")
}

pub(super) fn tag_adapter() -> ObjectTypeAdapter {
    let reg = find_builtin("core.tag");
    ObjectTypeAdapter::from_type_registration(&reg, &BTreeMap::new(), Vec::new())
        .expect("core.tag adapter")
}

pub(super) fn tag_payload(id: &str, title: &str, deleted_at: Option<&str>) -> CanonicalPayload {
    CanonicalPayload {
        id: id.to_string(),
        type_id: "core.tag".to_string(),
        type_version: "0.1.0".to_string(),
        title: title.to_string(),
        content_json: json!({"type": "doc", "content": []}),
        props_json: json!({"color": "#ff0000", "extensions": {}}),
        links: BTreeMap::new(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
        deleted_at: deleted_at.map(str::to_owned),
    }
}

pub(super) fn merge_docs(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut doc_a = AutoCommit::load(a).expect("load a");
    let mut doc_b = AutoCommit::load(b).expect("load b");
    doc_a.merge(&mut doc_b).expect("merge");
    doc_a.save()
}

#[test]
fn service_v1_layout_and_no_dangling_zone() {
    let adapter = tag_adapter();
    assert_eq!(adapter.deletion_model(), DeletionModel::SoftDeleteAsData);
    assert_eq!(
        adapter.service_fields().schema_version,
        SERVICE_SCHEMA_VERSION
    );
    assert_eq!(adapter.service_fields().namespace, SERVICE_NAMESPACE);

    let bytes = adapter
        .seed(&tag_payload("tag-1", "Alpha", None), "dev-a")
        .expect("seed");
    let dump = adapter.canonical_dump(&bytes, "tag-1").expect("dump");
    let svc = &dump["service"];
    assert_eq!(svc["schemaVersion"], SERVICE_SCHEMA_VERSION);
    assert!(svc.get("deletion").is_some());
    assert!(svc.get("fieldIntents").is_some());
    assert!(svc.get("resolution").is_some());
    assert!(
        svc.get("dangling").is_none(),
        "v10 strict-local verdict forbids _service.dangling"
    );

    // project() must exclude _service
    let proj = adapter.project(&bytes, "tag-1").expect("project");
    assert_eq!(proj.title, "Alpha");
    assert!(proj.props_json.get("_service").is_none());
}

#[test]
fn conflict_set_digest_uses_v1_domain_and_is_canonical() {
    let c1 = ConflictSet::new("title", vec![json!({"b": 2, "a": 1}), json!("two")])
        .expect("conflict set");
    let c2 = ConflictSet::new("title", vec![json!({"a": 1, "b": 2}), json!("two")])
        .expect("conflict set");
    assert!(c1.digest.starts_with("sha256:"));
    assert_eq!(c1.digest.len(), 7 + 64);
    assert_eq!(c1.digest, c2.digest);
}

#[test]
fn sync_policy_default_deny_and_blocklist_gate() {
    let mut reg = find_builtin("core.tag");
    reg.type_id = "blocklist_obj".to_string();
    for bad_policy in [
        "",
        "{}",
        r#"{"scope":"local","include":["title"]}"#,
        r#"{"scope":"shared","include":[]}"#,
    ] {
        reg.sync_policy_json = bad_policy.to_string();
        let err = ObjectTypeAdapter::from_type_registration(&reg, &BTreeMap::new(), Vec::new())
            .expect_err("must deny missing or unclear syncPolicy");
        assert!(matches!(err, ContractError::SyncPolicyBlocked { .. }));
    }
}

#[test]
fn workout_obj_does_not_auto_alias_to_core_workout() {
    let mut reg = find_builtin("core.workout");
    reg.type_id = "workout_obj".to_string();
    reg.owner_kind = "legacy".to_string();
    reg.version = "0.0.0-legacy".to_string();

    let adapter = ObjectTypeAdapter::from_type_registration(&reg, &BTreeMap::new(), Vec::new())
        .expect("workout_obj separate registration");
    assert_eq!(adapter.registration().type_id, "workout_obj");
    assert_ne!(adapter.registration().type_id, "core.workout");

    // Explicit alias resolution works only when declared in alias_map.
    let mut aliases = BTreeMap::new();
    aliases.insert("legacy.tag".to_string(), "core.tag".to_string());
    let mut aliased_reg = find_builtin("core.tag");
    aliased_reg.type_id = "legacy.tag".to_string();
    let resolved = ObjectTypeAdapter::from_type_registration(&aliased_reg, &aliases, Vec::new())
        .expect("declared alias");
    assert_eq!(resolved.registration().type_id, "core.tag");
}

#[test]
fn core_file_excludes_local_path() {
    let reg = find_builtin("core.file");
    let adapter = ObjectTypeAdapter::from_type_registration(&reg, &BTreeMap::new(), Vec::new())
        .expect("core.file adapter");
    assert!(adapter
        .field_exclusions()
        .contains(&"props.localPath".to_string()));

    let payload = CanonicalPayload {
        id: "file-1".to_string(),
        type_id: "core.file".to_string(),
        type_version: "0.1.0".to_string(),
        title: "Doc".to_string(),
        content_json: json!({}),
        props_json: json!({
            "fileName": "report.pdf",
            "mimeType": "application/pdf",
            "sizeBytes": 128,
            "localPath": "/Users/secret/report.pdf"
        }),
        links: BTreeMap::new(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
        deleted_at: None,
    };
    adapter
        .validate_write(&payload.props_json)
        .expect("valid write");
    let bytes = adapter.seed(&payload, "dev-a").expect("seed");
    let bytes = adapter
        .apply_mutation(
            &bytes,
            "dev-a",
            &CrdtMutation::SetProp {
                name: "localPath".to_string(),
                value: Value::String("/Users/other/secret.pdf".to_string()),
            },
        )
        .expect("excluded prop mutation is no-op");
    let projected = adapter.project(&bytes, "file-1").expect("project");
    assert!(projected.props_json.get("localPath").is_none());
    assert_eq!(projected.props_json["fileName"], "report.pdf");
}

#[test]
fn core_tag_pilot_atomic_content_and_validation() {
    let adapter = tag_adapter();
    assert_eq!(adapter.doc_schema().content_mode, ContentMode::Atomic);
    assert!(adapter
        .validate_write(&json!({"color": "#00ff00", "extensions": {}}))
        .is_ok());
    assert!(adapter
        .validate_write(&json!({"color": "#00ff00", "extensions": {}, "extra": 1}))
        .is_err());

    let b0 = adapter
        .seed(&tag_payload("tag-p", "Pilot", None), "dev-a")
        .expect("seed");
    let b1 = adapter
        .apply_mutation(
            &b0,
            "dev-a",
            &CrdtMutation::SetContent(json!({"type": "doc", "content": [{"type": "paragraph"}]})),
        )
        .expect("set content A");
    let b2 = adapter
        .apply_mutation(
            &b0,
            "dev-b",
            &CrdtMutation::SetContent(json!({"type": "doc", "content": [{"type": "heading"}]})),
        )
        .expect("set content B");
    let merged = merge_docs(&b1, &b2);
    let conflicts = adapter.conflict_sets(&merged).expect("conflicts");
    assert!(conflicts
        .iter()
        .any(|c| c.unit == "content" && c.variants.len() == 2));
}
