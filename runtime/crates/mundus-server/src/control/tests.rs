use super::{authenticated, route_checked, route_for, route_for_operation, Route};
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
