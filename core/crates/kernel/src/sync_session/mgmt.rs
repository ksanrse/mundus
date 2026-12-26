//! P2P node management over the existing sync transport.
//!
//! Wire frames (`mgmt_request` / `mgmt_response`) ride the same addressed
//! peer session as data sync and are only ever sent to a peer that
//! negotiated the `mgmt_v1` capability — old peers drop unknown variants
//! silently, so sending them unnegotiated would be indistinguishable from
//! noise. Authorization is checked on the target: the sender must be an
//! authenticated peer of an admitted registry session that negotiated
//! `mgmt_v1`; pairing alone grants reachability, not authorization.
//!
//! The operation allowlist (`ops.rs`) covers six remote-management families:
//! node state (`status`), sync control (`sync.start`/`sync.stop` for full
//! lifecycle, `sync.pause`/`sync.resume` for data-plane pause with the
//! management channel preserved), sync policy (`sync.policy.get`/
//! `sync.policy.set`), device management and revocation (`sync.peers`,
//! `sync.pair.decline`, `devices.disable`), diagnostics (`diag.summary`,
//! `diag.storage`, `diag.conflicts`), and connector execution
//! (`connectors.run` — run-by-id-and-version of a package already installed
//! on the target; no code bytes cross the channel). Every operation except `status` and the
//! pause flag ops wraps an existing kernel handler through the executor
//! bridge the service layer wires onto the session; `status` is answered
//! from the session's own peer table.
//!
//! Correlation key is (origin_device_id, request_id). The origin keeps a
//! pending map of oneshot senders bounded by the end-to-end deadline; the
//! target keeps a short-lived response cache so a duplicate request_id is
//! answered from the cache instead of re-executing (the idempotency key write
//! operations reuse). Relays never execute operations and there is no
//! third-party routing: a target the origin is not paired with fails closed
//! before any frame is sent.
//!
//! Layout: `ops.rs` holds the allowlist, the parameter matrix and the
//! executor bridge type, `session.rs` the origin-side request flow,
//! `target.rs` the target-side validate-execute-answer flow, `state.rs` the
//! pending map and the idempotency cache.

use serde_json::{json, Value};

use super::*;

mod ops;
mod session;
mod state;
mod target;

pub(crate) use ops::{
    mgmt_operation_allowed, validate_mgmt_params, MgmtExecutorCallback, MGMT_HOLD_OPERATION,
};
pub(crate) use state::{MgmtPendingMap, MgmtResponseCache};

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
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MgmtOutcome {
    Ok {
        request_id: String,
        target: String,
        result: MgmtResultWire,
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
            return Self::Ok {
                request_id,
                target: target.to_string(),
                result,
            };
        }
        let code = result.error.as_deref().unwrap_or("target_error");
        let code = MGMT_ERROR_CODES
            .iter()
            .copied()
            .find(|known| *known == code)
            .unwrap_or("target_error");
        let detail = result
            .message
            .as_deref()
            .map(|message| format!("target {target} answered with error '{code}': {message}"))
            .unwrap_or_else(|| format!("target {target} answered with error '{code}'"));
        Self::err(code, Some(request_id), detail)
    }

    /// The kernel-operation envelope: `ok: true` with the result payloads, or
    /// `ok: false` with a stable error code the control route maps to HTTP.
    pub(crate) fn into_json(self) -> Value {
        match self {
            Self::Ok {
                request_id,
                target,
                result,
            } => {
                let mut envelope = serde_json::Map::new();
                envelope.insert("ok".to_string(), Value::Bool(true));
                envelope.insert("request_id".to_string(), Value::String(request_id));
                envelope.insert("target".to_string(), Value::String(target));
                if let Some(status) = result.status {
                    envelope.insert(
                        "status".to_string(),
                        serde_json::to_value(status).unwrap_or(Value::Null),
                    );
                }
                if let Some(payload) = result.payload {
                    envelope.insert("payload".to_string(), payload);
                }
                Value::Object(envelope)
            }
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
            params,
            deadline_ms,
        } => {
            relay
                .handle_mgmt_request(
                    from_device_id,
                    request_id,
                    target_device_id,
                    origin_device_id,
                    operation,
                    params,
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

#[cfg(test)]
#[path = "mgmt_import_tests.rs"]
mod import_tests;

#[cfg(test)]
#[path = "mgmt_target_tests.rs"]
mod target_tests;
