//! Explicitly reviewed ingress defaults for canonical object props.
//!
//! JSON Schema treats `default` as an annotation, and Mundus does not honor
//! schema defaults blanket-wide: every allowed case is listed here and was
//! reviewed per type and field (see the PR that added the entry). The list is
//! applied at ingress, in memory, before validation, and only for fields the
//! payload never carried — a present value, including an explicit null, is
//! never overwritten, and a required field without an entry here keeps failing
//! validation, so the checks are not weakened. Existing stored rows are never
//! rewritten; the default materializes only on the object being ingressed.

use serde_json::{json, Value};

/// Reviewed defaults per canonical type: prop name and the value injected
/// when the inbound payload leaves the prop absent.
///
/// - `core.time-entry` `extensions`: the 0.1.0 schema declares the bag in
///   `required` next to `additionalProperties: false`, but writers on the
///   older contract never sent it, so every legacy time-entry failed ingress
///   with `canonical_field:/extensions` on each sync cycle. The schema
///   annotation for the field is `default: {}`.
fn allowed_defaults(type_id: &str) -> Vec<(&'static str, Value)> {
    match type_id {
        "core.time-entry" => vec![("extensions", json!({}))],
        _ => Vec::new(),
    }
}

/// Inject the reviewed defaults for `type_id` into props the payload left
/// absent. Returns whether anything was injected.
pub fn apply_allowed_defaults(type_id: &str, props: &mut Value) -> bool {
    let Some(map) = props.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    for (field, default) in allowed_defaults(type_id) {
        if map.contains_key(field) {
            continue;
        }
        map.insert(field.to_owned(), default);
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::apply_allowed_defaults;
    use serde_json::json;

    #[test]
    fn injects_the_reviewed_default_only_when_the_field_is_absent() {
        let mut props = json!({"startedAt": "2026-01-01T00:00:00Z"});
        assert!(apply_allowed_defaults("core.time-entry", &mut props));
        assert_eq!(
            props,
            json!({"startedAt": "2026-01-01T00:00:00Z", "extensions": {}})
        );
    }

    #[test]
    fn never_overwrites_a_present_value_not_even_null() {
        let mut present = json!({"extensions": {"kept": true}});
        assert!(!apply_allowed_defaults("core.time-entry", &mut present));
        assert_eq!(present, json!({"extensions": {"kept": true}}));

        let mut null = json!({"extensions": null});
        assert!(!apply_allowed_defaults("core.time-entry", &mut null));
        assert_eq!(null, json!({"extensions": null}));
    }

    #[test]
    fn leaves_other_types_and_non_object_props_untouched() {
        let mut task = json!({});
        assert!(!apply_allowed_defaults("core.task", &mut task));
        assert_eq!(task, json!({}));

        let mut scalar = json!(null);
        assert!(!apply_allowed_defaults("core.time-entry", &mut scalar));
        assert_eq!(scalar, json!(null));
    }
}
