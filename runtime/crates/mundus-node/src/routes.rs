//! Control-API route handlers. Every sync operation forwards to the kernel
//! with its own wire name (`sync.snapshot`, `sync.pair.connect`, ...) — the
//! server adds no operations of its own.

use hyper::StatusCode;
use serde_json::{json, Value};

use domain::sync_contracts::pairing_ticket::{
    encode_pairing_ticket, parse_pairing_ticket, PairingTicket,
};
use engine_base::lock_file::write_owner_only_json;

use crate::config::TRANSPORT;
use crate::control::{ControlState, Route};
use crate::host::MundusCoreHost;
use crate::lock::{read_peer_ticket, LOCK_FILE_NAME};

use super::test_ops;
use crate::sync as sync_ops;

pub(crate) type RouteError = (StatusCode, String);

pub(crate) async fn execute(
    route: Route,
    state: &ControlState,
    body: &Value,
) -> Result<Value, RouteError> {
    match route {
        Route::Health => Ok(json!({
            "status": "ok",
            "ready": true,
            "pid": std::process::id(),
            "device_id": state.device_id,
            "transport": TRANSPORT,
            "http_port": state.http_port,
            "last_error": state.errors.message(),
        })),
        Route::Snapshot => {
            // Pairing-outcome persistence lives in the background pump, not
            // here: no client poll is required for it to happen.
            call(&state.mundus_core, "sync.snapshot", json!({}))
                .await
                .map_err(internal)
        }
        Route::Peers => call(&state.mundus_core, "sync.peers", json!({}))
            .await
            .map_err(internal),
        Route::NodeStatus => node_status(state, body).await,
        Route::NodeOp(op) => crate::node_ops::execute(op, state, body).await,
        Route::PairShow => pair_show(state).await,
        Route::PairConnect => pair_connect(state, body).await,
        Route::PairAccept => pair_decision(state, body, "sync.pair.accept").await,
        Route::PairDecline => pair_decision(state, body, "sync.pair.decline").await,
        Route::PairCancel => pair_cancel(state).await,
        Route::ConnectorsList => Ok(state.connectors.list()),
        Route::ConnectorsInstall => connectors_install(state, body).await,
        Route::ConnectorsRun => connectors_run(state, body).await,
        Route::Shutdown => {
            let sender = state.shutdown_tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                let _ = sender.send(true);
            });
            Ok(json!({"status": "shutting_down"}))
        }
        Route::Metrics => Ok(json!({
            "pid": std::process::id(),
            "http_port": state.http_port,
            "device_id": state.device_id,
            "transport": TRANSPORT,
            "uptime_ms": state.started.elapsed().as_millis() as u64,
            "requests": state.requests.load(std::sync::atomic::Ordering::Relaxed),
            "mundus_core_panics": state.mundus_core.panic_count(),
            "test_ops": state.config.test_ops,
        })),
        Route::TestOps => {
            if !state.config.test_ops {
                return Err((StatusCode::NOT_FOUND, "test ops are disabled".to_string()));
            }
            match body.get("op").and_then(Value::as_str) {
                Some("sync_stop") => call(&state.mundus_core, "sync.stop", json!({}))
                    .await
                    .map_err(internal),
                Some("sync_start") => start_stopped_sync(state).await.map_err(internal),
                _ => test_ops::handle(
                    &state.mundus_core,
                    &state.device_id,
                    &state.device_name,
                    body,
                )
                .await
                .map_err(internal),
            }
        }
        Route::NotFound => Err((StatusCode::NOT_FOUND, "route not found".to_string())),
        Route::MethodNotAllowed => Err((
            StatusCode::METHOD_NOT_ALLOWED,
            "method not allowed".to_string(),
        )),
    }
}

/// Show this server's pairing code. Like the Manager's «Показать» action,
/// the request carries the escalated bind so the kernel hands out a
/// LAN-reachable ticket; with an explicit `--bind loopback` the ticket stays
/// loopback (single-machine use and tests).
async fn pair_show(state: &ControlState) -> Result<Value, RouteError> {
    let result = call(
        &state.mundus_core,
        "sync.pair.show",
        json!({"bind": state.pair_bind}),
    )
    .await
    .map_err(internal)?;
    let ticket = result
        .as_str()
        .filter(|ticket| !ticket.is_empty())
        .ok_or_else(|| internal("iroh pairing ticket is not available"))?;
    let envelope =
        encode_pairing_ticket(&PairingTicket::Iroh(ticket.to_string())).map_err(internal)?;
    update_lock_ticket(state, Some(envelope.clone()))
        .await
        .map_err(internal)?;
    Ok(json!({
        "transport": TRANSPORT,
        "pairing_ticket": envelope,
    }))
}

/// Consume a pairing code (the Manager's code, arriving via `pair
/// --code-file`): validate it, then hand it to the kernel's own consent
/// flow. The kernel dial is asynchronous — the outcome appears in
/// `sync.snapshot` as `outgoing_pairing` until the Manager accepts.
async fn pair_connect(state: &ControlState, body: &Value) -> Result<Value, RouteError> {
    let code = body
        .as_str()
        .map(str::to_string)
        .or_else(|| string_field(body, &["pairing_code", "pairingTicket", "ticket", "code"]))
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "pairing code is required".to_string(),
            )
        })?;
    // Validate before touching the running sync. The parser accepts legacy
    // raw iroh tickets and iroh envelopes only; anything else is rejected
    // here, not inside the kernel.
    parse_pairing_ticket(&code).map_err(|error| (StatusCode::BAD_REQUEST, error))?;
    let result = call(
        &state.mundus_core,
        "sync.pair.connect",
        json!({"pairing_code": code, "bind": state.pair_bind}),
    )
    .await
    .map_err(internal)?;
    // Keep any previously stored peer ticket in place: it is replaced only
    // when the background pump observes the new pairing reach "connected".
    *state.pending_peer_ticket.lock().await = Some(code);
    Ok(result)
}

async fn pair_decision(
    state: &ControlState,
    body: &Value,
    operation: &str,
) -> Result<Value, RouteError> {
    let device_id = string_field(body, &["device_id", "deviceId"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "device_id is required".to_string()))?;
    call(
        &state.mundus_core,
        operation,
        json!({"device_id": device_id}),
    )
    .await
    .map_err(internal)
}

/// Ask a paired peer for its status over the management wire protocol. The
/// kernel always answers with a value envelope; the error code inside maps to
/// the HTTP status here so the CLI can turn remote failures into exit code 4.
/// `op` is a test-only operation override (the v1 allowlist is `status`).
async fn node_status(state: &ControlState, body: &Value) -> Result<Value, RouteError> {
    let node = string_field(body, &["node", "device_id", "deviceId"]).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "node device id is required".to_string(),
        )
    })?;
    let op = string_field(body, &["op", "operation"]);
    let result = call(
        &state.mundus_core,
        "sync.node.status",
        json!({ "node": node, "op": op }),
    )
    .await
    .map_err(internal)?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        return Ok(result);
    }
    let code = result
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("target_error");
    let message = result
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or(code);
    Err((mgmt_http_status(code), format!("{code}: {message}")))
}

/// HTTP mapping for management error codes: authorization and bad requests
/// are client errors, an incapable or failing target is a bad gateway, and
/// unreachable targets time out at the gateway. Shared with the node
/// management routes ([`crate::node_ops`]).
pub(crate) fn mgmt_http_status(code: &str) -> StatusCode {
    match code {
        "unauthorized" => StatusCode::FORBIDDEN,
        "unknown_operation" | "bad_request" => StatusCode::BAD_REQUEST,
        "target_error" | "capability_missing" => StatusCode::BAD_GATEWAY,
        "peer_offline" | "timeout" => StatusCode::GATEWAY_TIMEOUT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

async fn pair_cancel(state: &ControlState) -> Result<Value, RouteError> {
    let result = call(&state.mundus_core, "sync.pair.cancel", json!({}))
        .await
        .map_err(internal)?;
    // Drop the in-memory attempt only; a previously stored peer ticket is
    // kept — cancelling a replacement attempt must not unpair a working peer.
    *state.pending_peer_ticket.lock().await = None;
    Ok(result)
}

/// Local connector install (POST `/v1/connectors/install` `{path}`) — the
/// human approval act on this node. Refusals (unreadable path, invalid
/// manifest, sha256 mismatch, not-newer update) are client errors.
async fn connectors_install(state: &ControlState, body: &Value) -> Result<Value, RouteError> {
    let path = string_field(body, &["path"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "path is required".to_string()))?;
    state
        .connectors
        .install(std::path::Path::new(&path))
        .map_err(|message| (StatusCode::BAD_REQUEST, message))
}

/// Local connector run (POST `/v1/connectors/run` `{id, input}`): run the
/// installed connector on this node, passing `input` to its `main`.
async fn connectors_run(state: &ControlState, body: &Value) -> Result<Value, RouteError> {
    let id = string_field(body, &["id", "connector_id"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "id is required".to_string()))?;
    let input = body.get("input").cloned().unwrap_or(Value::Null);
    state
        .connectors
        .run_local(&id, input)
        .await
        .map_err(|message| (StatusCode::BAD_REQUEST, message))
}

async fn start_stopped_sync(state: &ControlState) -> Result<Value, String> {
    let boot_bind = state
        .boot_bind
        .lock()
        .await
        .ok_or_else(|| "boot bind is not resolved yet".to_string())?;
    let port = sync_ops::available_sync_port(boot_bind).await?;
    let peer_ticket = read_peer_ticket(&state.config.data_dir)?;
    sync_ops::start_sync(
        &state.mundus_core,
        &state.device_id,
        &state.device_name,
        port,
        peer_ticket,
        boot_bind,
        &state.sync_policy,
    )
    .await?;
    Ok(json!({"status": "running", "port": port}))
}

pub(crate) async fn update_lock_ticket(
    state: &ControlState,
    ticket: Option<String>,
) -> Result<(), String> {
    let mut lock = state.lock.lock().await;
    lock.transport_public_key = match ticket.as_deref() {
        Some(ticket) => Some(
            kernel::iroh_transport::from_pairing_ticket(ticket)?
                .id
                .to_string(),
        ),
        None => None,
    };
    lock.pairing_ticket = ticket;
    write_owner_only_json(&state.config.data_dir.join(LOCK_FILE_NAME), &*lock)
        .map_err(|error| error.to_string())
}

pub(crate) async fn call(
    mundus_core: &MundusCoreHost,
    operation: &str,
    params: Value,
) -> Result<Value, String> {
    mundus_core.call(operation, params).await
}

pub(crate) fn string_field(body: &Value, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        body.get(*name)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(|value| value.trim().to_string())
    })
}

pub(crate) fn internal(message: impl Into<String>) -> RouteError {
    (StatusCode::INTERNAL_SERVER_ERROR, message.into())
}
