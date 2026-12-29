use super::{ConnectedServerSession, ServerSessionActor};
use domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use domain::sync_contracts::session_io::SessionIoSender;
use domain::sync_contracts::wire::LanSyncMessage;

use crate::server_session::DirectServerMessage;
use domain::sync_storage::OutboundAck;

impl ConnectedServerSession {
    pub(in crate::server_session) async fn handle_message(
        &mut self,
        actor: &ServerSessionActor,
        message: DirectServerMessage,
        sender: &SessionIoSender,
    ) -> bool {
        if actor.is_revoked() {
            return false;
        }
        if let DirectServerMessage::Live(message) = &message {
            self.content_files.observe(message);
        }
        if matches!(message, DirectServerMessage::SyncChanges(_)) {
            self.content_files.note_changes();
        }
        match message {
            DirectServerMessage::VersionVector(vector) => {
                self.send_snapshot(actor, vector, sender).await
            }
            DirectServerMessage::SyncChanges(changes) => {
                self.apply_snapshot_batch(actor, changes, sender).await
            }
            DirectServerMessage::Live(message) => {
                self.handle_live_message(actor, message, sender).await
            }
            DirectServerMessage::SyncPolicy(_)
            | DirectServerMessage::RegistryAdmission(_)
            | DirectServerMessage::TransportControl(_) => true,
        }
    }

    pub(super) async fn handle_live_message(
        &mut self,
        actor: &ServerSessionActor,
        message: LanSyncMessage,
        sender: &SessionIoSender,
    ) -> bool {
        match message {
            LanSyncMessage::SyncAck {
                batch_id,
                policy_identity,
                ..
            } => {
                self.handle_snapshot_ack(actor, batch_id, policy_identity, sender)
                    .await
            }
            LanSyncMessage::LiveChange {
                change_id,
                entity,
                policy_identity,
                ..
            } => {
                self.handle_live_change(actor, change_id, entity, policy_identity, sender)
                    .await
            }
            LanSyncMessage::LiveAck {
                change_id,
                policy_identity,
            } => {
                self.handle_feed_ack(
                    actor,
                    change_id,
                    policy_identity,
                    OutboundAck::Applied,
                    sender,
                )
                .await
            }
            LanSyncMessage::LiveReceiptAck {
                change_id,
                policy_identity,
            } => {
                self.handle_feed_ack(
                    actor,
                    change_id,
                    policy_identity,
                    OutboundAck::DurableReceipt,
                    sender,
                )
                .await
            }
            LanSyncMessage::TaskMergeBatch { batch }
                if self.snapshot_ready()
                    && self.supports(ProtocolCapability::TaskMergeBootstrapV2) =>
            {
                self.apply_task_merge_batch(actor, batch, sender).await
            }
            LanSyncMessage::TaskMergeBatchAck {
                batch_id,
                through_position,
                policy_identity,
            } => {
                self.handle_task_merge_ack(
                    actor,
                    batch_id,
                    through_position,
                    policy_identity,
                    sender,
                )
                .await
            }
            LanSyncMessage::AmHello { doc_keys }
                if self.snapshot_ready() && self.supports(ProtocolCapability::AutomergeSyncV1) =>
            {
                self.handle_am_hello(actor, doc_keys, sender).await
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
            } if self.snapshot_ready() && self.supports(ProtocolCapability::AutomergeSyncV1) => {
                self.apply_am_changes(
                    actor,
                    domain::sync_storage::AmChangesFrame {
                        doc_key,
                        type_version,
                        schema_hash,
                        base_heads,
                        through_heads,
                        changes,
                        digest,
                        is_last,
                        chunk,
                    },
                    sender,
                )
                .await
            }
            LanSyncMessage::AmAck {
                doc_key,
                through_heads,
                applied,
                batch_digest,
            } if self.snapshot_ready() && self.supports(ProtocolCapability::AutomergeSyncV1) => {
                self.handle_am_ack(actor, doc_key, through_heads, applied, batch_digest, sender)
                    .await
            }
            LanSyncMessage::PeerList { peers } => self.handle_peer_list(actor, peers).await,
            LanSyncMessage::ContentFile { frame } if self.exchanges_content_files() => {
                self.handle_content_file(frame, sender).await
            }
            _ => true,
        }
    }
}
