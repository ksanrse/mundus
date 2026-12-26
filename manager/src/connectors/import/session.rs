//! The streaming-import session runner (contract v3): composes the five
//! relay ops into one import — begin (or status on resume), the chunk loop
//! with progress, finish — on the caller's thread. The bridge entry in
//! `ask.rs` runs it on a background thread and emits the events.
//!
//! Resume re-sends only unacked seqs: status names `nextSeq`, the window
//! reader re-derives the same deterministic windows and skips the acked
//! ones, and idempotent acks make any re-send a no-op on the target. Window
//! boundaries are re-derived with the contract default window, which is
//! safe: the target tracks receivedBytes/nextSeq authoritatively and the
//! entry's own carry buffer absorbs any record-boundary shift. Progress
//! resumes from the status's own receivedBytes (never from zero), and
//! before finish the manager re-checks its own sent-byte count against the
//! declared totalBytes — defense in depth behind the target's finish gate.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::{
    field, required_str, sessions, ImportProgress, SessionEvent, SessionOutcome, WindowReader,
    DEFAULT_WINDOW_BYTES,
};
use crate::node::NodeClient;

/// The session arguments, parsed and validated before any discovery.
struct SessionArgs {
    node: String,
    id: String,
    version: String,
    file_name: String,
    total_bytes: u64,
    path: String,
    import_id: Option<String>,
    window_bytes: Option<usize>,
}

impl SessionArgs {
    fn from_args(args: &Value) -> Result<Self, String> {
        let node = required_str(args, "node", "a target node id")?;
        let id = required_str(args, "id", "a connector id")?;
        let version = required_str(args, "version", "the exact installed version")?;
        let file_name = required_str(args, "fileName", "a file name")?;
        let path = required_str(args, "path", "the import file path")?;
        // totalBytes comes from the ask, or from the file itself (path mode
        // always has the file, so the size is knowable manager-side).
        let total_bytes = match args.get("totalBytes").and_then(Value::as_u64) {
            Some(bytes) => bytes,
            None => std::fs::metadata(path)
                .map_err(|error| format!("local: cannot stat the import file: {error}"))?
                .len(),
        };
        let import_id = args
            .get("importId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let window_bytes = args
            .get("windowBytes")
            .and_then(Value::as_u64)
            .map(|bytes| bytes as usize);
        Ok(Self {
            node: node.to_owned(),
            id: id.to_owned(),
            version: version.to_owned(),
            file_name: file_name.to_owned(),
            total_bytes,
            path: path.to_owned(),
            import_id,
            window_bytes,
        })
    }
}

/// Run one streaming import session against the relay: begin (or status on
/// resume), the chunk loop with progress, finish. `cancel` is checked
/// between chunks; setting it stops the sending and sends the cancel op.
/// Every op answer and every progress tick goes to `emit`.
pub(crate) fn run_session(
    client: &NodeClient,
    args: &Value,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(SessionEvent),
) -> SessionOutcome {
    let sa = match SessionArgs::from_args(args) {
        Ok(sa) => sa,
        Err(message) => {
            emit(SessionEvent::Op("begin", Err(message.clone())));
            return SessionOutcome::Failed("begin", message);
        }
    };
    let (import_id, window, start_seq, start_received) = match &sa.import_id {
        // Resume: status names nextSeq; re-send only from there. The window
        // must match the original session's, or the re-derived boundaries
        // would not line up with the target's nextSeq: the ask may carry
        // windowBytes (the UI remembers it from the first begin answer), the
        // session registry remembers it in this process, and the contract
        // default is the fallback.
        Some(import_id) => match client.import_status(&sa.node, import_id) {
            Err(message) => {
                emit(SessionEvent::Op("status", Err(message.clone())));
                return SessionOutcome::Failed("status", message);
            }
            Ok(data) => {
                emit(SessionEvent::Op("status", Ok(data.clone())));
                let next_seq = field(&data, "nextSeq", "next_seq")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                // Progress resumes from the target's own receivedBytes, so
                // it never restarts from zero after a disconnect.
                let received = field(&data, "receivedBytes", "received_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let window =
                    sa.window_bytes
                        .or_else(|| {
                            sessions().lock().ok().and_then(|sessions| {
                                sessions.get(import_id).map(|h| h.window_bytes)
                            })
                        })
                        .unwrap_or(DEFAULT_WINDOW_BYTES);
                (import_id.clone(), window, next_seq, received)
            }
        },
        None => {
            match client.import_begin(&sa.node, &sa.id, &sa.version, &sa.file_name, sa.total_bytes)
            {
                Err(message) => {
                    emit(SessionEvent::Op("begin", Err(message.clone())));
                    return SessionOutcome::Failed("begin", message);
                }
                Ok(data) => {
                    emit(SessionEvent::Op("begin", Ok(data.clone())));
                    let Some(import_id) = field(&data, "importId", "import_id")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                    else {
                        let message =
                            "local: the target answered begin with no importId".to_owned();
                        emit(SessionEvent::Op("begin", Err(message.clone())));
                        return SessionOutcome::Failed("begin", message);
                    };
                    let window = field(&data, "windowBytes", "window_bytes")
                        .and_then(Value::as_u64)
                        .map(|bytes| bytes as usize)
                        .unwrap_or(DEFAULT_WINDOW_BYTES);
                    (import_id, window, 0, 0)
                }
            }
        }
    };
    let mut reader = match WindowReader::from_path(&sa.path, window) {
        Ok(reader) => reader,
        Err(message) => return SessionOutcome::Failed("begin", message),
    };
    // Resume: re-derive the same deterministic windows and skip the acked
    // ones, so only unacked seqs are re-sent.
    for _ in 0..start_seq {
        match reader.next_window() {
            Ok(Some(_)) => {}
            Ok(None) => {
                return SessionOutcome::Failed(
                    "chunk",
                    "local: the file ended before the resume point".to_owned(),
                )
            }
            Err(message) => return SessionOutcome::Failed("chunk", message),
        }
    }
    let mut seq = start_seq;
    // The manager's own count of the bytes it read and sent, starting from
    // the target's receivedBytes on a resume so progress never restarts
    // from zero; the finish gate below compares it with the declaration.
    let mut sent_bytes = start_received;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let answer = client.import_cancel(&sa.node, &import_id);
            emit(SessionEvent::Op("cancel", answer));
            return SessionOutcome::Cancelled;
        }
        let text = match reader.next_window() {
            Ok(Some(text)) => text,
            Ok(None) => break,
            Err(message) => return SessionOutcome::Failed("chunk", message),
        };
        match client.import_chunk(&sa.node, &import_id, seq, &text) {
            Err(message) => {
                emit(SessionEvent::Op("chunk", Err(message.clone())));
                return SessionOutcome::Failed("chunk", message);
            }
            Ok(data) => {
                if let Some(acked) = field(&data, "ack", "ack").and_then(Value::as_u64) {
                    if acked != seq {
                        let message =
                            format!("local: the target acked seq {acked} for chunk {seq}");
                        emit(SessionEvent::Op("chunk", Err(message.clone())));
                        return SessionOutcome::Failed("chunk", message);
                    }
                }
                sent_bytes += text.len() as u64;
                // Progress prefers the target's own receivedBytes; the
                // local count is the fallback (and the resume base).
                let received_bytes = field(&data, "receivedBytes", "received_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(sent_bytes);
                emit(SessionEvent::Progress(ImportProgress {
                    import_id: import_id.clone(),
                    seq,
                    received_bytes,
                    total_bytes: sa.total_bytes,
                }));
                seq += 1;
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        let answer = client.import_cancel(&sa.node, &import_id);
        emit(SessionEvent::Op("cancel", answer));
        return SessionOutcome::Cancelled;
    }
    // Defense in depth behind the target's own finish gate: the manager
    // counted the bytes it read and sent itself, so a transfer that came
    // up short of the declared totalBytes fails here before the finish op
    // is ever sent.
    if sent_bytes != sa.total_bytes {
        let message = format!(
            "local: sent {sent_bytes} of {} declared bytes, refusing finish",
            sa.total_bytes
        );
        emit(SessionEvent::Op("finish", Err(message.clone())));
        return SessionOutcome::Failed("finish", message);
    }
    match client.import_finish(&sa.node, &import_id) {
        Err(message) => {
            emit(SessionEvent::Op("finish", Err(message.clone())));
            SessionOutcome::Failed("finish", message)
        }
        Ok(data) => {
            emit(SessionEvent::Op("finish", Ok(data.clone())));
            SessionOutcome::Finished(data)
        }
    }
}
