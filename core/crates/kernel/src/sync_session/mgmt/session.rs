//! The `SyncSession` machinery of the management protocol: the origin-side
//! request flow with its fail-closed prechecks, and the target-side
//! validate-execute-answer flow.

use std::time::Instant;

use tokio::sync::oneshot;

use super::*;
use crate::sync_server::{load_known_peer_records, load_removed_peer_ids};

impl SyncSession {
    /// Origin side: run one allowlisted management operation against a paired
    /// peer. Every refusal happens before a frame is sent.
    pub(crate) async fn mgmt_request(
        &self,
        target_device_id: &str,
        operation: &str,
    ) -> MgmtOutcome {
        let target = target_device_id.trim();
        if !mgmt_operation_allowed(operation) {
            return MgmtOutcome::err(
                "unknown_operation",
                None,
                format!("operation '{operation}' is not in the v1 allowlist"),
            );
        }
        if target.is_empty() || target == self.config.device_id {
            return MgmtOutcome::err(
                "bad_request",
                None,
                "target device id is empty or the local node".to_string(),
            );
        }
        let Some(session) = self.transport.session() else {
            return MgmtOutcome::err(
                "peer_offline",
                None,
                "management requires an addressed peer transport".to_string(),
            );
        };
        if let Some(outcome) = self.mgmt_target_precheck(target).await {
            return outcome;
        }

        let request_id = generate_id();
        let (reply, rx) = oneshot::channel();
        {
            let mut pending = self.mgmt_pending.lock().await;
            pending.insert(
                request_id.clone(),
                target.to_string(),
                reply,
                Instant::now(),
            );
        }
        let frame = LanSyncMessage::MgmtRequest {
            request_id: request_id.clone(),
            target_device_id: target.to_string(),
            origin_device_id: self.config.device_id.clone(),
            operation: operation.to_string(),
            params: MgmtParamsWire::default(),
            deadline_ms: unix_ms_now() + MGMT_DEADLINE.as_millis() as u64,
        };
        if let Err(error) = session.send_to(target, frame).await {
            self.mgmt_pending.lock().await.remove(&request_id);
            return MgmtOutcome::err(
                "peer_offline",
                Some(request_id),
                format!("send to {target} failed: {error}"),
            );
        }
        match tokio::time::timeout(MGMT_DEADLINE, rx).await {
            Ok(Ok(result)) => MgmtOutcome::from_result(request_id, target, result),
            Ok(Err(_)) => MgmtOutcome::err(
                "timeout",
                Some(request_id),
                "pending entry expired before a response arrived".to_string(),
            ),
            Err(_) => {
                self.mgmt_pending.lock().await.remove(&request_id);
                MgmtOutcome::err(
                    "timeout",
                    Some(request_id),
                    format!("no response from {target} within {MGMT_DEADLINE:?}"),
                )
            }
        }
    }

    /// Origin-side prechecks, in refusal order: an active session must be
    /// authenticated and must have negotiated `mgmt_v1`; without a session
    /// the target must at least be a paired (known, not removed) peer —
    /// otherwise the request fails closed as `peer_offline`, or as
    /// `unauthorized` when we know the device but never paired with it.
    /// Returns the refusal outcome, or `None` when the request may proceed.
    async fn mgmt_target_precheck(&self, target: &str) -> Option<MgmtOutcome> {
        let peer = { self.peers.lock().await.get(target).cloned() };
        if let Some(peer) = peer {
            if !peer.authenticated {
                return Some(MgmtOutcome::err(
                    "unauthorized",
                    None,
                    format!("session with {target} is not authenticated"),
                ));
            }
            let mgmt_negotiated = peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                protocol.capabilities.contains(&ProtocolCapability::MgmtV1)
            });
            if !mgmt_negotiated {
                return Some(MgmtOutcome::err(
                    "capability_missing",
                    None,
                    format!("{target} did not negotiate mgmt_v1"),
                ));
            }
            return None;
        }
        let known = load_known_peer_records(&self.storage)
            .await
            .unwrap_or_default();
        let removed = load_removed_peer_ids(&self.storage)
            .await
            .unwrap_or_default();
        let paired = known.iter().any(|peer| peer.device_id == target)
            && !removed.iter().any(|id| id == target);
        if paired {
            return Some(MgmtOutcome::err(
                "peer_offline",
                None,
                format!("{target} is paired but has no active session"),
            ));
        }
        let known_but_unpaired = {
            let declined = self.declined_pairing.lock().await;
            let pending = self.pending_pairing.lock().await;
            declined.contains_key(target) || pending.contains_key(target)
        };
        if known_but_unpaired {
            return Some(MgmtOutcome::err(
                "unauthorized",
                None,
                format!("{target} is not a paired node"),
            ));
        }
        Some(MgmtOutcome::err(
            "peer_offline",
            None,
            format!("unknown target {target}; no route exists"),
        ))
    }

    /// Target side: validate, execute and answer one management request.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn handle_mgmt_request(
        &self,
        from_device_id: &str,
        request_id: String,
        target_device_id: String,
        origin_device_id: String,
        operation: String,
        deadline_ms: u64,
    ) {
        eprintln!("{TAG} mgmt request from {from_device_id} op={operation} id={request_id}");
        // The frame must be addressed to us and its claimed origin must match
        // the transport-authenticated sender — a forged origin id is refused.
        if target_device_id != self.config.device_id || origin_device_id != from_device_id {
            self.send_mgmt_error(
                from_device_id,
                &request_id,
                "bad_request",
                "target or origin device id does not match the authenticated sender",
            )
            .await;
            return;
        }
        if unix_ms_now() > deadline_ms.saturating_add(MGMT_STALE_HINT.as_millis() as u64) {
            eprintln!("{TAG} dropping stale mgmt request {request_id} from {from_device_id}");
            return;
        }
        let authorized = {
            let peers = self.peers.lock().await;
            peers.get(from_device_id).is_some_and(|peer| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol.capabilities.contains(&ProtocolCapability::MgmtV1)
                    })
            })
        };
        if !authorized {
            self.send_mgmt_error(
                from_device_id,
                &request_id,
                "unauthorized",
                "sender is not an authenticated mgmt_v1 peer",
            )
            .await;
            return;
        }
        {
            let mut cache = self.mgmt_cache.lock().await;
            if let Some(cached) = cache.get(from_device_id, &request_id, Instant::now()) {
                drop(cache);
                self.send_mgmt_result(from_device_id, &request_id, cached)
                    .await;
                return;
            }
        }
        if !mgmt_operation_allowed(&operation) {
            self.send_mgmt_error(
                from_device_id,
                &request_id,
                "unknown_operation",
                &format!("operation '{operation}' is not in the v1 allowlist"),
            )
            .await;
            return;
        }
        if operation == MGMT_HOLD_OPERATION {
            // Test-only fault injection: never answer. The origin's deadline
            // produces the timeout error and its pending entry expires.
            eprintln!("{TAG} holding mgmt request {request_id} past the deadline (test op)");
            return;
        }
        let result = MgmtResultWire {
            ok: true,
            status: Some(self.local_mgmt_status().await),
            error: None,
        };
        {
            let mut cache = self.mgmt_cache.lock().await;
            cache.insert(from_device_id, &request_id, result.clone(), Instant::now());
        }
        self.send_mgmt_result(from_device_id, &request_id, result)
            .await;
    }

    /// Origin side: complete the pending oneshot for a correlated response.
    pub(super) async fn handle_mgmt_response(
        &self,
        from_device_id: &str,
        request_id: String,
        origin_device_id: String,
        target_device_id: String,
        result: MgmtResultWire,
    ) {
        if origin_device_id != self.config.device_id || target_device_id != from_device_id {
            eprintln!("{TAG} dropping mgmt response {request_id}: correlation ids do not match");
            return;
        }
        let pending = { self.mgmt_pending.lock().await.remove(&request_id) };
        match pending {
            Some(pending) if pending.target == from_device_id => {
                let _ = pending.reply.send(result);
            }
            _ => eprintln!(
                "{TAG} dropping mgmt response {request_id} from {from_device_id}: not pending"
            ),
        }
    }

    /// A disconnected peer fails its in-flight requests with `peer_offline`
    /// instead of letting them run to the deadline.
    pub(crate) async fn fail_mgmt_pending_for(&self, device_id: &str) {
        let failed = { self.mgmt_pending.lock().await.fail_target(device_id) };
        if failed > 0 {
            eprintln!(
                "{TAG} failing {failed} pending mgmt request(s) for disconnected {device_id}"
            );
        }
    }

    async fn local_mgmt_status(&self) -> MgmtStatusWire {
        let peers = {
            let peers = self.peers.lock().await;
            peers
                .iter()
                .filter(|(_, peer)| peer.authenticated)
                .map(|(device_id, _)| device_id.clone())
                .collect()
        };
        MgmtStatusWire {
            device_id: self.config.device_id.clone(),
            device_name: self.config.device_name.clone(),
            running: true,
            peers,
        }
    }

    async fn send_mgmt_error(&self, target: &str, request_id: &str, code: &str, message: &str) {
        eprintln!("{TAG} mgmt request {request_id} from {target} refused: {code} ({message})");
        self.send_mgmt_result(
            target,
            request_id,
            MgmtResultWire {
                ok: false,
                status: None,
                error: Some(code.to_string()),
            },
        )
        .await;
    }

    async fn send_mgmt_result(&self, target: &str, request_id: &str, result: MgmtResultWire) {
        let Some(session) = self.transport.session() else {
            return;
        };
        let frame = LanSyncMessage::MgmtResponse {
            request_id: request_id.to_string(),
            origin_device_id: target.to_string(),
            target_device_id: self.config.device_id.clone(),
            result,
        };
        if let Err(error) = session.send_to(target, frame).await {
            eprintln!("{TAG} failed to send mgmt response {request_id} to {target}: {error}");
        }
    }
}
