//! The STREAMING import (contract v3): the chunked sender that moves a file
//! to a PAIRED target in UTF-8-safe windows, one HTTP request per chunk,
//! with progress, cancel and resume.
//!
//! Wire ops (additive, data only — no paths or code cross P2P), each a
//! separate POST to the local node's relay routes (client methods in
//! `remote.rs`):
//! - begin {node, id, version, fileName, totalBytes} -> {importId, windowBytes}
//! - chunk {node, importId, seq, text} -> {ack: seq, receivedBytes}
//!   (idempotent per seq — a re-send is a no-op on the target)
//! - finish {node, importId} -> the entry result {ok, counts, items}, verbatim
//! - cancel {node, importId} -> {cancelled: true}
//! - status {node, importId} -> {state, receivedBytes, nextSeq} (resume)
//!
//! Split under the file-size rule: the window reader, the shared types and
//! the one-shot op proxies live here; the session runner is `session.rs`;
//! the bridge entry that emits progress is `ask.rs`.
//!
//! Two ask modes share this machinery (the UI handoff is reconciled in the
//! PR body): a `connectors.import.begin` ask carrying `path` runs the whole
//! session on a background thread — the manager reads the file itself,
//! emits progress into `state.connectorImport` after every chunk ack, and
//! lands each op answer in `state.connectorOp`; without `path` the five
//! import commands are one-shot op proxies landing in `connectorOp`, so a
//! UI that slices with File.slice can drive the ops itself. Resume works in
//! both: status answers `nextSeq`, and the session re-sends only from there
//! (idempotent acks make re-sends safe; window boundaries are re-derived
//! deterministically, and the entry's own carry buffer absorbs any
//! record-boundary shift).
//!
//! DEPENDENCY: the import routes land with the conn-relay follow-up (in
//! flight, merge ordering with the orchestrator). Until they do, every
//! import ask answers the route's 404 verbatim — a clear error, never a
//! panic.

use std::io::Read;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use super::remote::MAX_WINDOW_BYTES;
use super::{require_field, string_arg};
use crate::node::NodeClient;

mod ask;
mod session;

pub(crate) use ask::ask_session;
pub(crate) use session::run_session;

/// The default window (contract v3): 256 KiB per chunk message. The session
/// honors the windowBytes the begin answer names, clamped to
/// [4, MAX_WINDOW_BYTES].
pub(crate) const DEFAULT_WINDOW_BYTES: usize = 256 * 1024;

/// The progress a manager-run session reports after each chunk ack:
/// receivedBytes/totalBytes is the UI's progress bar.
#[derive(Clone, Debug)]
pub(crate) struct ImportProgress {
    pub import_id: String,
    pub seq: u64,
    pub received_bytes: u64,
    pub total_bytes: u64,
}

/// One event a running session emits: an op answer (begin/status/finish/
/// cancel — chunk acks surface as Progress) or a progress tick.
pub(crate) enum SessionEvent {
    Op(&'static str, Result<Value, String>),
    Progress(ImportProgress),
}

/// How a manager-run session ended.
pub(crate) enum SessionOutcome {
    /// finish answered: the entry result, verbatim.
    Finished(Value),
    /// The cancel flag was set: the cancel op was sent, sending stopped.
    Cancelled,
    /// An op or the reader failed: the stage and the honest message.
    Failed(&'static str, String),
}

/// One in-flight manager-run session, registered by importId so a
/// `connectors.import.cancel` ask can stop the sending loop and a resume
/// re-derives the same window boundaries.
pub(crate) struct SessionHandle {
    pub cancel: Arc<AtomicBool>,
    pub window_bytes: usize,
}

pub(crate) fn sessions() -> &'static Mutex<std::collections::HashMap<String, SessionHandle>> {
    static SESSIONS: OnceLock<Mutex<std::collections::HashMap<String, SessionHandle>>> =
        OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// The chunked window reader: slices a byte source into UTF-8-safe windows
/// of at most `window` bytes. An incomplete trailing char's bytes carry into
/// the next window, so no window ever splits a code point; memory stays
/// bounded by one window plus the carry, never the source size.
pub(crate) struct WindowReader<R: Read> {
    reader: R,
    window: usize,
    carry: Vec<u8>,
    eof: bool,
}

impl<R: Read> WindowReader<R> {
    pub(crate) fn new(reader: R, window: usize) -> Self {
        Self {
            reader,
            window: window.clamp(4, MAX_WINDOW_BYTES),
            carry: Vec::new(),
            eof: false,
        }
    }

    /// The next window, or None at the end of the source. Err when the
    /// source is not valid UTF-8 or cannot be read — the contract's data is
    /// text, and an honest error beats a corrupted import.
    pub(crate) fn next_window(&mut self) -> Result<Option<String>, String> {
        // Top the carry up to one window plus the slack that detects a split
        // char (a UTF-8 code point is at most 4 bytes).
        while !self.eof && self.carry.len() < self.window + 4 {
            let mut buf = [0u8; 8192];
            let want = (self.window + 4 - self.carry.len()).min(buf.len());
            match self.reader.read(&mut buf[..want]) {
                Ok(0) => self.eof = true,
                Ok(n) => self.carry.extend_from_slice(&buf[..n]),
                Err(error) => {
                    return Err(format!("local: reading the import file failed: {error}"))
                }
            }
        }
        if self.carry.is_empty() {
            return Ok(None);
        }
        // Cut at the largest char boundary within one window: while the byte
        // after the cut is a UTF-8 continuation byte, the cut splits a code
        // point, so back off.
        let mut cut = self.carry.len().min(self.window);
        while cut < self.carry.len() && cut > 0 && is_continuation(self.carry[cut]) {
            cut -= 1;
        }
        if cut == 0 {
            // A continuation byte at the carry start means invalid UTF-8 (a
            // valid stream always starts a window on a char boundary).
            return Err("local: the import file is not valid UTF-8".to_owned());
        }
        let rest = self.carry.split_off(cut);
        let bytes = std::mem::replace(&mut self.carry, rest);
        let text = String::from_utf8(bytes)
            .map_err(|error| format!("local: the import file is not valid UTF-8: {error}"))?;
        Ok(Some(text))
    }
}

impl WindowReader<std::fs::File> {
    /// Open a file path and slice it into windows. The file is read
    /// incrementally — never whole into memory.
    pub(crate) fn from_path(path: &str, window: usize) -> Result<Self, String> {
        let file = std::fs::File::open(path)
            .map_err(|error| format!("local: cannot open the import file: {error}"))?;
        Ok(Self::new(file, window))
    }
}

fn is_continuation(byte: u8) -> bool {
    byte & 0xC0 == 0x80
}

/// A required string argument, refused before any discovery.
pub(crate) fn required_str<'a>(args: &'a Value, key: &str, what: &str) -> Result<&'a str, String> {
    let value = string_arg(args, key);
    require_field(value, what)?;
    Ok(value)
}

/// A required integer argument, refused before any discovery.
pub(crate) fn required_u64(args: &Value, key: &str, what: &str) -> Result<u64, String> {
    args.get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("local: {what} is required"))
}

/// An answer field read defensively: the contract's camelCase literal or the
/// wire's snake_case variant, so a conn-relay naming deviation cannot break
/// the session — reconciling it stays a one-line change here.
pub(crate) fn field<'a>(value: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    value.get(camel).or_else(|| value.get(snake))
}

/// Whether a begin ask runs the manager-orchestrated session: it carries the
/// file `path`, so the manager reads and slices the file itself.
pub(crate) fn is_session_ask(command: &str, args: &Value) -> bool {
    command == "connectors.import.begin" && !string_arg(args, "path").trim().is_empty()
}

/// The one-shot op proxies behind the five import commands (the UI-driven
/// mode): parse the ask, call the op, answer verbatim.
pub(crate) fn begin_op(args: &Value, client: &NodeClient) -> Result<Value, String> {
    let node = required_str(args, "node", "a target node id")?;
    let id = required_str(args, "id", "a connector id")?;
    let version = required_str(args, "version", "the exact installed version")?;
    let file_name = required_str(args, "fileName", "a file name")?;
    let total_bytes = required_u64(args, "totalBytes", "the import totalBytes")?;
    client.import_begin(node, id, version, file_name, total_bytes)
}

pub(crate) fn chunk_op(args: &Value, client: &NodeClient) -> Result<Value, String> {
    let node = required_str(args, "node", "a target node id")?;
    let import_id = required_str(args, "importId", "an import id")?;
    let seq = required_u64(args, "seq", "the chunk seq")?;
    let text = required_str(args, "text", "the chunk text")?;
    client.import_chunk(node, import_id, seq, text)
}

pub(crate) fn finish_op(args: &Value, client: &NodeClient) -> Result<Value, String> {
    let node = required_str(args, "node", "a target node id")?;
    let import_id = required_str(args, "importId", "an import id")?;
    client.import_finish(node, import_id)
}

pub(crate) fn cancel_op(args: &Value, client: &NodeClient) -> Result<Value, String> {
    let node = required_str(args, "node", "a target node id")?;
    let import_id = required_str(args, "importId", "an import id")?;
    // Stop a manager-run session with this importId, if one is in flight;
    // the cancel op itself reaches the target either way.
    if let Ok(sessions) = sessions().lock() {
        if let Some(handle) = sessions.get(import_id) {
            handle
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    client.import_cancel(node, import_id)
}

pub(crate) fn status_op(args: &Value, client: &NodeClient) -> Result<Value, String> {
    let node = required_str(args, "node", "a target node id")?;
    let import_id = required_str(args, "importId", "an import id")?;
    client.import_status(node, import_id)
}
