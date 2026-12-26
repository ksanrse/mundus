//! The validating write path for connector SDK write operations.
//!
//! Connectors never reach the kernel's raw `objects.upsert`: the host
//! validates the connector-facing write against the domain type schema and
//! owns the write envelope (type version, timestamps) before dispatch — a
//! validating host with limited rights, not a raw passthrough. The kernel's
//! generic object upsert does not schema-validate props, so this host-side
//! gate is the enforcement point.
//!
//! Connector-facing write shape (JS, documented for package authors):
//! `mundus.objects.upsert({ id, typeId, title?, props, content? })` where
//! `typeId` must be in the host allowlist ([`WRITABLE_TYPE_ID`] in this
//! slice) and `props` must satisfy that type's domain schema
//! (`core.workout` requires `activity`, `startedAt`, `durationSec`,
//! `source`, `sourceId`).

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::host::MundusCoreHost;

/// The only object type connectors may write in this slice. Widening the
/// allowlist is a deliberate host policy change, never a connector request.
pub(crate) const WRITABLE_TYPE_ID: &str = "core.workout";

/// Validate and dispatch one SDK write operation. `operation` arrives from
/// the SDK allowlist; anything that is not a known write is refused here
/// too (defense in depth behind the allowlist).
pub(crate) fn dispatch_write(
    mundus_core: &Arc<MundusCoreHost>,
    handle: &tokio::runtime::Handle,
    operation: &str,
    params: Value,
) -> Result<Value, String> {
    if operation != "objects.upsert" {
        return Err(format!("write operation {operation:?} is not allowlisted"));
    }
    let object = validated_workout_write(&params)?;
    handle.block_on(mundus_core.call("objects.upsert", json!({ "object": object })))
}

/// Validate the connector-facing write and build the kernel write envelope.
/// The host owns `typeVersion` and the timestamps; the connector supplies
/// only the domain payload. Shared by the single-write dispatch and the
/// streaming-import publish path, which builds every batch envelope exactly
/// this way before the one atomic `objects.upsert.batch` call.
pub(crate) fn validated_workout_write(params: &Value) -> Result<Value, String> {
    let object = params
        .as_object()
        .ok_or_else(|| "write params must be a JSON object".to_string())?;
    let type_id = required_str(object, "typeId")?;
    if type_id != WRITABLE_TYPE_ID {
        return Err(format!(
            "connector writes are limited to {WRITABLE_TYPE_ID:?}, got {type_id:?}"
        ));
    }
    let id = required_str(object, "id")?;
    let props = object.get("props").cloned().unwrap_or(Value::Null);
    let content = object.get("content").cloned().unwrap_or_else(|| json!({}));
    validate_workout_props(&props, &content)?;
    let title = match object.get("title").and_then(Value::as_str) {
        Some(title) if !title.trim().is_empty() => title.to_string(),
        _ => props
            .get("activity")
            .and_then(Value::as_str)
            .unwrap_or(WRITABLE_TYPE_ID)
            .to_string(),
    };
    let type_version = domain::r#type::definitions::current_canonical_version(WRITABLE_TYPE_ID)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{WRITABLE_TYPE_ID} has no canonical registration"))?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    Ok(json!({
        "id": id,
        "typeId": type_id,
        "typeVersion": type_version,
        "title": title,
        "contentJson": content,
        "propsJson": props,
        "createdAt": now,
        "updatedAt": now,
        "deletedAt": null,
    }))
}

/// Validate `props` (and `content`) against the canonical domain
/// registration for [`WRITABLE_TYPE_ID`] — required fields, types and the
/// closed property set all come from the domain schema, not from a copy
/// held here.
fn validate_workout_props(props: &Value, content: &Value) -> Result<(), String> {
    let registrations = domain::r#type::definitions::canonical_type_registrations()
        .map_err(|error| error.to_string())?;
    let registration = registrations
        .iter()
        .find(|registration| registration.type_id == WRITABLE_TYPE_ID)
        .ok_or_else(|| format!("{WRITABLE_TYPE_ID} registration is missing"))?;
    domain::r#type::validation::validate_canonical(registration, props, content).map_err(|error| {
        format!("object props do not satisfy the {WRITABLE_TYPE_ID} schema: {error:?}")
    })
}

fn required_str<'a>(object: &'a Map<String, Value>, field: &str) -> Result<&'a str, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("write field {field:?} must be a non-empty string"))
}

#[cfg(test)]
#[path = "connector_writes_support.rs"]
pub(crate) mod support;

#[cfg(test)]
#[path = "connector_writes_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "connector_writes_vm_tests.rs"]
mod vm_tests;
