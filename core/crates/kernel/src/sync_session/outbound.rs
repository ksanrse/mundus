use super::{
    apply_sync_entity, load_version_vector, trim_process_heap, IncomingSyncState, SyncSession,
    SYNC_LOAD_PAGE_SIZE, TAG,
};
use crate::hlc::HLC;
use crate::sync_server::PeerEntry;
use crate::types::{SyncEntity, VersionVector};
use ::domain::sync_contracts::protocol_negotiation::{
    compute_hello_auth_hmac, compute_negotiation_offer_hmac, generate_auth_nonce,
    ProtocolCapability, ProtocolOffer,
};
use ::domain::sync_contracts::sync_log;
use ::domain::sync_contracts::wire::{generate_id, LanSyncMessage, PROTOCOL_VERSION};
use ::sync::protocol::{
    is_usage_entity, merge_usage_cursors, observe_non_usage_entity, should_send_entity,
    split_into_batches,
};
use std::collections::HashMap;
use std::time::Instant;

impl SyncSession {
    pub(super) fn send_user_data_message(&self, message: LanSyncMessage) -> Result<(), String> {
        if self.transport.session().is_none() {
            return Err("transport does not support per-device registry admission".into());
        }
        self.transport.send(message)
    }

    /// Authenticated peer count over this transport — the WS server has
    /// `connected_peer_count`; the `peer_disconnected` event's `remaining`
    /// must count both.
    pub async fn connected_peer_count(&self) -> usize {
        self.peers
            .lock()
            .await
            .values()
            .filter(|p| p.authenticated)
            .count()
    }

    /// The authenticated peer bound to this transport key, if any. Lets
    /// `connect_with_pairing_code` report the device that actually proved
    /// the dialed endpoint rather than any peer that happened to reconnect
    /// during the wait.
    pub async fn authenticated_peer_for_transport_key(
        &self,
        transport_public_key: &str,
    ) -> Option<PeerEntry> {
        let device_id = {
            let keys = self.transport_keys.lock().await;
            keys.iter()
                .find(|(_, key)| key.as_str() == transport_public_key)
                .map(|(device_id, _)| device_id.clone())
        }?;
        let peers = self.peers.lock().await;
        peers.get(&device_id).and_then(|peer| {
            peer.authenticated.then(|| PeerEntry {
                device_id,
                device_name: peer.device_name.clone(),
                platform: peer.platform.clone(),
                app_version: peer.app_version.clone(),
            })
        })
    }

    /// Route an addressed integration frame through the configured transport.
    /// Broadcast transports reject this message class; addressed transports
    /// such as Iroh enforce authenticated recipient and writer-time authority.
    pub(super) fn make_hello(&self) -> LanSyncMessage {
        let (auth_nonce, auth_hmac) = match self.auth_secret.as_ref() {
            Some(secret) => {
                let nonce = generate_auth_nonce();
                let hmac = compute_hello_auth_hmac(
                    secret,
                    &self.config.space_id,
                    &self.config.device_id,
                    &nonce,
                );
                (Some(nonce), Some(hmac))
            }
            None => (None, None),
        };
        let offer = if self.transport.session().is_some() {
            ProtocolOffer::current_with_registry_history(true)
                .with_task_merge_bootstrap_v2()
                .with_mgmt_v1()
                .with_pairing_negotiation_auth()
        } else {
            ProtocolOffer::current(self.auth_secret.is_some())
        };
        let negotiation_hmac =
            self.auth_secret
                .as_deref()
                .zip(auth_nonce.as_deref())
                .map(|(secret, nonce)| {
                    compute_negotiation_offer_hmac(
                        secret,
                        &self.config.space_id,
                        &self.config.device_id,
                        nonce,
                        &offer,
                    )
                });

        LanSyncMessage::Hello {
            protocol_version: PROTOCOL_VERSION,
            device_id: self.config.device_id.clone(),
            device_name: self.config.device_name.clone(),
            space_id: self.config.space_id.clone(),
            addresses: None,
            auth_nonce,
            auth_hmac,
            platform: Some(::net::host::local_platform()),
            app_version: ::net::host::app_version(),
            supported_protocol_versions: Some(offer.version_ids()),
            supported_capabilities: Some(offer.capability_ids()),
            negotiated_capabilities: None,
            negotiation_hmac,
        }
    }

    pub(super) async fn send_missing_entities(
        &self,
        peer_device_id: &str,
        remote_vector: &VersionVector,
    ) {
        if self.data_plane_paused() {
            return;
        }
        let mut load_vector = match load_version_vector(&self.storage).await {
            Ok(vector) => vector,
            Err(error) => {
                eprintln!("{TAG} failed to load local sync progress for {peer_device_id}: {error}");
                return;
            }
        };
        // Entity HLCs come from the local vector, but usage cursors describe
        // the peer's received prefix. Local cursors must not filter our own
        // usage rows out of the page we send to that peer.
        load_vector.retain(|key, _| !key.starts_with("@usage:"));
        merge_usage_cursors(&mut load_vector, remote_vector);
        // Hole-tolerant cursors: a relay must advertise these too —
        // it may itself have compacted refs the next hop still needs a claim
        // for. Snapshot BEFORE the first page: a claim computed afterwards
        // could cover a seq allocated mid-pull that never got streamed.
        let read_class = ::domain::sync_storage::SyncReadClass::for_peer_vector(remote_vector);
        let complete_through = match self
            .storage
            .usage_complete_through_for_peer(peer_device_id, read_class)
            .await
        {
            Ok(through) => through,
            Err(error) => {
                eprintln!(
                    "[SyncSession] outbound usage progress read failed for \
                     {peer_device_id}: {error}"
                );
                return;
            }
        };
        let mut offset = 0;

        loop {
            let entities = match self
                .storage
                .load_entities_page_for_peer(
                    peer_device_id,
                    read_class,
                    &load_vector,
                    offset,
                    SYNC_LOAD_PAGE_SIZE,
                )
                .await
            {
                Ok(entities) => entities,
                Err(error) => {
                    eprintln!(
                        "[SyncSession] outbound sync page read failed for {peer_device_id}: {error}"
                    );
                    return;
                }
            };
            if entities.is_empty() {
                break;
            }
            offset += entities.len();

            let mut to_send = Vec::new();
            for entity in entities {
                if should_send_entity(remote_vector, &entity) {
                    to_send.push(entity);
                }
            }

            for batch in split_into_batches(&to_send) {
                let _ = self.send_user_data_message(LanSyncMessage::SyncChanges {
                    policy_identity: None,
                    batch_id: generate_id(),
                    entities: batch,
                    is_last: false,
                    origin_device_id: Some(self.config.device_id.clone()),
                    usage_complete_through: None,
                });
            }
        }

        let _ = self.send_user_data_message(LanSyncMessage::SyncChanges {
            policy_identity: None,
            batch_id: generate_id(),
            entities: vec![],
            is_last: true,
            origin_device_id: Some(self.config.device_id.clone()),
            usage_complete_through: (!complete_through.is_empty()).then_some(complete_through),
        });

        if let Err(error) = self.pump_task_merge_batch(peer_device_id).await {
            sync_log::emit_error(&format!(
                "{TAG} task merge backfill failed for {peer_device_id}: {error}"
            ));
        }
    }

    pub(super) async fn pump_task_merge_batch(&self, peer_device_id: &str) -> Result<(), String> {
        if self.data_plane_paused() {
            return Ok(());
        }
        let (authenticated, supported) = {
            let peers = self.peers.lock().await;
            let Some(peer) = peers.get(peer_device_id) else {
                return Ok(());
            };
            (
                peer.authenticated,
                peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                    protocol
                        .capabilities
                        .contains(&ProtocolCapability::TaskMergeBootstrapV2)
                }),
            )
        };
        let registry_ready = self.registry_ready_for_connected_peer(peer_device_id).await;
        let mut skip_reasons = Vec::new();
        if !authenticated {
            skip_reasons.push("not_authenticated");
        }
        if !registry_ready {
            skip_reasons.push("registry_not_ready");
        }
        if !supported {
            skip_reasons.push("task_merge_bootstrap_v2_not_negotiated");
        }
        if !skip_reasons.is_empty() {
            // Rate-limited per peer and reason set: the pump runs on every
            // sync cycle, so an unthrottled line would flood the log while
            // a permanently skipped channel must still leave a trace.
            let reasons = skip_reasons.join(",");
            sync_log::emit_rate_limited(
                &format!("task-merge-skip:{peer_device_id}:{reasons}"),
                sync_log::DEFAULT_WINDOW,
                &format!("{TAG} task merge skip for {peer_device_id}: reasons={reasons}"),
            );
            return Ok(());
        }
        let Some(batch) = ::sync::task_merge_delivery::prepare_outbound_batch(
            self.storage.as_ref(),
            peer_device_id,
        )
        .await?
        else {
            return Ok(());
        };
        let still_supported = self
            .peers
            .lock()
            .await
            .get(peer_device_id)
            .is_some_and(|peer| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::TaskMergeBootstrapV2)
                    })
            });
        if still_supported {
            let Some(session) = self.transport.session() else {
                return Ok(());
            };
            session
                .send_to(peer_device_id, LanSyncMessage::TaskMergeBatch { batch })
                .await?;
        }
        Ok(())
    }

    pub(super) async fn apply_task_merge_batch(
        &self,
        from_device_id: &str,
        transport_public_key: Option<&str>,
        batch: ::domain::task_merge_sync::TaskMergeBatch,
    ) -> Result<(), String> {
        if !self
            .registry_ready_for_peer(from_device_id, transport_public_key)
            .await
        {
            return Ok(());
        }
        let supported = self
            .peers
            .lock()
            .await
            .get(from_device_id)
            .is_some_and(|peer| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::TaskMergeBootstrapV2)
                    })
            });
        if !supported {
            return Ok(());
        }
        let local_profile = self
            .storage
            .load_local_sync_profile(&self.config.device_id)
            .await?;
        let identity = ::sync::protocol::sync_policy_identity(local_profile.as_ref());
        if batch.identity != identity {
            return Ok(());
        }
        let ack = self
            .storage
            .apply_task_merge_batch(from_device_id, &self.config.device_id, &identity, &batch)
            .await?;
        if !ack.replayed {
            // A merged batch commits task writes; the objects it touched are
            // named by the operations it carried, once each.
            let mut changed = std::collections::BTreeSet::new();
            for entry in &batch.entries {
                if let Some((operation, _)) = entry.record.operation() {
                    if changed.insert(operation.object_id.as_str()) {
                        crate::events::emit_event(crate::events::objects_changed(
                            &operation.object_id,
                            Some("core.task"),
                            "merge",
                        ));
                    }
                }
            }
        }
        self.transport
            .session()
            .ok_or_else(|| "addressed transport is not supported".to_owned())?
            .send_to(
                from_device_id,
                LanSyncMessage::TaskMergeBatchAck {
                    batch_id: ack.batch_id,
                    through_position: ack.through_position,
                    policy_identity: identity,
                },
            )
            .await?;

        let peers = self
            .peers
            .lock()
            .await
            .iter()
            .filter(|(_, peer)| peer.authenticated)
            .map(|(device_id, _)| device_id.clone())
            .collect::<Vec<_>>();
        for device_id in peers {
            if let Err(error) = self.pump_task_merge_batch(&device_id).await {
                eprintln!("{TAG} task merge fanout failed for {device_id}: {error}");
            }
        }
        Ok(())
    }

    pub(super) async fn acknowledge_task_merge_batch(
        &self,
        from_device_id: &str,
        batch_id: &str,
        through_position: i64,
        policy_identity: &::domain::sync_policy::PolicyIdentity,
    ) -> Result<(), String> {
        if self.data_plane_paused() {
            return Ok(());
        }
        let authenticated_supported = {
            let peers = self.peers.lock().await;
            let authenticated_supported = peers.get(from_device_id).is_some_and(|peer| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::TaskMergeBootstrapV2)
                    })
            });
            authenticated_supported
        };
        let registry_ready = self.registry_ready_for_connected_peer(from_device_id).await;
        let supported = authenticated_supported && registry_ready;
        if !supported {
            return Ok(());
        }
        if ::sync::task_merge_delivery::acknowledge_outbound_batch(
            self.storage.as_ref(),
            from_device_id,
            policy_identity,
            batch_id,
            through_position,
        )
        .await?
        {
            self.pump_task_merge_batch(from_device_id).await?;
        }
        Ok(())
    }

    pub(super) async fn apply_entities(
        &self,
        entities: &[SyncEntity],
        is_last: bool,
        usage_complete_through: Option<&HashMap<String, u64>>,
        authenticated_peer_id: Option<&str>,
    ) {
        let mut incoming = self.incoming_sync.lock().await;
        if incoming.is_none() {
            let vector = match load_version_vector(&self.storage).await {
                Ok(vector) => vector,
                Err(error) => {
                    eprintln!("{TAG} failed to load inbound sync progress: {error}");
                    return;
                }
            };
            *incoming = Some(IncomingSyncState {
                vector,
                changed: false,
                last_update: Instant::now(),
            });
        }
        let state = incoming.as_mut().expect("incoming sync state initialized");
        state.last_update = Instant::now();

        for entity in entities {
            let should_apply = is_usage_entity(entity)
                || state
                    .vector
                    .get(&entity.id)
                    .is_none_or(|hlc| HLC::is_newer(&entity.hlc, hlc));
            if !should_apply {
                continue;
            }

            match apply_sync_entity(&self.storage, entity, authenticated_peer_id).await {
                Ok(()) => {
                    state.changed |= observe_non_usage_entity(&mut state.vector, entity);
                    if let Some(handler) = self.on_change.lock().await.as_ref() {
                        handler(entity.clone());
                    }
                }
                Err(e) => {
                    eprintln!(
                        "{TAG} failed to apply relay entity {}:{}: {e}",
                        entity.entity_type, entity.id
                    );
                }
            }
        }

        if is_last {
            if let Err(error) = ::sync::inbound_snapshot::persist_pull_vector(
                self.storage.as_ref(),
                &mut state.vector,
                state.changed,
                true,
                usage_complete_through,
            )
            .await
            {
                eprintln!("{TAG} failed to persist relay sync progress: {error}");
                return;
            }
            *incoming = None;
            drop(incoming);
            trim_process_heap();
        }
    }
}
