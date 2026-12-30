use super::*;
use ::domain::sync_storage::AmChangesFrame;
use std::sync::atomic::Ordering;

pub(crate) fn automerge_sync_enabled_from_env() -> bool {
    std::env::var("MUNDUS_AUTOMERGE_SYNC")
        .ok()
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

impl SyncSession {
    pub fn set_automerge_sync_enabled(&self, enabled: bool) {
        self.enable_automerge_sync.store(enabled, Ordering::Relaxed);
    }

    pub fn is_automerge_sync_enabled(&self) -> bool {
        self.enable_automerge_sync.load(Ordering::Relaxed)
    }

    pub(super) fn build_inbound_local_offer(&self) -> ProtocolOffer {
        let mut offer = if self.transport.session().is_some() {
            ProtocolOffer::current_with_registry_history(true)
                .with_task_merge_bootstrap_v2()
                .with_mgmt_v1()
                .with_pairing_negotiation_auth()
        } else {
            ProtocolOffer::current(self.auth_secret.is_some())
        };
        if self.transport.session().is_some() {
            offer = offer.with_content_files_v1();
            offer = offer.with_mesh_peer_tickets_v1();
        }
        if self.is_automerge_sync_enabled() {
            offer.with_automerge_sync_v1()
        } else {
            offer
        }
    }

    pub(super) async fn is_am_peer_ready(&self, peer_device_id: &str) -> bool {
        if !self.is_automerge_sync_enabled() || self.data_plane_paused() {
            return false;
        }
        let registry_ready = self.registry_ready_for_connected_peer(peer_device_id).await;
        if !registry_ready {
            return false;
        }
        self.peers
            .lock()
            .await
            .get(peer_device_id)
            .is_some_and(|peer| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::AutomergeSyncV1)
                    })
            })
    }

    pub(super) async fn send_am_hello(&self, peer_device_id: &str) -> Result<(), String> {
        if !self.is_am_peer_ready(peer_device_id).await {
            return Ok(());
        }
        let Some(session) = self.transport.session() else {
            return Ok(());
        };
        let msg = ::sync::am_delivery::prepare_am_hello(self.storage.as_ref()).await?;
        session.send_to(peer_device_id, msg).await
    }

    pub async fn broadcast_am_changes(&self) {
        if !self.is_automerge_sync_enabled() {
            return;
        }
        let peer_ids = self
            .peers
            .lock()
            .await
            .iter()
            .filter(|(_, peer)| peer.authenticated)
            .map(|(device_id, _)| device_id.clone())
            .collect::<Vec<_>>();
        for device_id in peer_ids {
            if let Err(error) = self.pump_am_changes(&device_id).await {
                eprintln!("{TAG} am_changes broadcast failed for {device_id}: {error}");
            }
        }
    }

    pub(super) async fn pump_am_changes(&self, peer_device_id: &str) -> Result<(), String> {
        if !self.is_am_peer_ready(peer_device_id).await {
            return Ok(());
        }
        let messages = ::sync::am_delivery::prepare_am_outbound_messages(
            self.storage.as_ref(),
            peer_device_id,
        )
        .await?;
        if messages.is_empty() || !self.is_am_peer_ready(peer_device_id).await {
            return Ok(());
        }
        let Some(session) = self.transport.session() else {
            return Ok(());
        };
        for msg in messages {
            session.send_to(peer_device_id, msg).await?;
        }
        Ok(())
    }

    pub(super) async fn handle_am_message(&self, from_device_id: &str, message: LanSyncMessage) {
        if !self.is_am_peer_ready(from_device_id).await {
            return;
        }
        match message {
            LanSyncMessage::AmHello { doc_keys } => {
                if let Err(error) = ::sync::am_delivery::handle_am_hello(
                    self.storage.as_ref(),
                    from_device_id,
                    &doc_keys,
                )
                .await
                {
                    eprintln!("{TAG} am_hello failed from {from_device_id}: {error}");
                    return;
                }
                if let Err(error) = self.pump_am_changes(from_device_id).await {
                    eprintln!("{TAG} am_changes pump failed for {from_device_id}: {error}");
                }
            }
            LanSyncMessage::AmChanges {
                doc_key,
                type_version,
                schema_hash,
                base_heads,
                through_heads,
                changes,
                digest,
                is_last,
                chunk,
            } => {
                let frame = AmChangesFrame {
                    doc_key,
                    type_version,
                    schema_hash,
                    base_heads,
                    through_heads,
                    changes,
                    digest,
                    is_last,
                    chunk,
                };
                match ::sync::am_delivery::apply_am_inbound_changes(
                    self.storage.as_ref(),
                    from_device_id,
                    &self.config.device_id,
                    frame,
                )
                .await
                {
                    Ok(Some(ack_msg)) => {
                        if let Some(session) = self.transport.session() {
                            if let Err(error) = session.send_to(from_device_id, ack_msg).await {
                                eprintln!("{TAG} am_ack send failed for {from_device_id}: {error}");
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("{TAG} am_changes rejected from {from_device_id}: {error}");
                    }
                }
            }
            LanSyncMessage::AmAck {
                doc_key,
                through_heads,
                applied,
                batch_digest,
            } => {
                if !applied {
                    return;
                }
                match ::sync::am_delivery::acknowledge_am_outbound(
                    self.storage.as_ref(),
                    from_device_id,
                    &doc_key,
                    &through_heads,
                    &batch_digest,
                )
                .await
                {
                    Ok(true) => {
                        if let Err(error) = self.pump_am_changes(from_device_id).await {
                            eprintln!(
                                "{TAG} am_changes follow-up failed for {from_device_id}: {error}"
                            );
                        }
                    }
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("{TAG} am_ack failed from {from_device_id}: {error}");
                    }
                }
            }
            _ => {}
        }
    }
}
