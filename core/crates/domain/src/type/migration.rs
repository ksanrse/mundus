//! Rewrite objects onto the live version of their `core.*` type.
//!
//! Mundus keeps exactly one live version per builtin type. Stored objects and
//! objects arriving over sync may still carry an older version or the older
//! prop shape, so one function — [`migrate`] — brings them forward. It is
//! idempotent: a second call on a migrated object reports no change.
//!
//! Version jumps are author-declared: the author of a new type version lists
//! the previous versions it supersedes in the definition file's `migratesFrom`
//! array ([`canonical_version_transitions`]), and this module applies exactly
//! those transitions — undeclared versions are left untouched rather than
//! guessed. Prop-shape rewrites (`reshape_props`) keep working from the shape
//! itself, so a payload that already carries the live version but the old prop
//! shape is still rewritten.
//!
//! `core.note` and `core.person` lose the `extensions` bag (their 0.2.0 schemas
//! forbid it) and `core.task` only changes its version: links keep pointing at
//! the same objects, and relation targets are derived from the target's own
//! `type_id`.

use crate::types::{MundusCoreObject, MundusCoreObjectWrite};
use serde_json::{Map, Value};

/// Version and props of an object payload after migration.
pub struct MigratedPayload {
    pub type_version: String,
    pub props_json: Value,
}

/// Current version and rewritten props for one payload, or `None` when the
/// payload is already current: its version is neither the live version nor a
/// previous version the type author declared a transition from, and its prop
/// shape needs no rewrite.
pub fn migrate_payload(
    type_id: &str,
    type_version: &str,
    props_json: &Value,
) -> Result<Option<MigratedPayload>, String> {
    let Some(live_version) = crate::r#type::definitions::current_canonical_version(type_id)? else {
        // Unknown types are left exactly as they are.
        return Ok(None);
    };
    let declared = declared_transition(type_id, type_version, &live_version)?;
    let mut props = props_json
        .as_object()
        .cloned()
        .ok_or_else(|| format!("'{type_id}' props must be a JSON object"))?;
    let reshaped = reshape_props(type_id, &mut props);
    if !declared && !reshaped {
        return Ok(None);
    }
    Ok(Some(MigratedPayload {
        type_version: live_version,
        props_json: Value::Object(props),
    }))
}

/// Whether `from_version` has an author-declared transition onto `live_version`.
fn declared_transition(
    type_id: &str,
    from_version: &str,
    live_version: &str,
) -> Result<bool, String> {
    Ok(crate::r#type::definitions::canonical_version_transitions()?
        .iter()
        .any(|transition| {
            transition.type_id == type_id
                && transition.from_version == from_version
                && transition.to_version == live_version
        }))
}

/// Whether a stored payload version may still be read: the live version, or a
/// previous version whose transition onto it the type author declared. Live
/// writes stay strict ([`crate::r#type::definitions::is_supported_core_task_version`]);
/// this gate is for reading history written by older engines.
pub fn is_readable_stored_version(type_id: &str, version: &str) -> bool {
    let Ok(Some(live_version)) = crate::r#type::definitions::current_canonical_version(type_id)
    else {
        return false;
    };
    if version == live_version {
        return true;
    }
    declared_transition(type_id, version, &live_version).unwrap_or(false)
}

/// Rewrite a stored or freshly decoded object in place. Returns whether
/// anything changed, so a caller can skip a row that is already current.
pub fn migrate(object: &mut MundusCoreObject) -> Result<bool, String> {
    let Some(payload) = migrate_payload(&object.type_id, &object.type_version, &object.props_json)?
    else {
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
    let version = object.type_version.as_deref().unwrap_or_default();
    let Some(payload) = migrate_payload(&object.type_id, version, &object.props_json)? else {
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
#[path = "migration/tests.rs"]
mod tests;
