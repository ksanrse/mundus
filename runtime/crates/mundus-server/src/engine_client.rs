//! Desktop Engine HTTP RPC adapter and target auto-detection re-exports.
//!
//! Translates the server's loopback control routes into Desktop Engine
//! `POST /v1/rpc` calls with identical response envelopes.

use std::path::Path;

use engine_base::brand::CLIENT_CLASS_HEADER;
use engine_base::lock_file::EngineLockFile;
use engine_base::protocol_version::API_VERSION;
use serde_json::{json, Map, Value};

use crate::client::send_http_request;

mod resolve;
pub(crate) use resolve::{resolve_target, LocalTarget, TargetResolution};

const CLIENT_PID_HEADER: &str = "x-kosmos-client-pid";
const API_VERSION_HEADER: &str = "x-kosmos-api-version";
const CLIENT_CLASS_VALUE: &str = "mundus-cli";
const DEVICE_ID_FILE_NAME: &str = "mundus-device-id.txt";

pub(crate) fn build_engine_http_request(
    method: &str,
    path: &str,
    auth_token: &str,
    client_pid: u32,
    body: Option<&Value>,
) -> String {
    let payload = body.map(Value::to_string).unwrap_or_default();
    format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {auth_token}\r\n\
         {CLIENT_PID_HEADER}: {client_pid}\r\n{API_VERSION_HEADER}: {API_VERSION}\r\n\
         {CLIENT_CLASS_HEADER}: {CLIENT_CLASS_VALUE}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\
         \r\n{payload}",
        payload.len()
    )
}

pub(crate) fn build_rpc_body(operation: &str, params: &Value) -> Value {
    let mut map = params.as_object().cloned().unwrap_or_default();
    map.insert(
        "operation".to_string(),
        Value::String(operation.to_string()),
    );
    Value::Object(map)
}

pub(crate) async fn engine_get(
    lock: &EngineLockFile,
    data_dir: &Path,
    path: &str,
) -> Result<Value, String> {
    match path {
        "/v1/health" => {
            let req = build_engine_http_request(
                "GET",
                "/v1/health",
                &lock.auth_token,
                std::process::id(),
                None,
            );
            let (status, value) = send_http_request(lock.http_port, &req).await?;
            check_engine_http_status(status, &value)?;
            Ok(json!({
                "status": "ok",
                "ready": true,
                "pid": lock.pid,
                "device_id": read_device_id(data_dir),
                "transport": "iroh",
                "http_port": lock.http_port,
                "last_error": null,
            }))
        }
        "/v1/sync/snapshot" => engine_rpc(lock, "sync.snapshot", &json!({})).await,
        "/v1/sync/peers" => engine_rpc(lock, "sync.peers", &json!({})).await,
        "/v1/sync/policy/get" => engine_rpc(lock, "sync.policy.get", &json!({})).await,
        other => Err(format!("unsupported GET path for desktop engine: {other}")),
    }
}

pub(crate) async fn engine_post(
    lock: &EngineLockFile,
    path: &str,
    body: &Value,
) -> Result<Value, String> {
    match path {
        "/v1/sync/pair/connect" => {
            let code = body
                .get("pairing_code")
                .and_then(Value::as_str)
                .ok_or_else(|| "pairing_code is required".to_string())?;
            engine_rpc(
                lock,
                "sync.pair.connect",
                &json!({ "pairing_code": code, "bind": "all_interfaces" }),
            )
            .await
        }
        "/v1/sync/pair/show" => {
            let res =
                engine_rpc(lock, "sync.pair.show", &json!({ "bind": "all_interfaces" })).await?;
            if let Some(ticket) = res.as_str() {
                Ok(json!({ "transport": "iroh", "pairing_ticket": ticket }))
            } else {
                Ok(res)
            }
        }
        "/v1/sync/pair/accept" => engine_rpc(lock, "sync.pair.accept", body).await,
        "/v1/sync/policy/get" => engine_rpc(lock, "sync.policy.get", &json!({})).await,
        "/v1/sync/policy/set" => engine_rpc(lock, "sync.policy.set", body).await,
        "/v1/devices/disable" => {
            let id = body
                .get("device_id")
                .or_else(|| body.get("target_device_id"))
                .cloned()
                .unwrap_or(Value::Null);
            engine_rpc(lock, "devices.disable", &json!({ "target_device_id": id })).await
        }
        "/v1/admin/shutdown" => Err(
            "mundus-server is not running (desktop mundus-engine is active — \
             stop it from the Mundus desktop app or tray)"
                .to_string(),
        ),
        other => Err(format!("unsupported POST path for desktop engine: {other}")),
    }
}

pub(crate) async fn engine_post_raw(
    lock: &EngineLockFile,
    path: &str,
    body: &Value,
) -> Result<(u16, Value), String> {
    if path == "/v1/node/status" {
        let result = engine_rpc(lock, "sync.node.status", body).await?;
        return Ok(adapt_node_status_envelope(result));
    }
    let Some(wire_op) = node_op_wire_name(path) else {
        return Err(format!("unsupported node route for desktop engine: {path}"));
    };
    let node = body
        .get("node")
        .and_then(Value::as_str)
        .ok_or_else(|| "node device id is required".to_string())?;
    let mut params = Map::new();
    if let Some(obj) = body.as_object() {
        for (k, v) in obj {
            if k != "node" {
                params.insert(k.clone(), v.clone());
            }
        }
    }
    let result = engine_rpc(
        lock,
        "sync.node.op",
        &json!({ "node": node, "op": wire_op, "params": Value::Object(params) }),
    )
    .await?;
    Ok(adapt_node_op_envelope(result))
}

async fn engine_rpc(
    lock: &EngineLockFile,
    operation: &str,
    params: &Value,
) -> Result<Value, String> {
    let body = build_rpc_body(operation, params);
    let req = build_engine_http_request(
        "POST",
        "/v1/rpc",
        &lock.auth_token,
        std::process::id(),
        Some(&body),
    );
    let (status, value) = send_http_request(lock.http_port, &req).await?;
    check_engine_http_status(status, &value)?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(value.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("engine RPC operation failed")
            .to_string())
    }
}

fn check_engine_http_status(status: u16, value: &Value) -> Result<(), String> {
    if status == 401 {
        return Err(
            "desktop engine rejected the bearer token (stale engine.lock.json?)".to_string(),
        );
    }
    if status / 100 != 2 {
        let msg = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown engine API error");
        return Err(format!("desktop engine returned HTTP {status}: {msg}"));
    }
    Ok(())
}

pub(crate) fn node_op_wire_name(path: &str) -> Option<&'static str> {
    match path {
        "/v1/node/sync/start" => Some("sync.start"),
        "/v1/node/sync/stop" => Some("sync.stop"),
        "/v1/node/sync/pause" => Some("sync.pause"),
        "/v1/node/sync/resume" => Some("sync.resume"),
        "/v1/node/policy/get" => Some("sync.policy.get"),
        "/v1/node/policy/set" => Some("sync.policy.set"),
        "/v1/node/peers" => Some("sync.peers"),
        "/v1/node/revoke" => Some("sync.pair.decline"),
        "/v1/node/devices/disable" => Some("devices.disable"),
        "/v1/node/diag/summary" => Some("diag.summary"),
        "/v1/node/diag/storage" => Some("diag.storage"),
        "/v1/node/diag/conflicts" => Some("diag.conflicts"),
        _ => None,
    }
}

pub(crate) fn adapt_node_status_envelope(result: Value) -> (u16, Value) {
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        (200, json!({ "ok": true, "data": result }))
    } else {
        mgmt_error_envelope(&result)
    }
}

pub(crate) fn adapt_node_op_envelope(result: Value) -> (u16, Value) {
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        let payload = result.get("payload").cloned().unwrap_or(result);
        (200, json!({ "ok": true, "data": payload }))
    } else {
        mgmt_error_envelope(&result)
    }
}

fn mgmt_error_envelope(result: &Value) -> (u16, Value) {
    let code = result
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("target_error");
    let message = result
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or(code);
    let status = match code {
        "unauthorized" => 403,
        "unknown_operation" | "bad_request" => 400,
        "target_error" | "capability_missing" => 502,
        "peer_offline" | "timeout" => 504,
        _ => 500,
    };
    (
        status,
        json!({ "ok": false, "error": format!("{code}: {message}") }),
    )
}

fn read_device_id(data_dir: &Path) -> Option<String> {
    std::fs::read_to_string(data_dir.join(DEVICE_ID_FILE_NAME))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests;
