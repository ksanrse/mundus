//! The management operation table: the wire allowlist, the per-operation
//! parameter matrix, and the target-side execution bridge type.
//!
//! The allowlist is checked on the origin (fail fast before a frame is sent)
//! and on the target (the authoritative execution gate). The parameter
//! matrix is validated in the same two places, so a misspelled or smuggled
//! field is refused with `bad_request` instead of being silently ignored.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::Value;

use super::*;

/// The management operation allowlist — the wire operation ids every peer
/// running this build accepts. The negotiated capability stays `mgmt_v1`;
/// peers built before this table answer `unknown_operation` for the new ids,
/// which the origin maps to a stable error code.
pub(crate) const MGMT_OPERATIONS: &[&str] = &[
    "status",
    "sync.start",
    "sync.stop",
    "sync.pause",
    "sync.resume",
    "sync.policy.get",
    "sync.policy.set",
    "sync.peers",
    "sync.pair.decline",
    "devices.disable",
    "diag.summary",
    "diag.storage",
    "diag.conflicts",
    "connectors.run",
];

/// Test-only fault injection: accepted only under `MUNDUS_MGMT_TEST_OPS=1`,
/// never answered — the origin's deadline produces the `timeout` error.
pub(crate) const MGMT_HOLD_OPERATION: &str = "mgmt_hold";

/// Target-side execution bridge. The service layer wires this onto every
/// `SyncSession` it starts so an admitted management request can run the
/// wrapped kernel handler for the operation; the session itself stays
/// transport- and service-agnostic. The callback receives the wire operation
/// id and its (already validated) parameters and resolves to the handler's
/// result value, which the target passes through as the response payload.
pub(crate) type MgmtExecutorCallback = Arc<
    dyn Fn(String, MgmtParamsWire) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>
        + Send
        + Sync,
>;

fn mgmt_test_ops_enabled() -> bool {
    std::env::var("MUNDUS_MGMT_TEST_OPS").ok().as_deref() == Some("1")
}

/// The allowlist check shared by the origin (fail fast before sending) and
/// the target (the authoritative execution gate).
pub(crate) fn mgmt_operation_allowed(operation: &str) -> bool {
    MGMT_OPERATIONS.contains(&operation)
        || (mgmt_test_ops_enabled() && operation == MGMT_HOLD_OPERATION)
}

/// The parameter fields one operation accepts. Anything else is refused with
/// `bad_request` — a field an operation does not document must not look like
/// "no value".
fn accepted_params(operation: &str) -> &'static [&'static str] {
    match operation {
        "sync.policy.set" => &["policy"],
        "sync.pair.decline" | "devices.disable" => &["device_id"],
        "diag.summary" => &["bindings", "range_start", "range_end"],
        "diag.conflicts" => &["object_id", "unit"],
        "connectors.run" => &["connector_id", "connector_version", "input"],
        _ => &[],
    }
}

/// The parameter fields one operation requires. Missing fields are refused
/// with `bad_request` on both sides before any handler runs.
fn required_params(operation: &str) -> &'static [&'static str] {
    match operation {
        "sync.policy.set" => &["policy"],
        "sync.pair.decline" | "devices.disable" => &["device_id"],
        "diag.conflicts" => &["object_id"],
        "connectors.run" => &["connector_id", "connector_version"],
        _ => &[],
    }
}

/// Validate one operation's parameters against the matrix above. Shared by
/// the origin (fail fast before sending) and the target (authoritative gate).
pub(crate) fn validate_mgmt_params(operation: &str, params: &MgmtParamsWire) -> Result<(), String> {
    let present: &[(&str, bool)] = &[
        ("peer_device_id", params.peer_device_id.is_some()),
        ("device_id", params.device_id.is_some()),
        ("policy", params.policy.is_some()),
        ("bindings", params.bindings.is_some()),
        ("range_start", params.range_start.is_some()),
        ("range_end", params.range_end.is_some()),
        ("object_id", params.object_id.is_some()),
        ("unit", params.unit.is_some()),
        ("connector_id", params.connector_id.is_some()),
        ("connector_version", params.connector_version.is_some()),
        ("input", params.input.is_some()),
    ];
    for (field, is_present) in present {
        if *is_present && !accepted_params(operation).contains(field) {
            return Err(format!(
                "operation '{operation}' does not accept parameter '{field}'"
            ));
        }
    }
    for field in required_params(operation) {
        let missing = present
            .iter()
            .any(|(candidate, is_present)| candidate == field && !is_present);
        if missing {
            return Err(format!(
                "operation '{operation}' requires parameter '{field}'"
            ));
        }
    }
    // Device-id parameters must parse as registry device ids so a malformed
    // id fails as `bad_request` instead of surfacing as a handler failure.
    if let Some(device_id) = params.device_id.as_deref() {
        if accepted_params(operation).contains(&"device_id") {
            ::domain::device_registry::DeviceId::parse(device_id)
                .map_err(|error| format!("invalid device_id: {error}"))?;
        }
    }
    // The connector id is joined onto the target's local install dir, so it
    // must be a single safe path component — the same rule the connector
    // manifest enforces on its own `id` field.
    if let Some(connector_id) = params.connector_id.as_deref() {
        if accepted_params(operation).contains(&"connector_id") && !valid_connector_id(connector_id)
        {
            return Err(format!("invalid connector_id: {connector_id:?}"));
        }
    }
    if let Some(connector_version) = params.connector_version.as_deref() {
        if accepted_params(operation).contains(&"connector_version")
            && (connector_version.is_empty() || connector_version.len() > 64)
        {
            return Err("invalid connector_version: empty or over 64 characters".to_string());
        }
    }
    // The optional run input is data relayed verbatim to the entry's main —
    // shape and the 1 MiB text limit are enforced here on both sides of the
    // channel (origin fail fast, target authoritative) so an oversized or
    // malformed payload never reaches the host runtime.
    if let Some(input) = params.input.as_ref() {
        if accepted_params(operation).contains(&"input") {
            ::domain::sync_contracts::wire::validate_connector_run_input(input)?;
        }
    }
    Ok(())
}

/// The connector id rule shared with the manifest validation: non-empty
/// lowercase `[a-z0-9._-]`, a single path component (`.`/`..` excluded —
/// the id is joined onto the target's install dir).
fn valid_connector_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}
