//! `sync.node.status` — ask a paired peer for its status over the management
//! wire protocol (see `crate::sync_session::mgmt`).
//!
//! The handler always answers with a value envelope — `ok: true` plus the
//! status payload, or `ok: false` plus a stable error code — so the control
//! route can map codes to HTTP statuses and the CLI to exit codes without
//! parsing error strings.

use super::*;

pub(crate) async fn handle_node_status(
    state: &Arc<ServiceState>,
    node: String,
    operation: Option<String>,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        guard.as_ref().cloned()
    };
    let Some(runtime) = runtime else {
        return Ok(node_status_error("peer_offline", "sync is not running"));
    };
    let Some(relay) = runtime.relay.as_ref() else {
        return Ok(node_status_error(
            "peer_offline",
            "management requires the iroh peer transport",
        ));
    };
    let operation = operation.as_deref().unwrap_or("status");
    Ok(relay.mgmt_request(&node, operation).await.into_json())
}

fn node_status_error(code: &str, message: &str) -> Value {
    json!({
        "ok": false,
        "error": code,
        "message": message,
        "request_id": Value::Null,
    })
}
