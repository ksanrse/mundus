//! The remote management operations (mgmt-ops contract v2) the Manager asks a
//! paired node to run, relayed through the local node's loopback control API
//! exactly like `status` in `node.rs`.
//!
//! DEPENDENCY, documented in the PR: the loopback routes these methods POST
//! to are owned by the Ops-Node worker and are not merged yet. Until they
//! land, every call below answers with the 404 "an older version" message
//! from `interpret` — a clear error, never a panic. The paths and body shapes
//! are the Manager's side of that contract, kept in one const block so
//! reconciling a deviation with the routes worker is a one-line change:
//! - one POST route per operation, hierarchical under `/v1/node`, mirroring
//!   `/v1/node/status`; every body carries `"node"` (the target device id)
//!   plus the operation's own fields;
//! - `sync.policy.set` passes the policy fields through verbatim (the wire
//!   struct is Ops-Core's), requiring only a non-empty `peer_device_id`;
//! - diagnostics are three operations (`diag.summary`, `diag.storage`,
//!   `diag.conflicts`) where the CLI contract names one `diag` command.

use std::sync::{Arc, Mutex};

use manager_nsh::ComponentContext;
use serde_json::{json, Map, Value};

use super::{data_dir, require_node, NodeClient};

// The loopback routes, one per operation (see the module doc).
const SYNC_START: &str = "/v1/node/sync/start";
const SYNC_STOP: &str = "/v1/node/sync/stop";
const SYNC_PAUSE: &str = "/v1/node/sync/pause";
const SYNC_RESUME: &str = "/v1/node/sync/resume";
const POLICY_GET: &str = "/v1/node/policy/get";
const POLICY_SET: &str = "/v1/node/policy/set";
const PEERS: &str = "/v1/node/peers";
const REVOKE: &str = "/v1/node/revoke";
const DEVICE_DISABLE: &str = "/v1/node/devices/disable";
const DIAG_SUMMARY: &str = "/v1/node/diag/summary";
const DIAG_STORAGE: &str = "/v1/node/diag/storage";
const DIAG_CONFLICTS: &str = "/v1/node/diag/conflicts";

/// The bridge commands this module answers, named after the CLI commands of
/// the contract (`sync start/stop/pause/resume`, `policy get`, `peers`,
/// `revoke`, `diag`).
/// Listed here once so the bridge's dispatch and `run`'s mapping below cannot
/// drift apart silently — the wiring test in `op_names.rs` checks both
/// against this list.
pub const COMMANDS: &[&str] = &[
    "node.sync.start",
    "node.sync.stop",
    "node.sync.pause",
    "node.sync.resume",
    "node.policy.get",
    "node.policy.set",
    "node.peers",
    "node.revoke",
    "node.device.disable",
    "node.diag.summary",
    "node.diag.storage",
    "node.diag.conflicts",
];

impl NodeClient {
    /// Family 2, sync control: the target starts its sync runtime.
    pub fn sync_start(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(SYNC_START, json!({ "node": node }))
    }

    /// Family 2, sync control: the target stops its sync runtime.
    pub fn sync_stop(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(SYNC_STOP, json!({ "node": node }))
    }

    /// Family 2, sync control: the target pauses its sync runtime while the
    /// management channel stays up (owner directive, verified pos 220; wire
    /// op `sync.pause` is Ops-Core's, PR #371).
    pub fn sync_pause(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(SYNC_PAUSE, json!({ "node": node }))
    }

    /// Family 2, sync control: the target resumes a paused sync runtime
    /// (wire op `sync.resume`, PR #371).
    pub fn sync_resume(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(SYNC_RESUME, json!({ "node": node }))
    }

    /// Family 3, policies: read the target's sync policy, optionally the one
    /// for a single peer device.
    pub fn policy_get(&self, node: &str, peer_device_id: Option<&str>) -> Result<Value, String> {
        require_node(node)?;
        let mut body = json!({ "node": node });
        if let Some(peer) = peer_device_id {
            if peer.trim().is_empty() {
                return Err("local: a peer device id must not be empty".to_owned());
            }
            body["peer_device_id"] = json!(peer);
        }
        self.call(POLICY_GET, body)
    }

    /// Family 3, policies: write the target's sync policy. `params` carries
    /// `peer_device_id` plus the policy fields, passed through verbatim — the
    /// wire struct is Ops-Core's and the target validates like the local op.
    pub fn policy_set(&self, node: &str, params: Value) -> Result<Value, String> {
        require_node(node)?;
        let Some(fields) = params.as_object() else {
            return Err("local: policy set needs an object of policy fields".to_owned());
        };
        match fields.get("peer_device_id").and_then(Value::as_str) {
            Some(peer) if !peer.trim().is_empty() => {}
            _ => return Err("local: policy set needs a peer_device_id".to_owned()),
        }
        let mut body = Map::new();
        body.insert("node".to_owned(), json!(node));
        for (key, value) in fields {
            body.insert(key.clone(), value.clone());
        }
        self.call(POLICY_SET, Value::Object(body))
    }

    /// Family 4, devices: the target's connected-peer list.
    pub fn peers(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(PEERS, json!({ "node": node }))
    }

    /// Family 4, revocation: the target declines (revokes) a paired peer.
    pub fn revoke(&self, node: &str, device_id: &str) -> Result<Value, String> {
        require_node(node)?;
        require_device(device_id)?;
        self.call(REVOKE, json!({ "node": node, "device_id": device_id }))
    }

    /// Family 4, devices: the target disables a device.
    pub fn device_disable(&self, node: &str, device_id: &str) -> Result<Value, String> {
        require_node(node)?;
        require_device(device_id)?;
        self.call(
            DEVICE_DISABLE,
            json!({ "node": node, "device_id": device_id }),
        )
    }

    /// Family 5, diagnostics: the composite usage and running-time summary.
    pub fn diag_summary(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(DIAG_SUMMARY, json!({ "node": node }))
    }

    /// Family 5, diagnostics: the storage breakdown.
    pub fn diag_storage(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(DIAG_STORAGE, json!({ "node": node }))
    }

    /// Family 5, diagnostics: the object conflicts list.
    pub fn diag_conflicts(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call(DIAG_CONFLICTS, json!({ "node": node }))
    }
}

/// The device a revocation or disable addresses; refused before discovery.
fn require_device(device_id: &str) -> Result<(), String> {
    if device_id.trim().is_empty() {
        return Err("local: a device id is required".to_owned());
    }
    Ok(())
}

/// The bridge's `node.*` management commands: run the addressed operation on
/// a thread of its own — a relay call crosses two machines and must never
/// stall the window — and land the answer in the state as `nodeOp`
/// (`{command, node, ok, data}` or `{command, node, ok: false, error}`).
pub fn ask(context: &ComponentContext, state: &Arc<Mutex<Value>>, command: &str, args: &Value) {
    let context = context.clone();
    let state = Arc::clone(state);
    let command = command.to_owned();
    let args = args.clone();
    std::thread::spawn(move || {
        let node = node_id(&args);
        let value = match run(&command, &args, &NodeClient::new(data_dir())) {
            Ok(data) => json!({ "command": command, "node": node, "ok": true, "data": data }),
            Err(message) => {
                tracing::warn!(%message, %command, "node management request failed");
                json!({ "command": command, "node": node, "ok": false, "error": message })
            }
        };
        let Ok(mut state) = state.lock() else {
            return;
        };
        if let Some(object) = state.as_object_mut() {
            object.insert("nodeOp".to_owned(), value);
        }
        crate::data::mark_read(&mut state, "nodeOp");
        context.emit("state", state.clone());
    });
}

/// One command mapped to its client method. The methods validate, so a broken
/// press fails here before any discovery or network I/O. `pub(super)` so the
/// tests in `tests.rs` drive the mapping without a running node.
pub(super) fn run(command: &str, args: &Value, client: &NodeClient) -> Result<Value, String> {
    let node = node_id(args);
    match command {
        "node.sync.start" => client.sync_start(&node),
        "node.sync.stop" => client.sync_stop(&node),
        "node.sync.pause" => client.sync_pause(&node),
        "node.sync.resume" => client.sync_resume(&node),
        "node.policy.get" => client.policy_get(&node, optional_str(args, "peer_device_id")?),
        "node.policy.set" => client.policy_set(&node, policy_fields(args)),
        "node.peers" => client.peers(&node),
        "node.revoke" => client.revoke(&node, string_arg(args, "device_id")),
        "node.device.disable" => client.device_disable(&node, string_arg(args, "device_id")),
        "node.diag.summary" => client.diag_summary(&node),
        "node.diag.storage" => client.diag_storage(&node),
        "node.diag.conflicts" => client.diag_conflicts(&node),
        other => Err(format!("unknown node management command: {other}")),
    }
}

/// The target node id a page addresses: `id`, `value` or `node`, the keys the
/// bridge's own commands read.
fn node_id(args: &Value) -> String {
    ["id", "value", "node"]
        .into_iter()
        .find_map(|key| args.get(key).and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

/// A string argument, empty when the page did not send it: the client method
/// turns the empty value into a clear error.
fn string_arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// An optional string argument: absent or null is `None`; anything present
/// must be a non-empty string.
fn optional_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value)),
        Some(_) => Err(format!("local: {key} must be a non-empty string")),
    }
}

/// The policy fields a `node.policy.set` press carries, minus the addressing
/// keys; passed through verbatim because the wire struct is Ops-Core's.
fn policy_fields(args: &Value) -> Value {
    let mut fields = Map::new();
    if let Some(object) = args.as_object() {
        for (key, value) in object {
            if !matches!(key.as_str(), "id" | "value" | "node") {
                fields.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(fields)
}
