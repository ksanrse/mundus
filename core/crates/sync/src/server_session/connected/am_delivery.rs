use super::{ConnectedServerSession, ServerSessionActor};
use crate::am_delivery::{
    acknowledge_am_outbound, apply_am_inbound_changes, handle_am_hello, prepare_am_hello,
    prepare_am_outbound_messages,
};
use domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use domain::sync_contracts::session_io::SessionIoSender;
use domain::sync_contracts::wire::{AmDocHeads, AmDocKey};
use domain::sync_storage::AmChangesFrame;

impl ConnectedServerSession {
    pub(in crate::server_session) async fn send_am_hello(
        &mut self,
        actor: &ServerSessionActor,
        sender: &SessionIoSender,
    ) -> bool {
        if actor.is_revoked()
            || !self.snapshot_ready()
            || !self.supports(ProtocolCapability::AutomergeSyncV1)
        {
            return !actor.is_revoked();
        }
        let msg = match prepare_am_hello(self.storage.as_ref()).await {
            Ok(msg) if !actor.is_revoked() => msg,
            Ok(_) => return false,
            Err(error) => {
                eprintln!("am_hello preparation failed: {error}");
                return true;
            }
        };
        sender.send_bulk_wait(msg).await.is_ok() && !actor.is_revoked()
    }

    pub(in crate::server_session) async fn pump_am_changes(
        &mut self,
        actor: &ServerSessionActor,
        sender: &SessionIoSender,
    ) -> bool {
        let Some(device_id) = self.peer.device_id.as_deref() else {
            return false;
        };
        if actor.is_revoked()
            || !self.snapshot_ready()
            || !self.supports(ProtocolCapability::AutomergeSyncV1)
        {
            return !actor.is_revoked();
        }
        let messages = match prepare_am_outbound_messages(self.storage.as_ref(), device_id).await {
            Ok(messages) if !actor.is_revoked() => messages,
            Ok(_) => return false,
            Err(error) => {
                eprintln!("am_changes preparation failed: {error}");
                return true;
            }
        };
        for msg in messages {
            if sender.send_bulk_wait(msg).await.is_err() || actor.is_revoked() {
                return false;
            }
        }
        !actor.is_revoked()
    }

    pub(super) async fn handle_am_hello(
        &mut self,
        actor: &ServerSessionActor,
        doc_keys: Vec<AmDocHeads>,
        sender: &SessionIoSender,
    ) -> bool {
        let Some(device_id) = self.peer.device_id.as_deref() else {
            return false;
        };
        if !self.snapshot_ready() || !self.supports(ProtocolCapability::AutomergeSyncV1) {
            return true;
        }
        if let Err(error) = handle_am_hello(self.storage.as_ref(), device_id, &doc_keys).await {
            eprintln!("am_hello reconcile failed: {error}");
            return !actor.is_revoked();
        }
        self.pump_am_changes(actor, sender).await
    }

    pub(super) async fn apply_am_changes(
        &mut self,
        actor: &ServerSessionActor,
        frame: AmChangesFrame,
        sender: &SessionIoSender,
    ) -> bool {
        let Some(peer_device_id) = self.peer.device_id.as_deref() else {
            return false;
        };
        if !self.snapshot_ready() || !self.supports(ProtocolCapability::AutomergeSyncV1) {
            return true;
        }
        let ack = match apply_am_inbound_changes(
            self.storage.as_ref(),
            peer_device_id,
            &self.request.device_id,
            frame,
        )
        .await
        {
            Ok(ack) if !actor.is_revoked() => ack,
            Ok(_) => return false,
            Err(error) => {
                eprintln!("am_changes rejected: {error}");
                return true;
            }
        };
        if let Some(ack_msg) = ack {
            if sender.send(ack_msg).await.is_err() || actor.is_revoked() {
                return false;
            }
        }
        !actor.is_revoked()
    }

    pub(super) async fn handle_am_ack(
        &mut self,
        actor: &ServerSessionActor,
        doc_key: AmDocKey,
        through_heads: Vec<String>,
        applied: bool,
        batch_digest: String,
        sender: &SessionIoSender,
    ) -> bool {
        let Some(device_id) = self.peer.device_id.as_deref() else {
            return false;
        };
        if !self.snapshot_ready() || !self.supports(ProtocolCapability::AutomergeSyncV1) || !applied
        {
            return true;
        }
        let advanced = match acknowledge_am_outbound(
            self.storage.as_ref(),
            device_id,
            &doc_key,
            &through_heads,
            &batch_digest,
        )
        .await
        {
            Ok(advanced) if !actor.is_revoked() => advanced,
            Ok(_) => return false,
            Err(error) => {
                eprintln!("am_ack failed: {error}");
                return true;
            }
        };
        !advanced || self.pump_am_changes(actor, sender).await
    }
}
