//! The connector runtime commands (`connectors.list`, `connectors.install`,
//! `connectors.run`) the Manager's pages send, answered through the local
//! node's loopback control API like the node management commands in
//! `node/ops.rs`. Two execution targets, routed on the optional `node`:
//! - LOCAL (no `node`): the PR #385 routes — `GET /v1/connectors`,
//!   `POST /v1/connectors/install {path}`, `POST /v1/connectors/run
//!   {id, input?}` — which answer plain messages;
//! - REMOTE (`node` set): `connectors.run` only, relayed through the local
//!   node's management channel — `POST /v1/node/connectors/run
//!   {node, id, version}` (PR #387, `mundus-node` `node_ops`) — a
//!   run-by-id-and-version of a package ALREADY INSTALLED on the target.
//!   No code bytes, paths or install requests cross P2P, and the relay
//!   route's closed body contract takes no `input`.
//!
//! `version` is REQUIRED for a remote run (the target resolves only an
//! exact installed version) and refused client-side when missing. A remote
//! `connectors.list` is NOT supported — the relay has no list route (gap,
//! routed by the orchestrator) — so a list ask naming a node is refused
//! client-side rather than silently answered with the local list. Remote
//! install is local-only by design and refused the same way.
//!
//! The answer lands in `state.connectorOp` with the envelope
//! `{command, id?, node?, ok, data|error}` that
//! `manager/ui/connectorsAsk.ts` files against: a run answer names its
//! connector id, an install answer the installed id, a list answer none,
//! and any answer to an ask that named a target node carries that node.
//! Errors keep the target's own words: the relay answers `{ok: false,
//! error: "code: message"}` and the message reaches the UI verbatim — a
//! remote run's refusals carry the actionable detail (the version is not
//! installed on the target) next to the stable code.

use std::sync::{Arc, Mutex};

use manager_nsh::ComponentContext;
use serde_json::{json, Map, Value};

use crate::node::{data_dir, NodeClient};

// The loopback routes, one per operation (see the module doc).
const LIST: &str = "/v1/connectors";
const INSTALL: &str = "/v1/connectors/install";
const RUN: &str = "/v1/connectors/run";
/// The management-channel relay route for a remote run (PR #387).
const RELAY_RUN: &str = "/v1/node/connectors/run";

/// The bridge commands this module answers. Listed here once so the bridge's
/// dispatch and `run`'s mapping below cannot drift apart silently — the
/// wiring test in `op_names.rs` checks both against this list.
pub const COMMANDS: &[&str] = &["connectors.list", "connectors.install", "connectors.run"];

impl NodeClient {
    /// `GET /v1/connectors`: the connectors installed on the local node.
    pub fn connectors_list(&self) -> Result<Value, String> {
        let (status, value) = self.exchange(LIST, None)?;
        interpret(status, &value)
    }

    /// `POST /v1/connectors/install` `{path}`: install (or update) the package
    /// from a server-local dist directory.
    pub fn connectors_install(&self, path: &str) -> Result<Value, String> {
        require_field(path, "a connector dist path")?;
        let (status, value) = self.exchange(INSTALL, Some(json!({ "path": path })))?;
        interpret(status, &value)
    }

    /// `POST /v1/connectors/run` `{id, input?}`: run an installed connector's
    /// entry on the local node. A `Null` input omits the field; a present
    /// input must be an object, the shape the contract fixes.
    pub fn connectors_run(&self, id: &str, input: Value) -> Result<Value, String> {
        require_field(id, "a connector id")?;
        if !input.is_null() && !input.is_object() {
            return Err("local: a connector run input must be an object".to_owned());
        }
        let body = if input.is_null() {
            json!({ "id": id })
        } else {
            json!({ "id": id, "input": input })
        };
        let (status, value) = self.exchange(RUN, Some(body))?;
        interpret(status, &value)
    }

    /// `POST /v1/node/connectors/run` `{node, id, version}`: run the connector
    /// on a PAIRED node through the local node's management relay (PR #387).
    /// `version` is required — the target resolves only an exact installed
    /// version; no code, paths or `input` cross P2P.
    pub fn connectors_run_remote(
        &self,
        node: &str,
        id: &str,
        version: &str,
    ) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(id, "a connector id")?;
        if version.trim().is_empty() {
            return Err("local: a remote run needs the exact installed version".to_owned());
        }
        let body = json!({ "node": node, "id": id, "version": version });
        let (status, value) = self.exchange(RELAY_RUN, Some(body))?;
        interpret_relay(status, &value)
    }
}

/// A required string argument, refused before any discovery, so a broken
/// press never touches the lock or the network.
fn require_field(value: &str, what: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("local: {what} is required"));
    }
    Ok(())
}

/// One local connector-route answer, interpreted: the route's `data` on
/// success, a presentable message on any failure. The control plane wraps
/// every route the same way (`{ok, data}` / `{ok, error}`), but the local
/// connector routes answer plain messages rather than the relay's coded
/// errors, so the mapping is simpler than the management one in `node.rs`.
/// Pure, so it is tested without a running node.
fn interpret(status: u16, value: &Value) -> Result<Value, String> {
    if status == 200 && value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(value.get("data").cloned().unwrap_or(Value::Null));
    }
    let error = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("unknown control error");
    match status {
        401 => Err("the local node rejected the Manager's token (a stale lock file?)".to_owned()),
        404 => Err("the local node does not answer connector calls (an older version?)".to_owned()),
        other => Err(format!("the local node answered HTTP {other}: {error}")),
    }
}

/// One relayed run answer, interpreted: the target's payload on success,
/// the target's own words on any failure. The relay route answers the coded
/// envelope the node management routes use (`{ok, data}` / `{ok, error:
/// "code: message"}` under `mgmt_http_status`), but unlike the fixed wording
/// in `node.rs` this mapping keeps the message verbatim: a remote run's
/// refusals carry the actionable detail (the version is not installed on the
/// target) next to the stable code, which the kernel's end-to-end contract
/// protects. Route-level 400s answer plain messages; both reach the UI word
/// for word. Pure, so it is tested without a running node.
fn interpret_relay(status: u16, value: &Value) -> Result<Value, String> {
    if status == 200 && value.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(value.get("data").cloned().unwrap_or(Value::Null));
    }
    let error = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("unknown control error");
    match status {
        401 => Err("the local node rejected the Manager's token (a stale lock file?)".to_owned()),
        404 => {
            Err("the local node does not answer connector relay calls (older version?)".to_owned())
        }
        _ => Err(error.to_owned()),
    }
}

/// The bridge's `connectors.*` commands: run the addressed operation on a
/// thread of its own — a call must never stall the window — and land the
/// answer in the state as `connectorOp` (`{command, id?, node?, ok, data}` or
/// `{command, id?, node?, ok: false, error}`).
pub fn ask(context: &ComponentContext, state: &Arc<Mutex<Value>>, command: &str, args: &Value) {
    let context = context.clone();
    let state = Arc::clone(state);
    let command = command.to_owned();
    let args = args.clone();
    std::thread::spawn(move || {
        let requested_id = string_arg(&args, "id").to_owned();
        let target_node = node_arg(&args).unwrap_or_default().to_owned();
        let outcome = run(&command, &args, &NodeClient::new(data_dir()));
        if let Err(message) = &outcome {
            tracing::warn!(%message, %command, "connector request failed");
        }
        let id = answer_id(&command, &requested_id, &outcome);
        let value = envelope(&command, &id, &target_node, outcome);
        let Ok(mut state) = state.lock() else {
            return;
        };
        if let Some(object) = state.as_object_mut() {
            object.insert("connectorOp".to_owned(), value);
        }
        crate::data::mark_read(&mut state, "connectorOp");
        context.emit("state", state.clone());
    });
}

/// One command mapped to its client method, routed on the optional target
/// node. The methods validate, so a broken press fails here before any
/// discovery or network I/O. `pub(crate)` so the tests drive the mapping
/// without a running node.
pub(crate) fn run(command: &str, args: &Value, client: &NodeClient) -> Result<Value, String> {
    match command {
        "connectors.list" => match node_arg(args) {
            // The relay has no list route (PR #387 carries run only): refused
            // honestly instead of silently answered with the local list.
            Some(_) => Err(
                "local: a remote connector list is not supported yet (relay: run only)".to_owned(),
            ),
            None => client.connectors_list(),
        },
        "connectors.install" => match node_arg(args) {
            // Remote install is local-only by design: dist paths never cross
            // P2P (the kernel's connector runtime seam says the same).
            Some(_) => {
                Err("local: a remote install is not supported (paths never cross P2P)".to_owned())
            }
            None => client.connectors_install(string_arg(args, "path")),
        },
        "connectors.run" => match node_arg(args) {
            Some(node) => {
                // The relay route's closed body contract takes no input.
                if !input_arg(args).is_null() {
                    Err(
                        "local: a remote run carries no input (relay takes node, id, version)"
                            .to_owned(),
                    )
                } else {
                    client.connectors_run_remote(
                        node,
                        string_arg(args, "id"),
                        string_arg(args, "version"),
                    )
                }
            }
            None => client.connectors_run(string_arg(args, "id"), input_arg(args)),
        },
        other => Err(format!("unknown connector command: {other}")),
    }
}

/// The target node a page addressed, when it addressed one: an absent or
/// blank `node` means the local node.
fn node_arg(args: &Value) -> Option<&str> {
    args.get("node")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|node| !node.is_empty())
}

/// The connector id an answer names: a run echoes the id it was asked for (so
/// the UI can match the answer to its ask), an install names the id the node
/// installed, a list names none.
fn answer_id(command: &str, requested_id: &str, outcome: &Result<Value, String>) -> String {
    match (command, outcome) {
        ("connectors.install", Ok(data)) => data
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        _ => requested_id.to_owned(),
    }
}

/// The answer envelope the UI files: `{command, id?, node?, ok, data|error}`.
/// The `id` key is present only when the answer names a connector, the `node`
/// key only when the ask targeted a remote node — both absent, not null,
/// because the UI matches on presence.
fn envelope(command: &str, id: &str, node: &str, outcome: Result<Value, String>) -> Value {
    let mut object = Map::new();
    object.insert("command".to_owned(), json!(command));
    if !id.is_empty() {
        object.insert("id".to_owned(), json!(id));
    }
    if !node.is_empty() {
        object.insert("node".to_owned(), json!(node));
    }
    match outcome {
        Ok(data) => {
            object.insert("ok".to_owned(), json!(true));
            object.insert("data".to_owned(), data);
        }
        Err(message) => {
            object.insert("ok".to_owned(), json!(false));
            object.insert("error".to_owned(), json!(message));
        }
    }
    Value::Object(object)
}

/// A string argument, empty when the page did not send it: the client method
/// turns the empty value into a clear error.
fn string_arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The run input the page sent; `Null` when it did not — the local client
/// method then omits the field, and a present non-object is refused.
fn input_arg(args: &Value) -> Value {
    args.get("input").cloned().unwrap_or(Value::Null)
}

#[cfg(test)]
mod remote_tests;
#[cfg(test)]
mod tests;
