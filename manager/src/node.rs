//! The local node's control API: discovery through `mundus-server.lock.json`
//! and the node management calls it relays over P2P.
//!
//! The Manager manages ANY paired node through the LOCAL node's loopback
//! control API: the local node relays the addressed command to the chosen peer
//! over the iroh transport. This client is deliberately separate from
//! `engine.rs` — the Engine's own HTTP surface does not carry the node
//! management slice, and the Engine client stays untouched for
//! engine-specific operations.
//!
//! Discovery mirrors the `mundus-server` CLI: the lock file is re-read on
//! every call, so a node restarted under a new port is picked up on the next
//! ask. A node that is not running answers with a clear error, never a panic.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::events::Events;
use serde::Deserialize;
use serde_json::{json, Value};

/// The discovery lock the node writes at startup — the same file the
/// `mundus-server` CLI's client subcommands read.
pub const LOCK_FILE_NAME: &str = "mundus-server.lock.json";

/// A relayed management call crosses two machines. The kernel bounds its own
/// wait and answers `timeout`; this timeout only keeps a wedged local node
/// from hanging the asking thread forever.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The parts of the lock this client needs; the rest of the record is the
/// node's own and ignored here.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct NodeLock {
    http_port: u16,
    auth_token: String,
    device_id: String,
    #[serde(default)]
    official_build: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct NodeClient {
    data_dir: Option<PathBuf>,
}

impl NodeClient {
    pub fn new(data_dir: Option<PathBuf>) -> Self {
        Self { data_dir }
    }

    /// The running local node's port and token, re-read each time: the file
    /// is the only place that knows, and it changes when the node restarts.
    pub(crate) fn lock(&self) -> Result<NodeLock, String> {
        let directory = match &self.data_dir {
            Some(dir) => dir.clone(),
            None => data_dir().ok_or_else(|| {
                format!("the local node is not running (no {LOCK_FILE_NAME} found)")
            })?,
        };
        read_lock(&directory)
    }

    /// Ask a paired node for its status through the local node's P2P relay:
    /// POST /v1/node/status `{ "node": "<device-id>" }`. The answer is the
    /// relayed status envelope, or a presentable error message.
    pub fn status(&self, node: &str) -> Result<Value, String> {
        require_node(node)?;
        self.call("/v1/node/status", json!({ "node": node }))
    }

    /// One relayed management call, shared by every operation in `ops.rs`:
    /// POST `path` with `body`; the answer is the envelope's `data` or an error.
    fn call(&self, path: &str, body: Value) -> Result<Value, String> {
        let (status, value) = self.exchange(path, Some(body))?;
        interpret(status, &value)
    }

    /// One control-API exchange, raw: the HTTP status and the parsed body
    /// before interpretation (`None` is a GET, `Some` a POST). Interpretation
    /// is the caller's: coded relay errors here, plain messages in `connectors.rs`.
    pub(crate) fn exchange(&self, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
        self.exchange_with_timeout(path, body, TIMEOUT)
    }

    /// Control-API exchange with an explicit timeout (cloud sync connector runs
    /// can span minutes across many streams).
    pub(crate) fn exchange_with_timeout(
        &self,
        path: &str,
        body: Option<Value>,
        timeout: Duration,
    ) -> Result<(u16, Value), String> {
        let lock = self.lock()?;
        let url = format!("http://127.0.0.1:{}{path}", lock.http_port);
        let authorization = format!("Bearer {}", lock.auth_token);
        let agent = self.agent();
        let result = match body {
            Some(body) => agent
                .post(url)
                .header("Authorization", &authorization)
                .config()
                .timeout_global(Some(timeout))
                .build()
                .send_json(body),
            None => agent
                .get(url)
                .header("Authorization", &authorization)
                .config()
                .timeout_global(Some(timeout))
                .build()
                .call(),
        };
        let mut response = result.map_err(|error| {
            format!(
                "no reply from the local node at 127.0.0.1:{}: {error}",
                lock.http_port
            )
        })?;
        let status = response.status().as_u16();
        let value: Value = response
            .body_mut()
            .read_json()
            .map_err(|error| format!("the local node's reply is not json: {error}"))?;
        Ok((status, value))
    }

    fn agent(&self) -> &'static ureq::Agent {
        // One process-wide pool, as in `engine.rs`; it carries the two quirks
        // every control-API call needs: error statuses answer with the message
        // in the body, and a wedged node must not hang the asking thread.
        static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        AGENT.get_or_init(|| {
            let config = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(TIMEOUT))
                .build();
            ureq::Agent::new_with_config(config)
        })
    }
}

/// The target node id every management call addresses; refused before any
/// discovery, so a broken press never touches the lock or the network.
fn require_node(node: &str) -> Result<(), String> {
    if node.trim().is_empty() {
        return Err("local: a node device id is required".to_owned());
    }
    Ok(())
}

/// One control-API answer, interpreted: the relayed status on success, a
/// presentable message on any failure. Pure, so the mapping is tested without
/// a running node.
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
        404 => Err(
            "the local node does not answer node management calls (an older version?)".to_owned(),
        ),
        // The statuses the route maps the management error codes to.
        400 | 403 | 502 | 504 => {
            let (code, message) = split_code(error);
            Err(remote_message(code, message))
        }
        other => Err(format!("the local node answered HTTP {other}: {error}")),
    }
}

/// The route formats a remote failure as `"<code>: <message>"`; the code is
/// the stable part, the message is the peer's own words.
fn split_code(error: &str) -> (&str, &str) {
    match error.split_once(": ") {
        Some((code, message)) => (code, message),
        None => (error, error),
    }
}

/// A remote error code mapped to what a person should read. Codes with a
/// fixed wording get it; anything unknown keeps the peer's own message.
fn remote_message(code: &str, message: &str) -> String {
    match code {
        "unauthorized" => "the node refused the request (unauthorized)".to_owned(),
        "peer_offline" => "the node is offline".to_owned(),
        "timeout" => "the node did not answer in time".to_owned(),
        "capability_missing" => "the node does not support this operation".to_owned(),
        "unknown_operation" => "the node does not know this operation".to_owned(),
        "bad_request" => "the node rejected the request as invalid".to_owned(),
        "target_error" => "the node failed the request".to_owned(),
        _ => format!("the node answered with an error: {message}"),
    }
}

/// The discovery lock of a running local node, validated the way the
/// `mundus-server` CLI's client validates what it reads: the token is the
/// 64-hex-character value `auth::generate_token` mints.
fn read_lock(directory: &Path) -> Result<NodeLock, String> {
    data_guard::check(&directory.join(LOCK_FILE_NAME)).map_err(|refused| refused.to_string())?;
    let bytes = std::fs::read(directory.join(LOCK_FILE_NAME)).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "the local node is not running (no {LOCK_FILE_NAME} in {})",
                directory.display()
            )
        } else {
            format!("{LOCK_FILE_NAME} unreadable: {error}")
        }
    })?;
    let lock: NodeLock = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{LOCK_FILE_NAME} malformed: {error}"))?;
    if lock.http_port == 0
        || lock.auth_token.len() != 64
        || !lock.auth_token.bytes().all(|byte| byte.is_ascii_hexdigit())
        || lock.device_id.trim().is_empty()
    {
        return Err(format!("{LOCK_FILE_NAME}: incompatible format"));
    }
    data_guard::check_lock_origin(lock.official_build).map_err(|refused| refused.to_string())?;
    Ok(lock)
}

/// Where the local node keeps its lock, most specific first. `MUNDUS_DATA_DIR`
/// wins so a dev Manager reads the dev node even when one is installed.
pub fn data_dir() -> Option<PathBuf> {
    data_dirs()
        .into_iter()
        .find(|dir| dir.join(LOCK_FILE_NAME).is_file())
}

/// Every dir the local node may be running on, most specific first: the env
/// override the `mundus-server` CLI honours, the Engine's own data dir (the
/// embedded node runtime writes its lock next to `engine.lock.json`), and the
/// standalone server's platform default.
fn data_dirs() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = env_dir("MUNDUS_DATA_DIR") {
        candidates.push(dir);
    }
    if let Some(dir) = crate::engine::data_dir() {
        candidates.push(dir);
    }
    if let Some(dir) = crate::engine::data_home() {
        candidates.push(dir);
    }
    if let Some(dir) = default_server_dir() {
        candidates.push(dir);
    }
    candidates
}

/// The standalone server's platform default, as `mundus_node::dirs` resolves
/// it: `%LOCALAPPDATA%\mundus-server` on Windows, `$XDG_DATA_HOME/mundus-server`
/// or `~/.local/share/mundus-server` elsewhere.
fn default_server_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env_value("LOCALAPPDATA").map(|base| base.join(data_guard::SERVER_DIR_NAME))
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = env_value("XDG_DATA_HOME") {
            return Some(base.join(data_guard::SERVER_DIR_NAME));
        }
        env_value("HOME").map(|home| {
            home.join(".local")
                .join("share")
                .join(data_guard::SERVER_DIR_NAME)
        })
    }
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
}

/// An environment directory, trimmed and refused when empty.
fn env_value(name: &str) -> Option<PathBuf> {
    let value = std::env::var(name).ok()?;
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

/// The bridge's `node.status` command: ask a paired node for its status on a
/// thread of its own — a relay call crosses two machines and must never stall
/// the window — and land the answer in the state as `nodeStatus`
/// (`{node, ok, data}` or `{node, ok: false, error}`).
pub fn ask_status(context: &Events, state: &Arc<Mutex<Value>>, node: String) {
    let context = context.clone();
    let state = Arc::clone(state);
    std::thread::spawn(move || {
        let answer = NodeClient::new(data_dir()).status(&node);
        let value = match answer {
            Ok(data) => json!({ "node": node, "ok": true, "data": data }),
            Err(message) => {
                tracing::warn!(%message, "node status request failed");
                json!({ "node": node, "ok": false, "error": message })
            }
        };
        let Ok(mut state) = state.lock() else {
            return;
        };
        if let Some(object) = state.as_object_mut() {
            object.insert("nodeStatus".to_owned(), value);
        }
        crate::data::mark_read(&mut state, "nodeStatus");
        context.emit("state", state.clone());
    });
}

mod ops;
pub use ops::{ask, COMMANDS};

#[cfg(test)]
pub(crate) mod tests;
