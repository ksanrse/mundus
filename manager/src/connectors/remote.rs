//! The REMOTE connector run (contract v2): the management-relay client
//! method, its input validation and the relay answer interpretation.
//!
//! Split from `connectors.rs` under the file-size rule, mirroring how
//! `node.rs` splits its management methods into `node/ops.rs`: the bridge
//! dispatch, the answer envelope and the local routes stay in
//! `connectors.rs`; everything only the relayed run needs lives here.
//!
//! `POST /v1/node/connectors/run {node, id, version, input?}` (PR #387
//! `node_ops`) relays through the local node's management channel to a
//! PAIRED target, which runs the package ALREADY INSTALLED there by exact
//! id and version. No code bytes, paths or install requests cross P2P; the
//! input `{fileName, text}` is data text only, relayed VERBATIM to the
//! target's `main(input)` — with input a REAL import on the target, without
//! it an availability check (`main` receives `undefined` and answers
//! ready/status; the UI labels it an availability check, never an import).
//! `text` is capped at 1 MiB, refused client-side when larger; permissions
//! are checked on the TARGET pre-host like a local run, and the target's
//! refusals (size, permission) reach the UI verbatim.
//!
//! DEPENDENCY: the relay route takes `input` as of the conn-relay follow-up
//! (in flight, merge ordering with the orchestrator). Until it lands, a
//! remote run with input answers the route's 400 verbatim; a run without
//! input (the availability check) works today.

use serde_json::{json, Value};

use super::require_field;
use crate::node::NodeClient;

/// The management-channel relay route for a remote run (PR #387).
const RELAY_RUN: &str = "/v1/node/connectors/run";

/// The remote run input `text` size limit (contract v2): 1 MiB of UTF-8.
pub(crate) const MAX_INPUT_TEXT_BYTES: usize = 1024 * 1024;

impl NodeClient {
    /// `POST /v1/node/connectors/run` `{node, id, version, input?}`: run the
    /// connector on a PAIRED node through the local node's management relay
    /// (PR #387). `version` is required — the target resolves only an exact
    /// installed version. The input `{fileName, text}` is relayed verbatim:
    /// with it a real import on the target, without it an availability
    /// check. No code or paths cross P2P.
    pub fn connectors_run_remote(
        &self,
        node: &str,
        id: &str,
        version: &str,
        input: Value,
    ) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(id, "a connector id")?;
        if version.trim().is_empty() {
            return Err("local: a remote run needs the exact installed version".to_owned());
        }
        validate_remote_input(&input)?;
        let mut body = json!({ "node": node, "id": id, "version": version });
        if !input.is_null() {
            body["input"] = input;
        }
        let (status, value) = self.exchange(RELAY_RUN, Some(body))?;
        interpret_relay(status, &value)
    }
}

/// The remote run input, validated client-side before any discovery: an
/// object whose `fileName` and `text` are strings, `text` within the 1 MiB
/// limit. A `Null` input is the availability check and passes; the target
/// validates the shape authoritatively.
fn validate_remote_input(input: &Value) -> Result<(), String> {
    if input.is_null() {
        return Ok(());
    }
    let Some(object) = input.as_object() else {
        return Err("local: a remote run input must be an object".to_owned());
    };
    for field in ["fileName", "text"] {
        if let Some(value) = object.get(field) {
            if !value.is_string() {
                return Err(format!(
                    "local: a remote run input {field} must be a string"
                ));
            }
        }
    }
    if let Some(text) = object.get("text").and_then(Value::as_str) {
        if text.len() > MAX_INPUT_TEXT_BYTES {
            return Err(format!(
                "local: a remote run input text exceeds the 1 MiB limit ({} bytes)",
                text.len()
            ));
        }
    }
    Ok(())
}

/// One relayed run answer: the target's payload on success, the target's own
/// words on failure. The relay answers the coded envelope the management
/// routes use (`{ok, data}` / `{ok, error: "code: message"}` under
/// `mgmt_http_status`), but unlike `node.rs`'s fixed wording this keeps the
/// message verbatim — a remote run's refusals (version not installed,
/// permission refused, size limit) carry the actionable detail next to the
/// stable code, which the kernel's e2e contract protects. Route-level 400s
/// answer plain messages; both reach the UI word for word. Pure, so it is
/// tested without a running node.
pub(crate) fn interpret_relay(status: u16, value: &Value) -> Result<Value, String> {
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
