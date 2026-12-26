//! The connector runtime commands (`connectors.list`, `connectors.install`,
//! `connectors.run`) the Manager's pages send, answered through the local
//! node's loopback control API like the node management commands in
//! `node/ops.rs`. Two execution targets, routed on the optional `node`:
//! - LOCAL (no `node`): the PR #385 routes — `GET /v1/connectors`,
//!   `POST /v1/connectors/install {path}`, `POST /v1/connectors/run
//!   {id, input?}` — answering plain messages (this file);
//! - REMOTE (`node` set): `connectors.run` only, via the management relay —
//!   `POST /v1/node/connectors/run {node, id, version, input?}` — implemented
//!   in `connectors/remote.rs` (contract v2 `{fileName, text}` input relayed
//!   verbatim, 1 MiB text cap, availability check without input, verbatim
//!   target errors; see its module doc).
//!
//! `version` is REQUIRED remotely, refused client-side when missing. Remote
//! `connectors.list` is NOT supported (no relay list route — gap routed by
//! the orchestrator) and remote install is local-only by design: both are
//! refused client-side in `run` below, never silently answered with a local
//! result.
//!
//! Answers land in `state.connectorOp` as `{command, id?, node?, ok,
//! data|error}` (the `connectorsAsk.ts` shape); errors keep the target's
//! own words, verbatim.
//!
//! The streaming import (contract v3) adds `connectors.import.begin`,
//! `.chunk`, `.finish`, `.cancel` and `.status`: the wire ops live in
//! `remote.rs`, the chunked sender — UTF-8-safe 256 KiB windows, progress,
//! cancel, resume — in `connectors/import.rs`. A begin ask carrying `path`
//! runs the whole session on a background thread (progress lands in
//! `state.connectorImport`); without `path` the five commands are one-shot
//! op proxies, so a UI that slices with File.slice can drive them itself.

use std::sync::{Arc, Mutex};

use manager_nsh::ComponentContext;
use serde_json::{json, Map, Value};

use crate::node::{data_dir, NodeClient};

// The loopback routes, one per operation (see the module doc).
const LIST: &str = "/v1/connectors";
const INSTALL: &str = "/v1/connectors/install";
const RUN: &str = "/v1/connectors/run";

/// The bridge commands this module answers. Listed here once so the bridge's
/// dispatch and `run`'s mapping below cannot drift apart silently — the
/// wiring test in `op_names.rs` checks both against this list.
pub const COMMANDS: &[&str] = &[
    "connectors.list",
    "connectors.install",
    "connectors.run",
    "connectors.import.begin",
    "connectors.import.chunk",
    "connectors.import.finish",
    "connectors.import.cancel",
    "connectors.import.status",
];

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
}

/// A required string argument, refused before any discovery, so a broken
/// press never touches the lock or the network. Shared with `remote.rs`.
pub(crate) fn require_field(value: &str, what: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("local: {what} is required"));
    }
    Ok(())
}

/// One local connector-route answer: the route's `data` on success, a
/// presentable message on failure. The local routes answer plain messages,
/// not the relay's coded errors. Pure, tested without a node.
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

/// The bridge's `connectors.*` commands: run the operation on a thread of
/// its own — a call must never stall the window — and land the answer in
/// the state as `connectorOp` (`{command, id?, node?, ok, data|error}`).
pub fn ask(context: &ComponentContext, state: &Arc<Mutex<Value>>, command: &str, args: &Value) {
    // A begin ask carrying the file path runs the whole streaming session
    // (chunked sender, progress, cancel, resume) instead of a one-shot op.
    if import::is_session_ask(command, args) {
        import::ask_session(context, state, args);
        return;
    }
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
/// node. The methods validate, so a broken press fails before any discovery
/// or network I/O. `pub(crate)` so the tests drive the mapping directly.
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
            Some(node) => client.connectors_run_remote(
                node,
                string_arg(args, "id"),
                string_arg(args, "version"),
                input_arg(args),
            ),
            None => client.connectors_run(string_arg(args, "id"), input_arg(args)),
        },
        // The streaming import ops (contract v3): one-shot proxies here; a
        // begin ask carrying `path` never reaches this map — ask() routes it
        // to the session runner in `import.rs` first.
        "connectors.import.begin" => import::begin_op(args, client),
        "connectors.import.chunk" => import::chunk_op(args, client),
        "connectors.import.finish" => import::finish_op(args, client),
        "connectors.import.cancel" => import::cancel_op(args, client),
        "connectors.import.status" => import::status_op(args, client),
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

/// The connector id an answer names: a run echoes the id it was asked for
/// (so the UI can match the answer to its ask), an install names the id the
/// node installed, a list names none.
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
/// `id` is present only when the answer names a connector, `node` only when
/// the ask targeted a remote node — both absent, not null, because the UI
/// matches on presence.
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

/// The run input the page sent; `Null` when it did not — the client methods
/// then omit the field (locally) or run the availability check (remotely).
fn input_arg(args: &Value) -> Value {
    args.get("input").cloned().unwrap_or(Value::Null)
}

mod import;
mod remote;

#[cfg(test)]
mod import_fake;
#[cfg(test)]
mod import_session_tests;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod remote_tests;
#[cfg(test)]
mod tests;
