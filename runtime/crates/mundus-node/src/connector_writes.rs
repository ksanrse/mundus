//! The validating write path for connector SDK write operations.
//!
//! Connectors never reach the kernel's raw `objects.upsert`: the host
//! validates the connector-facing write against the domain type schema and
//! owns the write envelope (type version, timestamps) before dispatch — a
//! validating host with limited rights, not a raw passthrough. The kernel's
//! generic object upsert does not schema-validate props, so this host-side
//! gate is the enforcement point.

use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::host::MundusCoreHost;

/// Object types connectors may write. Widening the allowlist is a deliberate
/// host policy change, never a connector request.
pub(crate) const WRITABLE_TYPE_IDS: &[&str] = &[
    "core.workout",
    "core.sleep",
    "core.body-measurement",
    "core.blood-pressure",
];

/// Validate and dispatch one SDK write operation.
pub(crate) fn dispatch_write(
    mundus_core: &Arc<MundusCoreHost>,
    handle: &tokio::runtime::Handle,
    operation: &str,
    params: Value,
) -> Result<Value, String> {
    match operation {
        "objects.upsert" => {
            let object = validated_object_write(&params)?;
            handle.block_on(mundus_core.call("objects.upsert", json!({ "object": object })))
        }
        "metrics.append" => {
            if !params.get("samples").is_some_and(Value::is_array) {
                return Err("metrics.append requires a samples JSON array".into());
            }
            handle.block_on(mundus_core.call("metrics.append", params))
        }
        "metrics.devices.upsert" => {
            let mut input: domain::metrics::SourceDeviceUpsert = serde_json::from_value(params)
                .map_err(|e| format!("invalid metrics.devices.upsert payload: {e}"))?;
            // Connectors can populate blank metadata only; user labels and priorities stay intact.
            input.preserve_user_fields = true;
            domain::metrics::validate_source_device_upsert(&input)?;
            let payload = serde_json::to_value(input).map_err(|e| e.to_string())?;
            handle.block_on(mundus_core.call("metrics.devices.upsert", payload))
        }
        "kv.set" => {
            let key = params
                .get("key")
                .and_then(Value::as_str)
                .filter(|k| k.starts_with("mundus.connector.") && k.len() <= 256)
                .ok_or("kv.set key must start with 'mundus.connector.'")?;
            let value = params
                .get("value")
                .and_then(Value::as_str)
                .filter(|v| v.len() <= 65_536)
                .ok_or("kv.set value must be a string <= 64 KiB")?;
            handle.block_on(mundus_core.call("kv.set", json!({ "key": key, "value": value })))
        }
        _ => Err(format!("write operation {operation:?} is not allowlisted")),
    }
}

/// Validate the connector-facing write and build the kernel write envelope.
pub(crate) fn validated_object_write(params: &Value) -> Result<Value, String> {
    validated_object_write_with_created_at(params, None)
}

/// Same as [`validated_object_write`], preserving an explicit RFC3339 `createdAt`.
pub(crate) fn validated_object_write_with_created_at(
    params: &Value,
    created_at_override: Option<&str>,
) -> Result<Value, String> {
    let object = params
        .as_object()
        .ok_or_else(|| "write params must be a JSON object".to_string())?;
    let type_id = required_str(object, "typeId")?;
    if !WRITABLE_TYPE_IDS.contains(&type_id) {
        return Err(format!(
            "connector writes are limited to {WRITABLE_TYPE_IDS:?}, got {type_id:?}"
        ));
    }
    let id = required_str(object, "id")?;
    let props = object.get("props").cloned().unwrap_or(Value::Null);
    let content = object.get("content").cloned().unwrap_or_else(|| json!({}));
    validate_object_props(type_id, &props, &content)?;
    if type_id == "core.workout" {
        if let Some(activity) = props.get("activity").and_then(Value::as_str) {
            if !domain::health::is_canonical_workout_activity(activity) {
                return Err(format!(
                    "core.workout activity {activity:?} is not in CANONICAL_WORKOUT_ACTIVITIES"
                ));
            }
        }
    }
    let title = match object.get("title").and_then(Value::as_str) {
        Some(title) if !title.trim().is_empty() => title.to_string(),
        _ => props
            .get("activity")
            .and_then(Value::as_str)
            .unwrap_or(type_id)
            .to_string(),
    };
    let type_version = domain::r#type::definitions::current_canonical_version(type_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{type_id} has no canonical registration"))?;
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let created_at = created_at_override
        .filter(|s| !s.trim().is_empty() && chrono::DateTime::parse_from_rfc3339(s).is_ok())
        .unwrap_or(&now);
    Ok(json!({
        "id": id,
        "typeId": type_id,
        "typeVersion": type_version,
        "title": title,
        "contentJson": content,
        "propsJson": props,
        "createdAt": created_at,
        "updatedAt": now,
        "deletedAt": null,
    }))
}

/// Validate `props` (and `content`) against the canonical domain
/// registration for `type_id`.
fn validate_object_props(type_id: &str, props: &Value, content: &Value) -> Result<(), String> {
    let registrations = domain::r#type::definitions::canonical_type_registrations()
        .map_err(|error| error.to_string())?;
    let registration = registrations
        .iter()
        .find(|registration| registration.type_id == type_id)
        .ok_or_else(|| format!("{type_id} registration is missing"))?;
    domain::r#type::validation::validate_canonical(registration, props, content)
        .map_err(|error| format!("object props do not satisfy the {type_id} schema: {error:?}"))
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
