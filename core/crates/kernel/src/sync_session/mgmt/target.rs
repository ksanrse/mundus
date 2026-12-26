//! The target-side `SyncSession` machinery of the management protocol: the
//! validate-execute-answer flow for inbound requests. The origin-side flow
//! lives in `session.rs`.
//!
//! Execution model per operation family:
//! - `status` is answered inline from the session's own peer table.
//! - `sync.pause` / `sync.resume` flip the session's data-plane pause flag
//!   inline — the transport, peer session and management channel stay alive,
//!   so these answer after executing, unlike the lifecycle ops below.
//! - `sync.start` / `sync.stop` tear down the very transport the request
//!   arrived on, so they are acknowledged first (`{"accepted": true}`) and
//!   then executed on a detached task — running them inline would make
//!   `stop()` join the task that is executing it.
//! - every other operation runs the wrapped kernel handler inline through the
//!   executor bridge the service layer wired, and answers with the handler's
//!   output as the response payload.

use std::time::Instant;

use super::*;

impl SyncSession {
    /// Target side: validate, execute and answer one management request.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn handle_mgmt_request(
        &self,
        from_device_id: &str,
        request_id: String,
        target_device_id: String,
        origin_device_id: String,
        operation: String,
        params: MgmtParamsWire,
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
                &format!("operation '{operation}' is not in the management allowlist"),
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
        if let Err(message) = validate_mgmt_params(&operation, &params) {
            self.send_mgmt_error(from_device_id, &request_id, "bad_request", &message)
                .await;
            return;
        }
        match operation.as_str() {
            "status" => {
                let result = MgmtResultWire {
                    ok: true,
                    status: Some(self.local_mgmt_status().await),
                    payload: None,
                    error: None,
                    message: None,
                };
                self.cache_and_send_mgmt_result(from_device_id, &request_id, result)
                    .await;
            }
            "sync.pause" => {
                // Freeze the data plane; the transport, peer session and
                // management channel stay alive, so this answers after
                // executing rather than acknowledging first.
                self.set_data_plane_paused(true);
                let result = MgmtResultWire {
                    ok: true,
                    status: None,
                    payload: Some(json!({ "paused": true })),
                    error: None,
                    message: None,
                };
                self.cache_and_send_mgmt_result(from_device_id, &request_id, result)
                    .await;
            }
            "sync.resume" => {
                // Unfreeze, then advertise the local version vector so every
                // peer pushes what this node missed while paused — the
                // protocol's standard pull catches the data plane up.
                self.set_data_plane_paused(false);
                self.send_local_version_vector().await;
                let result = MgmtResultWire {
                    ok: true,
                    status: None,
                    payload: Some(json!({ "resumed": true })),
                    error: None,
                    message: None,
                };
                self.cache_and_send_mgmt_result(from_device_id, &request_id, result)
                    .await;
            }
            "sync.start" | "sync.stop" => {
                // Acknowledge before executing: the operation tears down the
                // transport this response would travel on, and running it
                // inline would make `stop()` join the executing task itself.
                let result = MgmtResultWire {
                    ok: true,
                    status: None,
                    payload: Some(json!({ "accepted": true })),
                    error: None,
                    message: None,
                };
                self.cache_and_send_mgmt_result(from_device_id, &request_id, result)
                    .await;
                self.spawn_mgmt_execution(operation, params).await;
            }
            _ => {
                let executor = { self.mgmt_executor.lock().await.clone() };
                let Some(executor) = executor else {
                    self.send_mgmt_error(
                        from_device_id,
                        &request_id,
                        "target_error",
                        "management executor is not wired on this node",
                    )
                    .await;
                    return;
                };
                match executor(operation.clone(), params).await {
                    Ok(payload) => {
                        let result = MgmtResultWire {
                            ok: true,
                            status: None,
                            payload: Some(payload),
                            error: None,
                            message: None,
                        };
                        self.cache_and_send_mgmt_result(from_device_id, &request_id, result)
                            .await;
                    }
                    Err(message) => {
                        self.send_mgmt_error(from_device_id, &request_id, "target_error", &message)
                            .await;
                    }
                }
            }
        }
    }

    /// Run a lifecycle operation (`sync.start`/`sync.stop`) on a detached
    /// task after its acknowledgement was sent. The task is deliberately not
    /// tracked in `self.tasks`: tracked tasks are aborted and joined by
    /// `stop()`, which is exactly what these operations invoke.
    async fn spawn_mgmt_execution(&self, operation: String, params: MgmtParamsWire) {
        let executor = { self.mgmt_executor.lock().await.clone() };
        let Some(executor) = executor else {
            eprintln!("{TAG} mgmt op {operation} acknowledged but no executor is wired");
            return;
        };
        crate::task_set::spawn(async move {
            eprintln!("{TAG} executing acknowledged mgmt op {operation}");
            if let Err(error) = executor(operation.clone(), params).await {
                eprintln!("{TAG} mgmt op {operation} failed after acknowledgement: {error}");
            }
        });
    }

    async fn cache_and_send_mgmt_result(
        &self,
        target: &str,
        request_id: &str,
        result: MgmtResultWire,
    ) {
        {
            let mut cache = self.mgmt_cache.lock().await;
            cache.insert(target, request_id, result.clone(), Instant::now());
        }
        self.send_mgmt_result(target, request_id, result).await;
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
            paused: self.data_plane_paused(),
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
                payload: None,
                error: Some(code.to_string()),
                // The refusal detail rides along so the origin can surface
                // why (unknown connector id, version mismatch, integrity
                // failure) instead of a bare error code.
                message: Some(message.to_string()),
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
