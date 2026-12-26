//! The local connector runtime commands (`connectors.list`,
//! `connectors.install`, `connectors.run`) the Manager's pages send, answered
//! through the LOCAL node's loopback control API exactly like the node
//! management commands in `node/ops.rs`.
//!
//! DEPENDENCY, documented in the PR: the loopback routes these commands call
//! are owned by the connectors-runtime worker (PR #385) and are not merged
//! yet. Until they land, every call below answers with the 404 "an older
//! version" message from `interpret` — a clear error, never a panic. The
//! paths and body shapes are the Manager's side of that contract, kept in one
//! const block so reconciling a deviation with the routes worker is a
//! one-line change:
//! - `GET  /v1/connectors` — no body; answers `{connectors: [{id, version,
//!   name}]}`;
//! - `POST /v1/connectors/install` `{path}` — a SERVER-LOCAL dist dir;
//!   answers `{id, version}`;
//! - `POST /v1/connectors/run` `{id, input?}` — answers `{result}`.
//!
//! Execution happens on the local node in this slice; remote execution over
//! the P2P management channel is out of it, so unlike the `node.*` commands
//! no body carries a target node. The transport is `NodeClient::exchange`,
//! shared with the management calls — one discovery, one HTTP pool — while
//! the answer interpretation is this module's own: the connector routes
//! answer plain messages, not the relay's coded errors.
//!
//! The answer lands in the state as `connectorOp` with the envelope
//! `{command, id?, ok, data|error}` — the shape `manager/ui/connectorsAsk.ts`
//! files against: a run answer names its connector id, an install answer
//! names the installed id, a list answer names none.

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
}

/// A required string argument, refused before any discovery, so a broken
/// press never touches the lock or the network.
fn require_field(value: &str, what: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("local: {what} is required"));
    }
    Ok(())
}

/// One connector-route answer, interpreted: the route's `data` on success, a
/// presentable message on any failure. The control plane wraps every route
/// the same way (`{ok, data}` / `{ok, error}`), but the connector routes
/// answer plain messages rather than the relay's coded errors, so the mapping
/// is simpler than the management one in `node.rs`. Pure, so it is tested
/// without a running node.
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

/// The bridge's `connectors.*` commands: run the addressed operation on a
/// thread of its own — a call must never stall the window — and land the
/// answer in the state as `connectorOp` (`{command, id?, ok, data}` or
/// `{command, id?, ok: false, error}`).
pub fn ask(context: &ComponentContext, state: &Arc<Mutex<Value>>, command: &str, args: &Value) {
    let context = context.clone();
    let state = Arc::clone(state);
    let command = command.to_owned();
    let args = args.clone();
    std::thread::spawn(move || {
        let requested_id = string_arg(&args, "id").to_owned();
        let outcome = run(&command, &args, &NodeClient::new(data_dir()));
        if let Err(message) = &outcome {
            tracing::warn!(%message, %command, "connector request failed");
        }
        let id = answer_id(&command, &requested_id, &outcome);
        let value = envelope(&command, &id, outcome);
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

/// One command mapped to its client method. The methods validate, so a broken
/// press fails here before any discovery or network I/O. `pub(crate)` so the
/// tests drive the mapping without a running node.
pub(crate) fn run(command: &str, args: &Value, client: &NodeClient) -> Result<Value, String> {
    match command {
        "connectors.list" => client.connectors_list(),
        "connectors.install" => client.connectors_install(string_arg(args, "path")),
        "connectors.run" => client.connectors_run(string_arg(args, "id"), input_arg(args)),
        other => Err(format!("unknown connector command: {other}")),
    }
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

/// The answer envelope the UI files: `{command, id?, ok, data|error}`. The
/// `id` key is present only when the answer names a connector — absent, not
/// null, because the UI matches on its presence.
fn envelope(command: &str, id: &str, outcome: Result<Value, String>) -> Value {
    let mut object = Map::new();
    object.insert("command".to_owned(), json!(command));
    if !id.is_empty() {
        object.insert("id".to_owned(), json!(id));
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

/// The run input the page sent; `Null` when it did not — the client method
/// then omits the field, and a present non-object is refused.
fn input_arg(args: &Value) -> Value {
    args.get("input").cloned().unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests;
