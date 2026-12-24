use hyper::StatusCode;
use serde_json::{json, Value};

use domain::sync_contracts::pairing_ticket::{
    encode_pairing_ticket, parse_pairing_ticket, PairingTicket,
};

use crate::lock_file::write_owner_only_json;

use super::control::{ControlState, Route};
use super::lock::{read_peer_ticket, remove_peer_ticket, write_peer_ticket, LOCK_FILE_NAME};
use super::{runtime, test_ops};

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
            "transport": state.config.transport.as_str(),
            "control_port": state.control_port,
        })),
        Route::Snapshot => {
            let snapshot = call(&state.ark, "sync.snapshot", json!({}))
                .await
                .map_err(internal)?;
            persist_connected(state, &snapshot)
                .await
                .map_err(internal)?;
            Ok(snapshot)
        }
        Route::Peers => call(&state.ark, "sync.peers", json!({}))
            .await
            .map_err(internal),
        Route::PairShow => pair_show(state).await,
        Route::PairConnect => pair_connect(state, body).await,
        Route::PairAccept => pair_decision(state, body, "sync.pair.accept").await,
        Route::PairDecline => pair_decision(state, body, "sync.pair.decline").await,
        Route::PairCancel => pair_cancel(state).await,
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
            "control_port": state.control_port,
            "device_id": state.device_id,
            "transport": state.config.transport.as_str(),
            "uptime_ms": state.started.elapsed().as_millis() as u64,
            "requests": state.requests.load(std::sync::atomic::Ordering::Relaxed),
            "ark_panics": state.ark.panic_count(),
            "test_ops": state.config.test_ops,
        })),
        Route::TestOps => {
            if !state.config.test_ops {
                return Err((StatusCode::NOT_FOUND, "test ops are disabled".to_string()));
            }
            match body.get("op").and_then(Value::as_str) {
                Some("sync_stop") => call(&state.ark, "sync.stop", json!({}))
                    .await
                    .map_err(internal),
                Some("sync_start") => start_stopped_sync(state).await.map_err(internal),
                _ => test_ops::handle(&state.ark, &state.device_id, &state.device_name, body)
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

async fn pair_show(state: &ControlState) -> Result<Value, RouteError> {
    let result = call(
        &state.ark,
        "sync.pair.show",
        json!({"bind": state.config.bind}),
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
        "transport": "iroh",
        "pairing_ticket": envelope,
    }))
}

async fn pair_connect(state: &ControlState, body: &Value) -> Result<Value, RouteError> {
    let ticket = body
        .as_str()
        .map(str::to_string)
        .or_else(|| string_field(body, &["pairing_code", "pairingTicket", "ticket", "code"]))
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "pairing ticket is required".to_string(),
            )
        })?;
    match parse_pairing_ticket(&ticket).map_err(|error| (StatusCode::BAD_REQUEST, error))? {
        PairingTicket::Iroh(_) => {}
        PairingTicket::Tailcat { .. } => {
            return Err((
                StatusCode::BAD_REQUEST,
                "tailcat is not supported by this syncd build".to_string(),
            ));
        }
    }
    let result = call(
        &state.ark,
        "sync.pair.connect",
        json!({"pairing_code": ticket, "bind": state.config.bind}),
    )
    .await
    .map_err(internal)?;
    remove_peer_ticket(&state.config.data_dir).map_err(internal)?;
    *state.pending_peer_ticket.lock().await = Some(ticket);
    Ok(result)
}

async fn pair_decision(
    state: &ControlState,
    body: &Value,
    operation: &str,
) -> Result<Value, RouteError> {
    let device_id = string_field(body, &["device_id", "deviceId"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "device_id is required".to_string()))?;
    call(&state.ark, operation, json!({"device_id": device_id}))
        .await
        .map_err(internal)
}

async fn pair_cancel(state: &ControlState) -> Result<Value, RouteError> {
    let result = call(&state.ark, "sync.pair.cancel", json!({}))
        .await
        .map_err(internal)?;
    *state.pending_peer_ticket.lock().await = None;
    remove_peer_ticket(&state.config.data_dir).map_err(internal)?;
    Ok(result)
}

async fn start_stopped_sync(state: &ControlState) -> Result<Value, String> {
    let port = runtime::available_sync_port(state.config.bind).await?;
    let peer_ticket = read_peer_ticket(&state.config.data_dir)?;
    runtime::start_sync(
        &state.ark,
        &state.config,
        &state.device_id,
        &state.device_name,
        port,
        peer_ticket,
    )
    .await?;
    Ok(json!({"status": "running", "port": port}))
}

async fn persist_connected(state: &ControlState, snapshot: &Value) -> Result<(), String> {
    let status = snapshot
        .get("outgoing_pairing")
        .and_then(|outgoing| outgoing.get("status"))
        .and_then(Value::as_str);
    let pending = state.pending_peer_ticket.lock().await.clone();
    match (status, pending) {
        (Some("connected"), Some(ticket)) => {
            write_peer_ticket(&state.config.data_dir, &ticket)?;
            *state.pending_peer_ticket.lock().await = None;
        }
        (Some("declined"), _) => {
            *state.pending_peer_ticket.lock().await = None;
            remove_peer_ticket(&state.config.data_dir)?;
        }
        _ => {}
    }
    Ok(())
}

async fn update_lock_ticket(state: &ControlState, ticket: Option<String>) -> Result<(), String> {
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

async fn call(
    ark: &std::sync::Arc<crate::ark_host::ArkHost>,
    operation: &str,
    params: Value,
) -> Result<Value, String> {
    let response = ark
        .request(operation, params)
        .await
        .map_err(|error| format!("{operation} failed: {error}"))?;
    if response.ok {
        Ok(response.data)
    } else {
        Err(format!(
            "{operation} rejected: {}",
            response
                .error
                .unwrap_or_else(|| "unknown kernel error".to_string())
        ))
    }
}

fn string_field(body: &Value, names: &[&str]) -> Option<String> {
    names.iter().find_map(|name| {
        body.get(*name)
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(|value| value.trim().to_string())
    })
}

fn internal(message: impl Into<String>) -> RouteError {
    (StatusCode::INTERNAL_SERVER_ERROR, message.into())
}
