//! P2P node management, v1 vertical slice: the `status` operation over the
//! existing sync transport.
//!
//! Wire frames (`mgmt_request` / `mgmt_response`) ride the same addressed
//! peer session as data sync and are only ever sent to a peer that
//! negotiated the `mgmt_v1` capability — old peers drop unknown variants
//! silently, so sending them unnegotiated would be indistinguishable from
//! noise. Authorization is checked on the target: the sender must be an
//! authenticated peer of an admitted registry session that negotiated
//! `mgmt_v1`; pairing alone grants reachability, not authorization.
//!
//! Correlation key is (origin_device_id, request_id). The origin keeps a
//! pending map of oneshot senders bounded by the end-to-end deadline; the
//! target keeps a short-lived response cache so a duplicate request_id is
//! answered from the cache instead of re-executing (the idempotency key
//! future write operations will reuse). Relays never execute operations and
//! v1 has no third-party routing: a target the origin is not paired with
//! fails closed before any frame is sent.
//!
//! Layout: `state.rs` holds the pending map and the idempotency cache,
//! `session.rs` the `SyncSession` request/response machinery.

use serde_json::{json, Value};

use super::*;

mod session;
mod state;

pub(crate) use state::{MgmtPendingMap, MgmtResponseCache};

/// The v1 operation allowlist. Anything else is `unknown_operation`.
pub(crate) const MGMT_OPERATIONS_V1: &[&str] = &["status"];
/// Test-only fault injection: accepted only under `MUNDUS_MGMT_TEST_OPS=1`,
/// never answered — the origin's deadline produces the `timeout` error.
pub(crate) const MGMT_HOLD_OPERATION: &str = "mgmt_hold";
/// End-to-end deadline on the origin; target execution stays well under it.
pub(crate) const MGMT_DEADLINE: Duration = Duration::from_secs(10);
/// Receivers drop frames whose deadline is stale by more than this hint.
pub(crate) const MGMT_STALE_HINT: Duration = Duration::from_secs(60);
/// How long the target remembers an answered request_id for idempotency.
pub(crate) const MGMT_CACHE_TTL: Duration = Duration::from_secs(60);

/// Error codes on the wire and in the control-API envelope.
pub(crate) const MGMT_ERROR_CODES: &[&str] = &[
    "unauthorized",
    "unknown_operation",
    "bad_request",
    "target_error",
    "peer_offline",
    "capability_missing",
    "timeout",
];

/// The origin-side outcome of one management request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MgmtOutcome {
    Ok {
        request_id: String,
        target: String,
        status: MgmtStatusWire,
    },
    Err {
        code: &'static str,
        request_id: Option<String>,
        message: String,
    },
}

impl MgmtOutcome {
    pub(crate) fn err(code: &'static str, request_id: Option<String>, message: String) -> Self {
        Self::Err {
            code,
            request_id,
            message,
        }
    }

    pub(crate) fn from_result(request_id: String, target: &str, result: MgmtResultWire) -> Self {
        if result.ok {
            return match result.status {
                Some(status) => Self::Ok {
                    request_id,
                    target: target.to_string(),
                    status,
                },
                None => Self::err(
                    "target_error",
                    Some(request_id),
                    "target answered ok without a status payload".to_string(),
                ),
            };
        }
        let code = result.error.as_deref().unwrap_or("target_error");
        let code = MGMT_ERROR_CODES
            .iter()
            .copied()
            .find(|known| *known == code)
            .unwrap_or("target_error");
        Self::err(
            code,
            Some(request_id),
            format!("target {target} answered with error '{code}'"),
        )
    }

    /// The kernel-operation envelope: `ok: true` with the status payload, or
    /// `ok: false` with a stable error code the control route maps to HTTP.
    pub(crate) fn into_json(self) -> Value {
        match self {
            Self::Ok {
                request_id,
                target,
                status,
            } => json!({
                "ok": true,
                "request_id": request_id,
                "target": target,
                "status": serde_json::to_value(&status).unwrap_or(Value::Null),
            }),
            Self::Err {
                code,
                request_id,
                message,
            } => json!({
                "ok": false,
                "error": code,
                "message": message,
                "request_id": request_id,
            }),
        }
    }
}

fn mgmt_test_ops_enabled() -> bool {
    std::env::var("MUNDUS_MGMT_TEST_OPS").ok().as_deref() == Some("1")
}

/// The allowlist check shared by the origin (fail fast before sending) and
/// the target (the authoritative execution gate).
pub(crate) fn mgmt_operation_allowed(operation: &str) -> bool {
    MGMT_OPERATIONS_V1.contains(&operation)
        || (mgmt_test_ops_enabled() && operation == MGMT_HOLD_OPERATION)
}

pub(crate) fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Inbound dispatch for management frames, mirroring the task-merge arm.
pub(super) async fn handle_message(
    relay: &SyncSession,
    from_device_id: &str,
    message: LanSyncMessage,
) {
    match message {
        LanSyncMessage::MgmtRequest {
            request_id,
            target_device_id,
            origin_device_id,
            operation,
            deadline_ms,
            ..
        } => {
            relay
                .handle_mgmt_request(
                    from_device_id,
                    request_id,
                    target_device_id,
                    origin_device_id,
                    operation,
                    deadline_ms,
                )
                .await;
        }
        LanSyncMessage::MgmtResponse {
            request_id,
            origin_device_id,
            target_device_id,
            result,
        } => {
            relay
                .handle_mgmt_response(
                    from_device_id,
                    request_id,
                    origin_device_id,
                    target_device_id,
                    result,
                )
                .await;
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "mgmt_tests.rs"]
mod tests;
