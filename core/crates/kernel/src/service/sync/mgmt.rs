//! Origin-side kernel API for P2P node management (see
//! `crate::sync_session::mgmt` for the wire protocol).
//!
//! `sync.node.op` is the generic entry point: it takes the target node id,
//! the wire operation id, and the closed parameter bag, and answers with a
//! value envelope — `ok: true` plus the result payloads (`status` and/or
//! `payload`), or `ok: false` plus a stable error code — so control routes
//! can map codes to HTTP statuses and the CLI to exit codes without parsing
//! error strings. `sync.node.status` keeps its original shape and delegates
//! here, so existing callers are unaffected.

use super::*;
use ::domain::sync_contracts::wire::MgmtParamsWire;

mod executor;

pub(crate) use executor::mgmt_executor;

/// `sync.node.status` — ask a paired peer for its status over the management
/// wire protocol. `operation` is optional and defaults to `status`; anything
/// outside the allowlist is refused before a frame is sent.
pub(crate) async fn handle_node_status(
    state: &Arc<ServiceState>,
    node: String,
    operation: Option<String>,
) -> Result<Value, String> {
    handle_node_op(
        state,
        node,
        operation.as_deref().unwrap_or("status"),
        MgmtParamsWire::default(),
    )
    .await
}

/// `sync.node.op` — run one allowlisted management operation against a
/// paired peer. The allowlist and the parameter matrix are enforced inside
/// `mgmt_request` before any frame is sent.
pub(crate) async fn handle_node_op(
    state: &Arc<ServiceState>,
    node: String,
    operation: &str,
    params: MgmtParamsWire,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        guard.as_ref().cloned()
    };
    let Some(runtime) = runtime else {
        return Ok(node_mgmt_error("peer_offline", "sync is not running"));
    };
    let Some(relay) = runtime.relay.as_ref() else {
        return Ok(node_mgmt_error(
            "peer_offline",
            "management requires the iroh peer transport",
        ));
    };
    Ok(relay
        .mgmt_request(&node, operation, params)
        .await
        .into_json())
}

fn node_mgmt_error(code: &str, message: &str) -> Value {
    json!({
        "ok": false,
        "error": code,
        "message": message,
        "request_id": Value::Null,
    })
}
