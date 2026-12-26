use super::{authenticated, route_checked, route_for, route_for_operation, Route};
use crate::connectors::ConnectorsOp;
use crate::node_ops::NodeOp;
use hyper::{HeaderMap, Method};

fn headers_with(value: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        hyper::header::AUTHORIZATION,
        value.parse().expect("valid header value"),
    );
    headers
}

#[test]
fn bearer_token_is_required_and_compared_constantly() {
    let token = "a".repeat(64);
    assert!(authenticated(
        &headers_with(&format!("Bearer {token}")),
        &token
    ));
    assert!(!authenticated(&headers_with("Bearer wrong"), &token));
    assert!(
        !authenticated(&headers_with(&token), &token),
        "no Bearer prefix"
    );
    assert!(!authenticated(&HeaderMap::new(), &token), "no header");
}

#[test]
fn routes_enforce_methods_and_known_paths() {
    assert_eq!(route_for(Method::GET, "/v1/health"), Route::Health);
    assert_eq!(
        route_for(Method::POST, "/v1/health"),
        Route::MethodNotAllowed
    );
    assert_eq!(
        route_for(Method::POST, "/v1/sync/pair/connect"),
        Route::PairConnect
    );
    assert_eq!(
        route_for(Method::GET, "/v1/sync/pair/connect"),
        Route::MethodNotAllowed
    );
    assert_eq!(
        route_for(Method::POST, "/v1/admin/shutdown"),
        Route::Shutdown
    );
    assert_eq!(route_for(Method::GET, "/v1/nope"), Route::NotFound);
    assert_eq!(route_for_operation("sync.pair.accept"), Route::PairAccept);
    assert_eq!(route_for_operation("objects.get"), Route::NotFound);
}

/// The remote node-management routes: POST-only, one path per operation, and
/// not reachable through the /v1/rpc operation dispatch.
#[test]
fn node_management_routes_are_post_only_and_path_addressed() {
    for (path, op) in [
        ("/v1/node/sync/start", NodeOp::SyncStart),
        ("/v1/node/sync/stop", NodeOp::SyncStop),
        ("/v1/node/sync/pause", NodeOp::SyncPause),
        ("/v1/node/sync/resume", NodeOp::SyncResume),
        ("/v1/node/policy/get", NodeOp::PolicyGet),
        ("/v1/node/policy/set", NodeOp::PolicySet),
        ("/v1/node/peers", NodeOp::Peers),
        ("/v1/node/revoke", NodeOp::Revoke),
        ("/v1/node/devices/disable", NodeOp::DeviceDisable),
        ("/v1/node/diag/summary", NodeOp::DiagSummary),
        ("/v1/node/diag/storage", NodeOp::DiagStorage),
        ("/v1/node/diag/conflicts", NodeOp::DiagConflicts),
    ] {
        assert_eq!(route_for(Method::POST, path), Route::NodeOp(op), "{path}");
        assert_eq!(
            route_for(Method::GET, path),
            Route::MethodNotAllowed,
            "{path} refuses GET"
        );
    }
    // No /v1/rpc aliases: the operations stay path-addressed only.
    assert_eq!(route_for_operation("sync.node.op"), Route::NotFound);
    assert_eq!(route_for_operation("diag.summary"), Route::NotFound);
}

/// The connector runtime routes: list is GET, install and run are POST, and
/// — like the node-management routes — they stay path-addressed only (no
/// /v1/rpc aliases).
#[test]
fn connector_routes_are_method_checked_and_path_addressed() {
    assert_eq!(
        route_for(Method::GET, "/v1/connectors"),
        Route::Connectors(ConnectorsOp::List)
    );
    assert_eq!(
        route_for(Method::POST, "/v1/connectors"),
        Route::MethodNotAllowed
    );
    assert_eq!(
        route_for(Method::POST, "/v1/connectors/install"),
        Route::Connectors(ConnectorsOp::Install)
    );
    assert_eq!(
        route_for(Method::GET, "/v1/connectors/install"),
        Route::MethodNotAllowed
    );
    assert_eq!(
        route_for(Method::POST, "/v1/connectors/run"),
        Route::Connectors(ConnectorsOp::Run)
    );
    assert_eq!(
        route_for(Method::GET, "/v1/connectors/run"),
        Route::MethodNotAllowed
    );
    assert_eq!(route_for_operation("connectors.run"), Route::NotFound);
    assert_eq!(route_for_operation("connectors.list"), Route::NotFound);
}

/// Regression: `/v1/rpc` dispatch must apply the same method allowlist as
/// path routes — a GET carrying `operation: admin.shutdown` must be refused,
/// not executed.
#[test]
fn rpc_operation_dispatch_enforces_the_same_method_allowlist() {
    let shutdown = route_for_operation("admin.shutdown");
    assert_eq!(shutdown, Route::Shutdown);
    assert_eq!(
        route_checked(&Method::GET, shutdown),
        Route::MethodNotAllowed,
        "GET admin.shutdown over /v1/rpc must be refused"
    );
    assert_eq!(route_checked(&Method::POST, shutdown), Route::Shutdown);

    let health = route_for_operation("health");
    assert_eq!(route_checked(&Method::GET, health), Route::Health);
    assert_eq!(
        route_checked(&Method::POST, health),
        Route::MethodNotAllowed
    );

    // Unknown operations stay 404, not 405.
    assert_eq!(
        route_checked(&Method::GET, route_for_operation("objects.get")),
        Route::NotFound
    );
}
