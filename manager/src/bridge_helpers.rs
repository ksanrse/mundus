//! Small pure helpers shared by the bridge, split out to keep `bridge.rs`
//! under the file-size limit. Included as a module, not a separate crate.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

/// A pairing ticket is opaque: the Engine answers a string or an object, and
/// the page shows whatever came back as text.
pub(super) fn ticket(value: Value) -> Value {
    match value {
        Value::String(ticket) => json!(ticket),
        Value::Null => json!(""),
        other => json!(other.to_string()),
    }
}

/// Whether a page still has something in flight.
pub(super) fn is_busy(route: &str, state: &Arc<Mutex<Value>>) -> bool {
    let state = match state.lock() {
        Ok(state) => state,
        Err(_) => return false,
    };
    match route {
        "server" => {
            let percent = state["updates"]["percent"].as_f64().unwrap_or(0.0);
            let downloading = state["updates"]["state"]
                .as_str()
                .is_some_and(|state| state == "downloading");
            downloading && percent < 100.0
        }
        _ => false,
    }
}
