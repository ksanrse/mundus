use kernel::canonical_types::definitions::canonical_type_registrations;
use kernel::canonical_types::validation::{validate_canonical, CanonicalValidationCode};
use serde_json::{json, Value};

pub(super) fn registration(type_id: &str) -> kernel::type_registry::TypeRegistration {
    canonical_type_registrations()
        .unwrap()
        .into_iter()
        .find(|registration| registration.type_id == type_id)
        .unwrap()
}

pub(super) fn valid_task_props() -> Value {
    json!({
        "state": {"kind":"open", "at":null},
        "planning": {"kind":"inbox", "period":"any", "date":null},
        "deadline": null, "reminders": [], "recurrence": null,
        "priority": "none", "checklist": [],
        "extensions": { "vendor": { "opaque": true } }
    })
}

pub(super) fn valid_doc() -> Value {
    json!(
        {"type":"doc",
        "content":[{"type":"paragraph",
        "content":[{"type":"text",
        "text":"hello",
        "marks":[{"type":"bold"}]}]}]})
}

pub(super) fn error(
    type_id: &str,
    props: Value,
    content: Value,
) -> kernel::canonical_types::validation::CanonicalValidationError {
    validate_canonical(&registration(type_id), &props, &content).unwrap_err()
}

fn with_contract(
    mut registration: kernel::type_registry::TypeRegistration,
    contract: Value,
) -> kernel::type_registry::TypeRegistration {
    registration.content_contract_json = serde_json::to_string(&contract).unwrap();
    registration
}

fn content_contract_error(
    contract: Value,
) -> kernel::canonical_types::validation::CanonicalValidationError {
    validate_canonical(
        &with_contract(registration("core.note"), contract),
        &json!({"description":null,"kind":"note","voice":null}),
        &valid_doc(),
    )
    .unwrap_err()
}

#[test]
fn malformed_content_contract_is_an_invariant_at_stable_pointer() {
    let mut malformed_registration = registration("core.note");
    malformed_registration.content_contract_json = "{".into();
    let failure = validate_canonical(
        &malformed_registration,
        &json!({"description":null,"kind":"note","voice":null}),
        &valid_doc(),
    )
    .unwrap_err();
    assert_eq!(failure.code, CanonicalValidationCode::InvariantViolation);
    assert_eq!(failure.pointer, "");
    assert_eq!(failure.keyword.as_deref(), Some("contentContract"));

    let mut contract: Value =
        serde_json::from_str(&registration("core.note").content_contract_json).unwrap();
    contract["mediaType"] = json!("application/vnd.kosmos.unknown");
    let failure = content_contract_error(contract);
    assert_eq!(failure.code, CanonicalValidationCode::InvariantViolation);
    assert_eq!(failure.pointer, "/mediaType");
}

#[test]
fn content_contract_shape_and_parity_fail_closed_before_payload_validation() {
    let base: Value =
        serde_json::from_str(&registration("core.note").content_contract_json).unwrap();
    for (field, value) in [
        ("mediaType", json!(4)),
        ("version", json!("1")),
        ("rootType", json!("paragraph")),
        ("allowedNodes", json!("doc")),
        ("allowedMarks", json!(["bold", 4])),
        ("attributes", json!([])),
    ] {
        let mut contract = base.clone();
        contract[field] = value;
        let failure = content_contract_error(contract);
        assert_eq!(
            failure.code,
            CanonicalValidationCode::InvariantViolation,
            "{field}"
        );
        assert_eq!(failure.pointer, format!("/{field}"), "{field}");
    }
    let mut contract = base.clone();
    contract["allowedNodes"]
        .as_array_mut()
        .unwrap()
        .push(json!("futureNode"));
    let failure = content_contract_error(contract);
    assert_eq!(failure.code, CanonicalValidationCode::InvariantViolation);
    assert_eq!(failure.pointer, "/allowedNodes");

    for field in [
        "mediaType",
        "version",
        "rootType",
        "allowedNodes",
        "allowedMarks",
        "attributes",
    ] {
        let mut contract = base.clone();
        contract.as_object_mut().unwrap().remove(field);
        let failure = content_contract_error(contract);
        assert_eq!(
            failure.code,
            CanonicalValidationCode::InvariantViolation,
            "{field}"
        );
        assert_eq!(failure.pointer, format!("/{field}"), "{field}");
    }
    let mut contract = base;
    contract["extra"] = json!(true);
    let failure = content_contract_error(contract);
    assert_eq!(failure.code, CanonicalValidationCode::InvariantViolation);
    assert_eq!(failure.pointer, "/extra");
}

#[test]
fn schema_keyword_values_are_definition_invariants_recursively() {
    let cases = [
        ("$schema", json!("wrong"), "/$schema"),
        ("type", json!(123), "/properties/state/properties/kind/type"),
        ("required", json!("description"), "/required"),
        ("required", json!([4]), "/required"),
        ("properties", json!([]), "/properties"),
        (
            "additionalProperties",
            json!("false"),
            "/additionalProperties",
        ),
        (
            "enum",
            json!("todo"),
            "/properties/state/properties/kind/enum",
        ),
        (
            "minimum",
            json!("1"),
            "/properties/recurrence/properties/interval/minimum",
        ),
        ("maximum", json!([]), "/properties/priority/maximum"),
        (
            "minLength",
            json!(-1),
            "/properties/checklist/items/minLength",
        ),
        ("items", json!([]), "/properties/checklist/items/items"),
        (
            "uniqueItems",
            json!("true"),
            "/properties/checklist/items/uniqueItems",
        ),
        (
            "format",
            json!(false),
            "/properties/planning/properties/date/format",
        ),
    ];
    for (keyword, value, expected_pointer) in cases {
        let mut registration = registration("core.task");
        let mut schema: Value = serde_json::from_str(&registration.schema_json).unwrap();
        let target = if expected_pointer.starts_with("/properties/checklist") {
            &mut schema["properties"]["checklist"]["items"]
        } else if expected_pointer.contains("recurrence/properties/interval") {
            &mut schema["properties"]["recurrence"]["properties"]["interval"]
        } else if expected_pointer.contains("userRating") {
            &mut schema["properties"]["userRating"]
        } else if expected_pointer.contains("state/properties/kind") {
            &mut schema["properties"]["state"]["properties"]["kind"]
        } else if expected_pointer.contains("priority") {
            &mut schema["properties"]["priority"]
        } else if expected_pointer.contains("planning/properties/date") {
            &mut schema["properties"]["planning"]["properties"]["date"]
        } else {
            &mut schema
        };
        target[keyword] = value;
        registration.schema_json = serde_json::to_string(&schema).unwrap();
        let failure =
            validate_canonical(&registration, &valid_task_props(), &valid_doc()).unwrap_err();
        assert_eq!(
            failure.code,
            CanonicalValidationCode::InvariantViolation,
            "{keyword}"
        );
        assert_eq!(failure.pointer, expected_pointer, "{keyword}");
    }
}

#[test]
fn rich_text_uses_contract_for_nodes_marks_and_attributes() {
    let base = json!({"description":null,"kind":"note","voice":null});
    let cases = [
        (json!({"type":"doc","extra":true}), "/extra", "nodeShape"),
        (
            json!(
                {"type":"doc",
                "content":[{"type":"paragraph",
                "marks":[{"type":"bold",
                "extra":true}]}]}),
            "/content/0/marks/0/extra",
            "markShape",
        ),
        (
            json!({"type":"doc","content":[{"type":"heading","attrs":{"unknown":1}}]}),
            "/content/0/attrs/unknown",
            "attributes",
        ),
        (
            json!(
                {"type":"doc",
                "content":[{"type":"paragraph",
                "marks":[{"type":"link",
                "attrs":{}}]}]}),
            "/content/0/marks/0/attrs/href",
            "required",
        ),
        (
            json!(
                {"type":"doc",
                "content":[{"type":"paragraph",
                "marks":[{"type":"link",
                "attrs":{"href":null}}]}]}),
            "/content/0/marks/0/attrs/href",
            "type",
        ),
    ];
    for (doc, pointer, keyword) in cases {
        let failure = error("core.note", base.clone(), doc);
        assert_eq!(failure.code, CanonicalValidationCode::InvalidField);
        assert_eq!(failure.pointer, pointer);
        assert_eq!(failure.keyword.as_deref(), Some(keyword));
    }
}

#[test]
fn validates_frozen_task_props_and_open_extensions() {
    assert!(validate_canonical(
        &registration("core.task"),
        &valid_task_props(),
        &valid_doc()
    )
    .is_ok());
    let mut props = valid_task_props();
    props["unexpected"] = json!(true);
    let failure = error("core.task", props, valid_doc());
    assert_eq!(failure.code, CanonicalValidationCode::InvalidField);
    assert_eq!(failure.pointer, "/unexpected");
}

#[test]
fn reports_required_type_enum_and_rfc6901_pointers() {
    let mut props = valid_task_props();
    props.as_object_mut().unwrap().remove("priority");
    assert_eq!(error("core.task", props, valid_doc()).pointer, "/priority");
    let mut props = valid_task_props();
    props["priority"] = json!(4);
    assert_eq!(error("core.task", props, valid_doc()).pointer, "/priority");
    let mut props = valid_task_props();
    props["state"]["kind"] = json!("unknown");
    assert_eq!(
        error("core.task", props, valid_doc()).pointer,
        "/state/kind"
    );
    let mut props = valid_task_props();
    props["extensions"] = json!({"a/b": {"~key": false}});
    assert!(validate_canonical(&registration("core.task"), &props, &valid_doc()).is_ok());
}
