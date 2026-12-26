//! Loopback-only HTTP control API.
//!
//! Every request requires `Authorization: Bearer <token>` with the token
//! generated at startup and published only in the mode-0600
//! `mundus-server.lock.json`. Non-loopback peers are rejected at accept
//! time, and `--control-addr` refuses non-loopback addresses at parse time.

use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use engine_base::auth;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinSet;

use crate::config::NodeConfig;
use crate::host::MundusCoreHost;
use crate::lock::ServerLockFile;
use crate::node_ops::{self, NodeOp};
use crate::profile::SyncPolicy;

use super::routes;

const MAX_BODY_BYTES: usize = 1024 * 1024;

pub(crate) struct ControlState {
    pub(crate) mundus_core: Arc<MundusCoreHost>,
    /// The node's connector runtime: local install/list/run routes.
    pub(crate) connectors: Arc<crate::connectors::NodeConnectorsRuntime>,
    pub(crate) config: Arc<NodeConfig>,
    pub(crate) device_id: String,
    pub(crate) device_name: String,
    pub(crate) auth_token: String,
    pub(crate) http_port: u16,
    /// The bind the running sync was started with (auto resolved at boot).
    /// `None` until the boot bind is resolved: the desktop profile resolves
    /// it in its background sync task, after the control plane is already up.
    pub(crate) boot_bind: Mutex<Option<kernel::SyncBind>>,
    /// Bind the pairing routes escalate to: all interfaces unless the operator
    /// explicitly pinned `--bind loopback` (single-machine/tests).
    pub(crate) pair_bind: kernel::SyncBind,
    /// The `sync.start` parameter policy of the composing profile (used by
    /// the test-op sync restart).
    pub(crate) sync_policy: SyncPolicy,
    pub(crate) shutdown_tx: watch::Sender<bool>,
    pub(crate) lock: Mutex<ServerLockFile>,
    pub(crate) pending_peer_ticket: Mutex<Option<String>>,
    pub(crate) errors: crate::errors::ErrorLog,
    pub(crate) started: Instant,
    pub(crate) requests: AtomicU64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Health,
    Snapshot,
    Peers,
    NodeStatus,
    /// One of the remote node-management routes ([`crate::node_ops`]).
    NodeOp(NodeOp),
    PairShow,
    PairConnect,
    PairAccept,
    PairDecline,
    PairCancel,
    /// GET `/v1/connectors` — list the connectors installed on this node.
    ConnectorsList,
    /// POST `/v1/connectors/install` — install from a local path (the
    /// human approval act; remote install over P2P is not offered).
    ConnectorsInstall,
    /// POST `/v1/connectors/run` — run an installed connector locally.
    ConnectorsRun,
    Shutdown,
    Metrics,
    TestOps,
    NotFound,
    MethodNotAllowed,
}

pub(crate) async fn serve(
    listener: TcpListener,
    state: Arc<ControlState>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), String> {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(accepted) => accepted,
                    Err(error) => {
                        tracing::warn!(%error, "server control accept failed");
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        continue;
                    }
                };
                if !peer.ip().is_loopback() {
                    tracing::warn!(%peer, "rejected non-loopback server control peer");
                    continue;
                }
                let connection_state = state.clone();
                connections.spawn(async move {
                    let service = service_fn(move |request| {
                        let state = connection_state.clone();
                        async move { Ok::<_, Infallible>(dispatch(request, state).await) }
                    });
                    if let Err(error) = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await
                    {
                        tracing::debug!(%error, "server control connection closed");
                    }
                });
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    connections.abort_all();
    while connections.join_next().await.is_some() {}
    Ok(())
}

async fn dispatch(request: Request<Incoming>, state: Arc<ControlState>) -> Response<Full<Bytes>> {
    state.requests.fetch_add(1, Ordering::Relaxed);
    if !authenticated(request.headers(), &state.auth_token) {
        return json_response(
            StatusCode::UNAUTHORIZED,
            json!({"ok": false, "error": "invalid bearer token"}),
        );
    }
    let (parts, body) = request.into_parts();
    let mut route = route_for(parts.method.clone(), parts.uri.path());
    let body = match Limited::new(body, MAX_BODY_BYTES).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => {
            return json_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!({"ok": false, "error": "request body is too large"}),
            );
        }
    };
    let mut payload = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice::<Value>(&body) {
            Ok(value) => value,
            Err(error) => {
                return json_response(
                    StatusCode::BAD_REQUEST,
                    json!({"ok": false, "error": format!("invalid JSON: {error}")}),
                );
            }
        }
    };
    if parts.uri.path() == "/v1/rpc" {
        let operation = payload
            .get("operation")
            .and_then(Value::as_str)
            .unwrap_or_default();
        route = route_checked(&parts.method, route_for_operation(operation));
        payload = payload.get("params").cloned().unwrap_or_else(|| json!({}));
    }
    match routes::execute(route, &state, &payload).await {
        Ok(data) => json_response(StatusCode::OK, json!({"ok": true, "data": data})),
        Err((status, message)) => json_response(status, json!({"ok": false, "error": message})),
    }
}

fn authenticated(headers: &hyper::HeaderMap, expected: &str) -> bool {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|token| auth::validate_token(token, expected))
}

fn route_for(method: Method, path: &str) -> Route {
    if let Some(op) = node_ops::route_for_path(path) {
        return route_checked(&method, Route::NodeOp(op));
    }
    let operation = match path {
        "/v1/health" => "health",
        "/v1/sync/snapshot" | "/v1/sync.snapshot" => "sync.snapshot",
        "/v1/sync/peers" | "/v1/sync.peers" => "sync.peers",
        "/v1/node/status" | "/v1/sync.node.status" => "sync.node.status",
        "/v1/sync/pair/show" | "/v1/sync.pair.show" => "sync.pair.show",
        "/v1/sync/pair/connect" | "/v1/sync.pair.connect" => "sync.pair.connect",
        "/v1/sync/pair/accept" | "/v1/sync.pair.accept" => "sync.pair.accept",
        "/v1/sync/pair/decline" | "/v1/sync.pair.decline" => "sync.pair.decline",
        "/v1/sync/pair/cancel" | "/v1/sync.pair.cancel" => "sync.pair.cancel",
        "/v1/connectors" | "/v1/connectors.list" => "connectors.list",
        "/v1/connectors/install" | "/v1/connectors.install" => "connectors.install",
        "/v1/connectors/run" | "/v1/connectors.run" => "connectors.run",
        "/v1/admin/shutdown" | "/v1/admin.shutdown" => "admin.shutdown",
        "/v1/diag/metrics" | "/v1/diag.metrics" => "diag.metrics",
        "/v1/test/ops" => "test.ops",
        _ => return Route::NotFound,
    };
    route_checked(&method, route_for_operation(operation))
}

/// The single method allowlist, shared by path routes and `/v1/rpc`
/// operation dispatch so no route is reachable with the wrong method.
fn method_allowed(route: Route, method: &Method) -> bool {
    match route {
        Route::Health | Route::Snapshot | Route::Peers | Route::Metrics | Route::ConnectorsList => {
            method == Method::GET
        }
        Route::PairShow => method == Method::GET || method == Method::POST,
        Route::PairConnect
        | Route::PairAccept
        | Route::PairDecline
        | Route::PairCancel
        | Route::NodeStatus
        | Route::NodeOp(_)
        | Route::ConnectorsInstall
        | Route::ConnectorsRun
        | Route::Shutdown
        | Route::TestOps => method == Method::POST,
        Route::NotFound | Route::MethodNotAllowed => false,
    }
}

fn route_checked(method: &Method, route: Route) -> Route {
    match route {
        Route::NotFound => Route::NotFound,
        Route::MethodNotAllowed => Route::MethodNotAllowed,
        route if method_allowed(route, method) => route,
        _ => Route::MethodNotAllowed,
    }
}

fn route_for_operation(operation: &str) -> Route {
    match operation {
        "health" => Route::Health,
        "sync.snapshot" => Route::Snapshot,
        "sync.peers" => Route::Peers,
        "sync.node.status" => Route::NodeStatus,
        "sync.pair.show" => Route::PairShow,
        "sync.pair.connect" => Route::PairConnect,
        "sync.pair.accept" => Route::PairAccept,
        "sync.pair.decline" => Route::PairDecline,
        "sync.pair.cancel" => Route::PairCancel,
        "connectors.list" => Route::ConnectorsList,
        "connectors.install" => Route::ConnectorsInstall,
        "connectors.run" => Route::ConnectorsRun,
        "admin.shutdown" => Route::Shutdown,
        "diag.metrics" => Route::Metrics,
        "test.ops" => Route::TestOps,
        _ => Route::NotFound,
    }
}

fn json_response(status: StatusCode, value: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .header("cache-control", "no-store")
        .body(Full::new(Bytes::from(value.to_string())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from_static(b"{\"ok\":false}"))))
}

#[cfg(test)]
mod tests;
