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
//! `text` is capped at 1 MiB raw (the kernel's run-input limit) and the
//! whole encoded request body at the node's 1 MiB HTTP limit (wrapper and
//! escaping included), both refused client-side when larger; permissions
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

// The streaming-import relay routes (contract v3), one per op. Field names
// on the wire are the contract's literals; the conn-relay follow-up owns the
// routes, so reconciling a naming deviation is a one-line change here.
const IMPORT_BEGIN: &str = "/v1/node/connectors/import/begin";
const IMPORT_CHUNK: &str = "/v1/node/connectors/import/chunk";
const IMPORT_FINISH: &str = "/v1/node/connectors/import/finish";
const IMPORT_CANCEL: &str = "/v1/node/connectors/import/cancel";
const IMPORT_STATUS: &str = "/v1/node/connectors/import/status";

/// The remote run input `text` size limit (contract v2): 1 MiB of UTF-8.
pub(crate) const MAX_INPUT_TEXT_BYTES: usize = 1024 * 1024;

/// The node's control plane caps the whole encoded HTTP body at 1 MiB
/// (`MAX_BODY_BYTES` in `runtime/crates/mundus-node/src/control.rs`), JSON
/// wrapper and string escaping included. The Manager refuses locally what
/// the node would answer with a bare 413, so the UI gets the actionable
/// message instead.
pub(crate) const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;

/// The hard cap on one import chunk's `text` (contract v3): 256 KiB. The
/// session honors the windowBytes the begin answer names, never above this.
pub(crate) const MAX_WINDOW_BYTES: usize = 256 * 1024;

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
        ensure_body_fits(
            RELAY_RUN,
            &body,
            "; use the streaming import (connectors.import.begin) for larger files",
        )?;
        let (status, value) = self.exchange(RELAY_RUN, Some(body))?;
        interpret_relay(status, &value)
    }

    /// `POST /v1/node/connectors/import/begin` `{node, id, version, fileName,
    /// totalBytes}`: open a streaming import session on a PAIRED target
    /// (contract v3). Answers `{importId, windowBytes}`; permissions are
    /// checked on the TARGET pre-host at begin, exactly like a run. No paths
    /// or code cross P2P — `fileName` is metadata, the data follows as chunk
    /// text.
    pub fn import_begin(
        &self,
        node: &str,
        id: &str,
        version: &str,
        file_name: &str,
        total_bytes: u64,
    ) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(id, "a connector id")?;
        if version.trim().is_empty() {
            return Err("local: a remote run needs the exact installed version".to_owned());
        }
        require_field(file_name, "a file name")?;
        let body = json!({
            "node": node,
            "id": id,
            "version": version,
            "fileName": file_name,
            "totalBytes": total_bytes,
        });
        let (status, value) = self.exchange(IMPORT_BEGIN, Some(body))?;
        interpret_relay(status, &value)
    }

    /// `POST /v1/node/connectors/import/chunk` `{node, importId, seq, text}`:
    /// send one window of the import data. Each chunk is a SEPARATE request;
    /// the target answers `{ack: seq, receivedBytes}` and a re-sent seq is a
    /// no-op (idempotent), which is what makes resume safe. `text` is capped
    /// at 256 KiB, refused client-side when larger.
    pub fn import_chunk(
        &self,
        node: &str,
        import_id: &str,
        seq: u64,
        text: &str,
    ) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(import_id, "an import id")?;
        if text.len() > MAX_WINDOW_BYTES {
            return Err(format!(
                "local: an import chunk exceeds the 256 KiB window ({} bytes)",
                text.len()
            ));
        }
        let body = json!({
            "node": node,
            "importId": import_id,
            "seq": seq,
            "text": text,
        });
        ensure_body_fits(IMPORT_CHUNK, &body, "")?;
        let (status, value) = self.exchange(IMPORT_CHUNK, Some(body))?;
        interpret_relay(status, &value)
    }

    /// `POST /v1/node/connectors/import/finish` `{node, importId}`: close the
    /// session; the target runs the entry's final call and answers its result
    /// `{ok, counts, items}`, returned verbatim.
    pub fn import_finish(&self, node: &str, import_id: &str) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(import_id, "an import id")?;
        let body = json!({ "node": node, "importId": import_id });
        let (status, value) = self.exchange(IMPORT_FINISH, Some(body))?;
        interpret_relay(status, &value)
    }

    /// `POST /v1/node/connectors/import/cancel` `{node, importId}`: abandon
    /// the session on the target; answers `{cancelled: true}`. The target
    /// cleans its temp spool on cancel, finish and TTL.
    pub fn import_cancel(&self, node: &str, import_id: &str) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(import_id, "an import id")?;
        let body = json!({ "node": node, "importId": import_id });
        let (status, value) = self.exchange(IMPORT_CANCEL, Some(body))?;
        interpret_relay(status, &value)
    }

    /// `POST /v1/node/connectors/import/status` `{node, importId}`: read the
    /// session state `{state, receivedBytes, nextSeq}` — the resume contract:
    /// the manager re-sends from `nextSeq`, and idempotent acks make that
    /// safe.
    pub fn import_status(&self, node: &str, import_id: &str) -> Result<Value, String> {
        require_field(node, "a target node id")?;
        require_field(import_id, "an import id")?;
        let body = json!({ "node": node, "importId": import_id });
        let (status, value) = self.exchange(IMPORT_STATUS, Some(body))?;
        interpret_relay(status, &value)
    }
}

/// Fail fast when the encoded relay body would exceed the node's HTTP cap.
/// The encoded size is what crosses loopback, not the raw text length: the
/// JSON wrapper always adds bytes and escaping can multiply them, so a
/// raw text within its own limit can still overflow the body cap.
fn ensure_body_fits(route: &str, body: &Value, hint: &str) -> Result<(), String> {
    let encoded = serde_json::to_vec(body)
        .map_err(|error| format!("local: cannot encode the {route} request: {error}"))?
        .len();
    if encoded > MAX_HTTP_BODY_BYTES {
        return Err(format!(
            concat!(
                "local: the {} request body would be {} bytes, ",
                "over the 1 MiB HTTP body limit ({} bytes); ",
                "JSON wrapping and escaping count toward it{}"
            ),
            route, encoded, MAX_HTTP_BODY_BYTES, hint
        ));
    }
    Ok(())
}

/// The remote run input, validated client-side before any discovery: an
/// object whose `fileName` and `text` are strings, `text` within the 1 MiB
/// raw limit. A `Null` input is the availability check and passes; the
/// target validates the shape authoritatively. The encoded-body guard in
/// `connectors_run_remote` is the HTTP-layer authority on top of this.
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
