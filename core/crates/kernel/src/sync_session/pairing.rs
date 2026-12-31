use super::{
    OutgoingPairing, PendingPairingRequest, SyncSession, PAIRING_DECISION_TIMEOUT,
    PAIRING_DECLINE_SUPPRESS, TAG,
};
use crate::sync_server::PeerEntry;
use ::domain::sync_contracts::wire::LanSyncMessage;
use std::time::{Duration, Instant};
// SyncSession pairing consent: unknown endpoints park their Hello
// here until a human presses «Принять»/«Отклонить», and the initiator's own
// attempt resolves through `outgoing_pairing` in the snapshot.
impl SyncSession {
    /// Record the ticket endpoint before dialing so only its `PairingAccepted`
    /// can complete this attempt.
    pub async fn begin_outgoing_pairing(&self, endpoint: String, ticket: String) {
        *self.outgoing_pairing.lock().await = Some(OutgoingPairing {
            endpoint,
            ticket,
            started_at: Instant::now(),
            declined: false,
            accepted: false,
        });
        self.notify_pairing_changed().await;
    }

    /// A start that is a pairing intent (`pairing_connect` with a ticket)
    /// records the outgoing attempt before the transport starts dialing.
    pub async fn begin_pairing_from_ticket(
        &self,
        pairing_connect: bool,
        endpoint: Option<String>,
        ticket: Option<&str>,
    ) {
        if let (true, Some(endpoint), Some(ticket)) = (pairing_connect, endpoint, ticket) {
            self.begin_outgoing_pairing(endpoint, ticket.to_string())
                .await;
        }
    }

    /// The responder accepted the pairing request on the endpoint we dialed.
    pub(super) async fn mark_outgoing_accepted(&self, transport_public_key: &str) {
        let mut guard = self.outgoing_pairing.lock().await;
        match guard.as_mut() {
            Some(o) if o.endpoint == transport_public_key && !o.accepted => {
                o.accepted = true;
                let ticket = o.ticket.clone();
                drop(guard);
                // A pairing accepted by the peer is a trusted dial target for
                // every later boot, whether or not the peer gossips a signed
                // mesh ticket (pre-0.12.4 peers never do).
                self.remember_peer_dial_ticket(&ticket).await;
                self.notify_pairing_changed().await;
            }
            _ => {}
        }
    }

    /// The responder declined: roll back the trust we pre-granted when the
    /// code was entered (in-memory peer state, the persisted endpoint key,
    /// the peer record — none of it outlives a «Отклонить»), then close the
    /// connection and stop the dial loop from resurrecting it.
    pub(super) async fn handle_pairing_rejected(&self, responder_device_id: &str, endpoint: &str) {
        if let Some(outgoing) = self.outgoing_pairing.lock().await.as_mut() {
            outgoing.declined = true;
        }
        if let Some(registry) = &self.registry {
            registry.disconnect_peer(responder_device_id).await;
        }
        self.peers.lock().await.remove(responder_device_id);
        self.pending_responder_hellos.lock().await.remove(endpoint);
        self.transport_keys.lock().await.remove(responder_device_id);
        self.forget_peer_dial_ticket_for_endpoint(endpoint).await;
        let mut keys = match crate::sync_server::load_peer_transport_keys(&self.storage).await {
            Ok(keys) => keys,
            Err(error) => {
                eprintln!("[SyncSession] failed to load pairing keys: {error}");
                return;
            }
        };
        if keys.remove(responder_device_id).is_some() {
            if let Err(error) =
                crate::sync_server::save_peer_transport_keys(&self.storage, &keys).await
            {
                eprintln!("[SyncSession] failed to persist pairing keys: {error}");
                return;
            }
        }
        if let Err(error) =
            crate::sync_server::remove_peer_record(&self.storage, responder_device_id).await
        {
            eprintln!("[SyncSession] failed to remove rejected peer: {error}");
            return;
        }
        if let Some(session) = self.transport.session() {
            let _ = session.disconnect_transport_peer(endpoint);
        }
        if let Some(handler) = self.on_peer_disconnect.lock().await.as_ref() {
            handler(
                responder_device_id.to_string(),
                self.peers.lock().await.len(),
            );
        }
        self.notify_pairing_changed().await;
    }

    /// Park an unknown endpoint's Hello for explicit consent. A device id
    /// declined recently is dropped silently so a retrying old-version peer
    /// cannot resurrect the prompt on every backoff tick.
    pub(super) async fn record_pairing_request(
        &self,
        from_device_id: String,
        transport_public_key: String,
        hello: LanSyncMessage,
    ) {
        {
            let mut declined = self.declined_pairing.lock().await;
            match declined.get(&from_device_id) {
                Some(since) if since.elapsed() < PAIRING_DECLINE_SUPPRESS => {
                    eprintln!("{TAG} dropping Hello from {from_device_id}: pairing was declined");
                    return;
                }
                Some(_) => {
                    declined.remove(&from_device_id);
                }
                None => {}
            }
        }
        let LanSyncMessage::Hello {
            device_name,
            platform,
            app_version,
            ..
        } = &hello
        else {
            return;
        };
        eprintln!("{TAG} pairing request from {from_device_id} ({device_name})");
        self.pending_pairing.lock().await.insert(
            from_device_id,
            PendingPairingRequest {
                device_name: device_name.clone(),
                platform: platform.clone(),
                app_version: app_version.clone(),
                transport_public_key,
                hello,
            },
        );
        self.notify_pairing_changed().await;
    }

    /// Bind an endpoint for control traffic, validate its Hello, and persist
    /// enrollment before promoting the transport to data-ready.
    pub(super) async fn admit_transport_hello(
        &self,
        from_device_id: String,
        transport_public_key: String,
        msg: LanSyncMessage,
        send_pairing_accepted: bool,
    ) -> Result<(), String> {
        let session = self
            .transport
            .session()
            .ok_or_else(|| "Iroh peer session is required for pairing admission".to_owned())?;
        session.bind_peer_for_control(&from_device_id, &transport_public_key)?;
        let stale_endpoint = {
            let mut keys = self.transport_keys.lock().await;
            keys.insert(from_device_id.clone(), transport_public_key.clone())
                .filter(|previous| previous != &transport_public_key)
        };
        if let Some(stale) = stale_endpoint {
            // The device was re-paired with a new endpoint key: its trusted
            // dial ticket for the old endpoint must not keep dialing it.
            self.forget_peer_dial_ticket_for_endpoint(&stale).await;
        }
        // Authenticate the Hello and update in-memory peer state, but hold the
        // initial sync vector until the identity is durable below. The
        // connection key travels with the Hello so the negotiation can be
        // authenticated by the pairing binding established right above.
        self.handle_message(
            from_device_id.clone(),
            msg,
            Some(transport_public_key.clone()),
            true,
        )
        .await;
        if self.is_authenticated_peer(&from_device_id).await {
            let revoked_peer_control_only = match self
                .is_pinned_revoked_peer(&from_device_id, &transport_public_key)
                .await
            {
                Ok(revoked) => revoked,
                Err(error) => {
                    self.rollback_transport_admission(&from_device_id, &transport_public_key)
                        .await;
                    return Err(format!("failed to verify registry admission: {error}"));
                }
            };
            if !revoked_peer_control_only {
                if let Err(error) = self
                    .storage
                    .enroll_paired_device(
                        &self.config.device_id,
                        &from_device_id,
                        &transport_public_key,
                    )
                    .await
                {
                    self.rollback_transport_admission(&from_device_id, &transport_public_key)
                        .await;
                    return Err(format!("failed to persist pairing identity: {error}"));
                }
            }
            if send_pairing_accepted {
                let send_result = session
                    .send_to_transport_peer(
                        &transport_public_key,
                        LanSyncMessage::PairingAccepted {
                            device_id: self.config.device_id.clone(),
                        },
                    )
                    .await;
                let failure = match send_result {
                    Ok(crate::sync_transport::AddressedSendOutcome::Sent) => None,
                    Ok(crate::sync_transport::AddressedSendOutcome::PeerOffline) => {
                        Some("transport peer is offline".to_owned())
                    }
                    Err(error) => Some(error),
                };
                if let Some(error) = failure {
                    self.rollback_failed_link(&from_device_id, &transport_public_key)
                        .await;
                    return Err(format!("failed to send pairing acceptance: {error}"));
                }
            }
            if let Err(error) = self
                .start_registry_exchange(&from_device_id, &transport_public_key)
                .await
            {
                self.rollback_failed_link(&from_device_id, &transport_public_key)
                    .await;
                return Err(format!("failed to start registry exchange: {error}"));
            }
            Ok(())
        } else {
            self.rollback_transport_admission(&from_device_id, &transport_public_key)
                .await;
            Err(format!(
                "pairing handshake with {from_device_id} did not authenticate"
            ))
        }
    }

    pub(super) async fn is_pinned_revoked_peer(
        &self,
        peer_device_id: &str,
        transport_public_key: &str,
    ) -> Result<bool, String> {
        if self
            .storage
            .registry_device_is_enabled(peer_device_id)
            .await?
            != Some(false)
        {
            return Ok(false);
        }
        let authorized_key = self
            .storage
            .authorized_transport_public_key(peer_device_id)
            .await?;
        if authorized_key.as_deref() == Some(transport_public_key) {
            return Ok(true);
        }
        let paired_keys = crate::sync_server::load_peer_transport_keys(&self.storage).await?;
        Ok(paired_keys
            .get(peer_device_id)
            .is_some_and(|key| key == transport_public_key))
    }

    pub(super) async fn rollback_transport_admission(&self, device_id: &str, endpoint: &str) {
        self.rollback_admission(device_id, endpoint, false).await;
    }

    /// A rollback because the link failed: the peer stays free to redial.
    async fn rollback_failed_link(&self, device_id: &str, endpoint: &str) {
        self.rollback_admission(device_id, endpoint, true).await;
    }

    async fn rollback_admission(&self, device_id: &str, endpoint: &str, redial: bool) {
        if let Some(registry) = &self.registry {
            registry.disconnect_peer(device_id).await;
        }
        self.peers.lock().await.remove(device_id);
        self.transport_keys.lock().await.remove(device_id);
        if let Some(session) = self.transport.session() {
            // Unbinding first would leave the drop without a device to report.
            let _ = if redial {
                session.drop_transport_peer(endpoint)
            } else {
                session.disconnect_transport_peer(endpoint)
            };
            let _ = session.unbind_peer(device_id);
        }
        if let Err(error) = crate::sync_server::remove_peer_record(&self.storage, device_id).await {
            eprintln!("[SyncSession] failed to roll back peer record: {error}");
        }
        if let Some(handler) = self.on_peer_disconnect.lock().await.as_ref() {
            handler(device_id.to_string(), self.peers.lock().await.len());
        }
    }

    /// Consent requests currently awaiting a human decision — shown in the
    /// snapshot so the Manager can render «Принять / Отклонить».
    pub async fn pending_pairing_requests(&self) -> Vec<PeerEntry> {
        self.pending_pairing
            .lock()
            .await
            .iter()
            .map(|(device_id, request)| PeerEntry {
                device_id: device_id.clone(),
                device_name: request.device_name.clone(),
                platform: request.platform.clone(),
                app_version: request.app_version.clone(),
            })
            .collect()
    }

    /// Outbound pairing attempt for the snapshot: `pending` while waiting on
    /// the other side's human, `declined` on an explicit `PairingRejected`,
    /// `connected` once the ticketed endpoint explicitly accepts.
    pub async fn outgoing_pairing_status(&self) -> Option<serde_json::Value> {
        let outgoing = self.outgoing_pairing.lock().await.clone()?;
        let endpoint = outgoing.endpoint.clone();
        let connected = self.authenticated_peer_for_transport_key(&endpoint).await;
        let status = if outgoing.accepted {
            "connected"
        } else if outgoing.declined {
            "declined"
        } else {
            "pending"
        };
        Some(serde_json::json!({
            "status": status,
            "endpoint": endpoint,
            "device_id": connected.as_ref().map(|peer| peer.device_id.clone()),
            "device_name": connected.map(|peer| peer.device_name),
            "expires_in_ms": PAIRING_DECISION_TIMEOUT
                .checked_sub(outgoing.started_at.elapsed())
                .unwrap_or_default()
                .as_millis() as u64,
        }))
    }

    /// «Принять»: replay the parked Hello through the normal handshake and
    /// persist the pairing exactly like a live accept.
    pub async fn accept_pairing(&self, device_id: &str) -> Result<PeerEntry, String> {
        let request = self
            .pending_pairing
            .lock()
            .await
            .remove(device_id)
            .ok_or_else(|| format!("no pending pairing request for {device_id}"))?;
        // Saying «Принять» to a previously removed device is explicit
        // re-consent — clear the removed flag before handle_message drops it.
        crate::sync_server::unblock_peer_id(&self.storage, device_id).await?;
        self.admit_transport_hello(
            device_id.to_string(),
            request.transport_public_key,
            request.hello,
            true,
        )
        .await?;
        self.notify_pairing_changed().await;
        let peers = self.peers.lock().await;
        peers
            .get(device_id)
            .filter(|peer| peer.authenticated)
            .map(|peer| PeerEntry {
                device_id: device_id.to_string(),
                device_name: peer.device_name.clone(),
                platform: peer.platform.clone(),
                app_version: peer.app_version.clone(),
            })
            .ok_or_else(|| format!("pairing handshake with {device_id} did not authenticate"))
    }

    /// «Отклонить»: answer `PairingRejected` over the wire, close the
    /// connection, and persist nothing.
    pub async fn decline_pairing(&self, device_id: &str) -> Result<(), String> {
        let session = self
            .transport
            .session()
            .ok_or_else(|| "Iroh peer session is required to decline pairing".to_owned())?;
        let request = self
            .pending_pairing
            .lock()
            .await
            .remove(device_id)
            .ok_or_else(|| format!("no pending pairing request for {device_id}"))?;
        self.declined_pairing
            .lock()
            .await
            .insert(device_id.to_string(), Instant::now());
        let _ = session
            .send_to_transport_peer(
                &request.transport_public_key,
                LanSyncMessage::PairingRejected {
                    device_id: self.config.device_id.clone(),
                },
            )
            .await;
        // `conn.close` aborts unacknowledged stream data — give the
        // rejection frame a beat to flush before severing, or an old peer
        // that can't parse it still gets its connection dropped.
        let transport = session;
        let endpoint = request.transport_public_key.clone();
        self.tasks
            .lock()
            .await
            .push(crate::task_set::spawn(async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let _ = transport.disconnect_transport_peer(&endpoint);
            }));
        self.notify_pairing_changed().await;
        Ok(())
    }

    /// «Отмена»/dismiss on the initiator: drop the attempt. While pending it
    /// also cuts the connection and stops the dial loop, which removes the
    /// responder's prompt via its Disconnected event; once connected or
    /// declined the entry is just cleared.
    pub async fn cancel_outgoing_pairing(&self) {
        let Some(outgoing) = self.outgoing_pairing.lock().await.take() else {
            return;
        };
        if !outgoing.accepted {
            if let Some(session) = self.transport.session() {
                let _ = session.disconnect_transport_peer(&outgoing.endpoint);
            }
        }
        self.notify_pairing_changed().await;
    }
}
