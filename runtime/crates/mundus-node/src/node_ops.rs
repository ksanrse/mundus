//! The remote node-management loopback routes (mgmt-ops contract v2): one
//! POST route per operation under `/v1/node`, each relaying to the kernel's
//! generic `sync.node.op` operation `{node, op, params}` — the same relay
//! path `/v1/node/status` uses, extended from the status-only slice to the
//! five management families.
//!
//! Route→wire-op mapping (the Manager's fixed contract, PR #370):
//! - POST `/v1/node/sync/start`      → `sync.start`      (ack `{"accepted":true}`)
//! - POST `/v1/node/sync/stop`       → `sync.stop`       (ack `{"accepted":true}`)
//! - POST `/v1/node/sync/pause`      → `sync.pause`      (data plane pauses, the
//!   iroh session and this management channel stay alive)
//! - POST `/v1/node/sync/resume`     → `sync.resume`     (data plane restarts)
//! - POST `/v1/node/policy/get`      → `sync.policy.get`
//! - POST `/v1/node/policy/set`      → `sync.policy.set`  (body carries `policy`)
//! - POST `/v1/node/peers`           → `sync.peers`
//! - POST `/v1/node/revoke`          → `sync.pair.decline` (body carries `device_id`)
//! - POST `/v1/node/devices/disable` → `devices.disable`   (body carries `device_id`)
//! - POST `/v1/node/diag/summary`    → `diag.summary`
//!   (optional `bindings`/`range_start`/`range_end`)
//! - POST `/v1/node/diag/storage`    → `diag.storage`
//! - POST `/v1/node/diag/conflicts`  → `diag.conflicts`  (requires `object_id`, optional `unit`)
//! - POST `/v1/node/connectors/run`  → `connectors.run`  (requires `id`+`version` —
//!   accepted as `id`/`version` or `connector_id`/`connector_version`; optional
//!   data `input {fileName, text}` relayed verbatim to the target entry's
//!   `main(input)`; run-by-id-and-version of a package ALREADY INSTALLED on
//!   the target — no code bytes or paths cross P2P)
//! - POST `/v1/node/connectors/import/begin`  → `connectors.import.begin`
//!   (requires `id`+`version`+`fileName`+`totalBytes`; answers
//!   `{importId, windowBytes}`)
//! - POST `/v1/node/connectors/import/chunk`  → `connectors.import.chunk`
//!   (requires `importId`+`seq`+`text`; one window per request, idempotent
//!   per seq; answers `{ack, receivedBytes}`)
//! - POST `/v1/node/connectors/import/finish` → `connectors.import.finish`
//!   (requires `importId`; answers the entry's own result)
//! - POST `/v1/node/connectors/import/cancel` → `connectors.import.cancel`
//!   (requires `importId`; answers `{cancelled: true}`)
//! - POST `/v1/node/connectors/import/status` → `connectors.import.status`
//!   (requires `importId`; answers `{state, receivedBytes, nextSeq}`)
//!
//! Every body carries `"node"` (the target device id) plus the operation's
//! own fields. The body is a closed contract: unknown top-level fields are
//! refused with 400, and the known parameter fields are passed through
//! verbatim into the kernel's closed `MgmtParamsWire` bag — the kernel's
//! per-operation parameter matrix, enforced on both origin and target, is
//! the authoritative gate, so a field an operation does not accept (the
//! reserved `peer_device_id` included) comes back `bad_request` instead of
//! looking like "no value".
//!
//! Success answers unwraps the kernel envelope's `payload` — the operation's
//! own result value (e.g. `{"accepted":true}` for the lifecycle acks, the
//! peer list, the policy profile, the diagnostics composites) — which is the
//! shape the Manager's node client reads. Failures map the stable error code
//! through the same `mgmt_http_status` mapping `/v1/node/status` uses, so the
//! CLI turns remote refusals into exit code 4.

use hyper::StatusCode;
use serde_json::{json, Map, Value};

use crate::control::ControlState;
use crate::routes::{call, internal, mgmt_http_status, string_field, RouteError};

/// One remote management operation and the loopback route that relays it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeOp {
    SyncStart,
    SyncStop,
    SyncPause,
    SyncResume,
    PolicyGet,
    PolicySet,
    Peers,
    Revoke,
    DeviceDisable,
    DiagSummary,
    DiagStorage,
    DiagConflicts,
    ConnectorsRun,
    ImportBegin,
    ImportChunk,
    ImportFinish,
    ImportCancel,
    ImportStatus,
}

/// The loopback paths, one per operation. The wire op each relays to lives in
/// [`NodeOp::wire_op`].
pub(crate) const ROUTES: &[(&str, NodeOp)] = &[
    ("/v1/node/sync/start", NodeOp::SyncStart),
    ("/v1/node/sync/stop", NodeOp::SyncStop),
    ("/v1/node/sync/pause", NodeOp::SyncPause),
    ("/v1/node/sync/resume", NodeOp::SyncResume),
    ("/v1/node/policy/get", NodeOp::PolicyGet),
    ("/v1/node/policy/set", NodeOp::PolicySet),
    ("/v1/node/peers", NodeOp::Peers),
    ("/v1/node/revoke", NodeOp::Revoke),
    ("/v1/node/devices/disable", NodeOp::DeviceDisable),
    ("/v1/node/diag/summary", NodeOp::DiagSummary),
    ("/v1/node/diag/storage", NodeOp::DiagStorage),
    ("/v1/node/diag/conflicts", NodeOp::DiagConflicts),
    ("/v1/node/connectors/run", NodeOp::ConnectorsRun),
    ("/v1/node/connectors/import/begin", NodeOp::ImportBegin),
    ("/v1/node/connectors/import/chunk", NodeOp::ImportChunk),
    ("/v1/node/connectors/import/finish", NodeOp::ImportFinish),
    ("/v1/node/connectors/import/cancel", NodeOp::ImportCancel),
    ("/v1/node/connectors/import/status", NodeOp::ImportStatus),
];

/// The parameter bag fields the kernel's closed `MgmtParamsWire` accepts.
/// Anything else at the top of a body is refused; these are passed through
/// verbatim and the kernel's per-operation matrix decides which ones the
/// addressed operation accepts.
const PARAM_FIELDS: &[&str] = &[
    "peer_device_id",
    "device_id",
    "policy",
    "bindings",
    "range_start",
    "range_end",
    "object_id",
    "unit",
    "connector_id",
    "connector_version",
    "input",
    "import_id",
    "seq",
    "text",
    "file_name",
    "total_bytes",
];

/// The route a path addresses, for the control plane's path dispatch.
pub(crate) fn route_for_path(path: &str) -> Option<NodeOp> {
    ROUTES
        .iter()
        .find(|(candidate, _)| *candidate == path)
        .map(|(_, op)| *op)
}

impl NodeOp {
    /// The wire operation id this route relays to — the single source of the
    /// route→op mapping (the two renamed routes of the contract included:
    /// `revoke` relays `sync.pair.decline`, `devices/disable` relays
    /// `devices.disable`).
    fn wire_op(self) -> &'static str {
        match self {
            NodeOp::SyncStart => "sync.start",
            NodeOp::SyncStop => "sync.stop",
            NodeOp::SyncPause => "sync.pause",
            NodeOp::SyncResume => "sync.resume",
            NodeOp::PolicyGet => "sync.policy.get",
            NodeOp::PolicySet => "sync.policy.set",
            NodeOp::Peers => "sync.peers",
            NodeOp::Revoke => "sync.pair.decline",
            NodeOp::DeviceDisable => "devices.disable",
            NodeOp::DiagSummary => "diag.summary",
            NodeOp::DiagStorage => "diag.storage",
            NodeOp::DiagConflicts => "diag.conflicts",
            NodeOp::ConnectorsRun => "connectors.run",
            NodeOp::ImportBegin => "connectors.import.begin",
            NodeOp::ImportChunk => "connectors.import.chunk",
            NodeOp::ImportFinish => "connectors.import.finish",
            NodeOp::ImportCancel => "connectors.import.cancel",
            NodeOp::ImportStatus => "connectors.import.status",
        }
    }

    /// The parameter fields this operation cannot run without. The kernel
    /// enforces the same matrix authoritatively; the route answers the
    /// missing field with a clear 400 before any relay happens.
    fn required_params(self) -> &'static [&'static str] {
        match self {
            NodeOp::Revoke | NodeOp::DeviceDisable => &["device_id"],
            NodeOp::PolicySet => &["policy"],
            NodeOp::DiagConflicts => &["object_id"],
            NodeOp::ConnectorsRun => &["connector_id", "connector_version"],
            NodeOp::ImportBegin => &[
                "connector_id",
                "connector_version",
                "file_name",
                "total_bytes",
            ],
            NodeOp::ImportChunk => &["import_id", "seq", "text"],
            NodeOp::ImportFinish | NodeOp::ImportCancel | NodeOp::ImportStatus => &["import_id"],
            _ => &[],
        }
    }

    /// Body-field aliases this operation accepts on top of the wire names,
    /// normalized into the parameter bag before the relay. `connectors.run`
    /// takes the short `id`/`version` pair the local run route uses; the
    /// import ops take the manager's camelCase names (`importId`,
    /// `fileName`, `totalBytes`).
    fn body_aliases(self) -> &'static [(&'static str, &'static str)] {
        match self {
            NodeOp::ConnectorsRun => &[("id", "connector_id"), ("version", "connector_version")],
            NodeOp::ImportBegin => &[
                ("id", "connector_id"),
                ("version", "connector_version"),
                ("fileName", "file_name"),
                ("totalBytes", "total_bytes"),
            ],
            NodeOp::ImportChunk
            | NodeOp::ImportFinish
            | NodeOp::ImportCancel
            | NodeOp::ImportStatus => &[("importId", "import_id")],
            _ => &[],
        }
    }
}

/// Relay one management operation to the addressed peer through the kernel's
/// `sync.node.op`. The kernel always answers with a value envelope; the error
/// code inside maps to the HTTP status here so the CLI can turn remote
/// failures into exit code 4.
pub(crate) async fn execute(
    op: NodeOp,
    state: &ControlState,
    body: &Value,
) -> Result<Value, RouteError> {
    let params = build_params(op, body)?;
    let node = string_field(body, &["node"]).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "node device id is required".to_string(),
        )
    })?;
    let result = call(
        &state.mundus_core,
        "sync.node.op",
        json!({ "node": node, "op": op.wire_op(), "params": params }),
    )
    .await
    .map_err(internal)?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        // The operation's own result value, unwrapped from the envelope —
        // the shape the Manager's node client and the CLI print.
        return Ok(result.get("payload").cloned().unwrap_or(result));
    }
    let code = result
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("target_error");
    let message = result
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or(code);
    Err((mgmt_http_status(code), format!("{code}: {message}")))
}

/// Validate the body against the closed loopback contract and project it onto
/// the kernel's parameter bag. Pure, so the contract is unit-tested without a
/// running node.
fn build_params(op: NodeOp, body: &Value) -> Result<Value, RouteError> {
    let object = body.as_object().ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "request body must be a JSON object".to_string(),
        )
    })?;
    let aliases: Vec<&str> = op.body_aliases().iter().map(|(alias, _)| *alias).collect();
    for key in object.keys() {
        if key != "node"
            && !PARAM_FIELDS.contains(&key.as_str())
            && !aliases.contains(&key.as_str())
        {
            return Err((
                StatusCode::BAD_REQUEST,
                format!(
                    "unknown field '{key}'; accepted fields: node, {}",
                    PARAM_FIELDS.join(", ")
                ),
            ));
        }
    }
    let mut params = Map::new();
    for field in PARAM_FIELDS {
        let Some(value) = object.get(*field) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        if !field_type_ok(field, value) {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("field '{field}' has the wrong type"),
            ));
        }
        params.insert((*field).to_string(), value.clone());
    }
    // Normalize the operation's body-field aliases into the wire names (the
    // wire name wins when both are present). The alias value is validated
    // against the WIRE field's type, so a numeric alias like `totalBytes`
    // passes while `id`/`version` still require strings.
    for (alias, wire) in op.body_aliases() {
        if params.contains_key(*wire) {
            continue;
        }
        let Some(value) = object.get(*alias) else {
            continue;
        };
        if value.is_null() {
            continue;
        }
        if !field_type_ok(wire, value) {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("field '{alias}' has the wrong type"),
            ));
        }
        params.insert((*wire).to_string(), value.clone());
    }
    for required in op.required_params() {
        let present = params
            .get(*required)
            .map(|value| !value.is_null())
            .unwrap_or(false);
        if !present {
            return Err((StatusCode::BAD_REQUEST, format!("{required} is required")));
        }
    }
    if op == NodeOp::PolicySet {
        validate_policy(params.get("policy"))?;
    }
    if op == NodeOp::ConnectorsRun {
        // Fail fast on the origin: a malformed or over-limit data input is a
        // client 400 here, before any frame is sent. The kernel's parameter
        // matrix enforces the same rules authoritatively on the target.
        if let Some(input) = params.get("input") {
            domain::sync_contracts::wire::validate_connector_run_input(input)
                .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
        }
    }
    // Streaming import (contract v3): the same fail-fast gate for the
    // data-only import fields — the kernel matrix re-checks authoritatively
    // on the target and the host seam re-checks as defense in depth.
    let bad_request = |message: String| (StatusCode::BAD_REQUEST, message);
    match op {
        NodeOp::ImportBegin => {
            if let Some(name) = params.get("file_name").and_then(Value::as_str) {
                domain::sync_contracts::wire::validate_import_file_name(name)
                    .map_err(bad_request)?;
            }
            if let Some(total) = params.get("total_bytes").and_then(Value::as_u64) {
                domain::sync_contracts::wire::validate_import_total_bytes(total)
                    .map_err(bad_request)?;
            }
        }
        NodeOp::ImportChunk => {
            if let Some(import_id) = params.get("import_id").and_then(Value::as_str) {
                domain::sync_contracts::wire::validate_import_id(import_id).map_err(bad_request)?;
            }
            if let Some(text) = params.get("text").and_then(Value::as_str) {
                domain::sync_contracts::wire::validate_import_chunk_text(text)
                    .map_err(bad_request)?;
            }
        }
        NodeOp::ImportFinish | NodeOp::ImportCancel | NodeOp::ImportStatus => {
            if let Some(import_id) = params.get("import_id").and_then(Value::as_str) {
                domain::sync_contracts::wire::validate_import_id(import_id).map_err(bad_request)?;
            }
        }
        _ => {}
    }
    Ok(Value::Object(params))
}

/// The JSON type each bag field must carry, so a malformed value fails as a
/// client 400 here instead of a kernel request-parse 500.
fn field_type_ok(field: &str, value: &Value) -> bool {
    match field {
        "bindings" => value.is_array(),
        "policy" => value.is_object(),
        "input" => value.is_object(),
        "seq" | "total_bytes" => value.is_u64(),
        _ => value.is_string(),
    }
}

/// Light shape check of the `sync.policy.set` policy document: the kernel's
/// wire struct validates it authoritatively (rule count bound, filter
/// parsing, expected revision); the route only catches the obviously
/// malformed document so the caller gets a 400, not a 500.
fn validate_policy(policy: Option<&Value>) -> Result<(), RouteError> {
    let bad = || {
        (
            StatusCode::BAD_REQUEST,
            "policy must be an object with string profile_id, string name, \
             boolean active and an optional rules array"
                .to_string(),
        )
    };
    let Some(object) = policy.and_then(Value::as_object) else {
        return Err(bad());
    };
    let string_field_ok = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    };
    if !string_field_ok("profile_id") || !string_field_ok("name") {
        return Err(bad());
    }
    if !object.get("active").is_some_and(Value::is_boolean) {
        return Err(bad());
    }
    if let Some(rules) = object.get("rules") {
        if !rules.is_array() {
            return Err(bad());
        }
    }
    if let Some(revision) = object.get("expected_revision") {
        if !revision.is_i64() && !revision.is_u64() {
            return Err(bad());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
