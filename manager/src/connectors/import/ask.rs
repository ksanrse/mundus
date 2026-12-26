//! The bridge entry for a manager-run streaming import (contract v3): runs
//! the session on a background thread, lands every op answer in
//! `state.connectorOp`, emits progress into `state.connectorImport` after
//! each chunk ack, and registers the cancel handle so a
//! `connectors.import.cancel` ask can stop the sending loop.
//!
//! The terminal envelope names the op that produced it (`connectors.import.
//! finish` with the entry result verbatim, `.cancel` when cancelled, the
//! failing stage's op on error), and the progress slot carries the terminal
//! state (done/cancelled/failed) for the UI.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use manager_nsh::ComponentContext;
use serde_json::{json, Value};

use super::super::{envelope, node_arg};
use super::{
    field, run_session, sessions, string_arg, ImportProgress, SessionEvent, SessionHandle,
    SessionOutcome,
};
use crate::node::{data_dir, NodeClient};

pub(crate) fn ask_session(context: &ComponentContext, state: &Arc<Mutex<Value>>, args: &Value) {
    let context = context.clone();
    let state = Arc::clone(state);
    let args = args.clone();
    std::thread::spawn(move || {
        let cancel = Arc::new(AtomicBool::new(false));
        let node = node_arg(&args).unwrap_or_default().to_owned();
        let id = string_arg(&args, "id").to_owned();
        let file_name = string_arg(&args, "fileName").to_owned();
        let last_progress = std::cell::RefCell::new(None::<ImportProgress>);
        let mut import_id = String::new();
        let mut emit = |event: SessionEvent| {
            let (slot, value) = match event {
                SessionEvent::Op(name, answer) => {
                    if name == "begin" {
                        if let Ok(data) = &answer {
                            import_id = field(data, "importId", "import_id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            let window_bytes = field(data, "windowBytes", "window_bytes")
                                .and_then(Value::as_u64)
                                .map(|bytes| bytes as usize)
                                .unwrap_or(super::DEFAULT_WINDOW_BYTES);
                            if !import_id.is_empty() {
                                if let Ok(mut sessions) = sessions().lock() {
                                    sessions.insert(
                                        import_id.clone(),
                                        SessionHandle {
                                            cancel: Arc::clone(&cancel),
                                            window_bytes,
                                        },
                                    );
                                }
                            }
                        }
                    }
                    (
                        "connectorOp",
                        envelope(&format!("connectors.import.{name}"), &id, &node, answer),
                    )
                }
                SessionEvent::Progress(progress) => {
                    *last_progress.borrow_mut() = Some(progress.clone());
                    (
                        "connectorImport",
                        json!({
                            "importId": progress.import_id,
                            "node": node,
                            "id": id,
                            "fileName": file_name,
                            "totalBytes": progress.total_bytes,
                            "receivedBytes": progress.received_bytes,
                            "nextSeq": progress.seq + 1,
                            "state": "running",
                        }),
                    )
                }
            };
            if let Ok(mut state) = state.lock() {
                if let Some(object) = state.as_object_mut() {
                    object.insert(slot.to_owned(), value);
                }
                crate::data::mark_read(&mut state, slot);
                context.emit("state", state.clone());
            }
        };
        let outcome = run_session(&NodeClient::new(data_dir()), &args, &cancel, &mut emit);
        if !import_id.is_empty() {
            if let Ok(mut sessions) = sessions().lock() {
                sessions.remove(&import_id);
            }
        }
        // The final envelope and the terminal progress state.
        let (command, outcome, slot_state): (String, Result<Value, String>, &str) = match outcome {
            SessionOutcome::Finished(data) => {
                ("connectors.import.finish".to_owned(), Ok(data), "done")
            }
            SessionOutcome::Cancelled => (
                "connectors.import.cancel".to_owned(),
                Ok(json!({ "cancelled": true })),
                "cancelled",
            ),
            SessionOutcome::Failed(stage, message) => {
                (format!("connectors.import.{stage}"), Err(message), "failed")
            }
        };
        if let Ok(mut state) = state.lock() {
            if let Some(object) = state.as_object_mut() {
                let value = envelope(&command, &id, &node, outcome);
                object.insert("connectorOp".to_owned(), value);
                if let Some(progress) = last_progress.borrow().as_ref() {
                    object.insert(
                        "connectorImport".to_owned(),
                        json!({
                            "importId": progress.import_id,
                            "node": node,
                            "id": id,
                            "fileName": file_name,
                            "totalBytes": progress.total_bytes,
                            "receivedBytes": progress.received_bytes,
                            "nextSeq": progress.seq + 1,
                            "state": slot_state,
                        }),
                    );
                }
            }
            crate::data::mark_read(&mut state, "connectorOp");
            crate::data::mark_read(&mut state, "connectorImport");
            context.emit("state", state.clone());
        }
    });
}
