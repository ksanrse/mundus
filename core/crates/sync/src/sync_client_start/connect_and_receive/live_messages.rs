use super::super::send_msg;
use super::super::{
    AuthenticatedTx, ClientFeedInFlight, ClientMessageSender, ClientOnChangeCallback, TAG,
};
use domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use domain::sync_contracts::wire::LanSyncMessage;
use domain::sync_storage::{OutboundAck, SyncRuntimeStorage};
use domain::types::SyncEntity;
use std::sync::Arc;
use tokio::sync::Mutex;

pub(super) async fn handle_task_merge_batch(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    local_device_id: &str,
    tx: &ClientMessageSender,
    authenticated_tx: &AuthenticatedTx,
    batch: domain::task_merge_sync::TaskMergeBatch,
) -> Result<(), String> {
    let supported = authenticated_tx
        .lock()
        .await
        .as_ref()
        .is_some_and(|session| {
            session.peer_id == peer_device_id
                && session.outbound_snapshot.has_been_sent()
                && session
                    .protocol
                    .capabilities
                    .contains(&ProtocolCapability::TaskMergeBootstrapV2)
        });
    if !supported {
        return Ok(());
    }
    let local_profile = storage.load_local_sync_profile(local_device_id).await?;
    let expected_identity = crate::protocol::sync_policy_identity(local_profile.as_ref());
    if batch.identity != expected_identity {
        return Ok(());
    }
    let ack = storage
        .apply_task_merge_batch(peer_device_id, local_device_id, &expected_identity, &batch)
        .await?;
    send_msg(
        tx,
        LanSyncMessage::TaskMergeBatchAck {
            batch_id: ack.batch_id,
            through_position: ack.through_position,
            policy_identity: expected_identity,
        },
    )
    .await?;
    Ok(())
}

async fn is_am_supported(authenticated_tx: &AuthenticatedTx, peer_device_id: &str) -> bool {
    authenticated_tx
        .lock()
        .await
        .as_ref()
        .is_some_and(|session| {
            session.peer_id == peer_device_id
                && session.outbound_snapshot.has_been_sent()
                && session
                    .protocol
                    .capabilities
                    .contains(&ProtocolCapability::AutomergeSyncV1)
        })
}

pub(super) async fn handle_am_client_message(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    local_device_id: &str,
    tx: &ClientMessageSender,
    authenticated_tx: &AuthenticatedTx,
    msg: crate::client_session::DirectClientMessage,
) {
    use crate::client_session::DirectClientMessage;
    match msg {
        DirectClientMessage::AmHello(doc_keys) => {
            if let Err(error) =
                handle_am_hello(storage, peer_device_id, tx, authenticated_tx, doc_keys).await
            {
                eprintln!("{TAG} am_hello rejected: {error}");
            }
        }
        DirectClientMessage::AmChanges(frame) => {
            if let Err(error) = handle_am_changes(
                storage,
                peer_device_id,
                local_device_id,
                tx,
                authenticated_tx,
                frame,
            )
            .await
            {
                eprintln!("{TAG} am_changes rejected: {error}");
            }
        }
        DirectClientMessage::AmAck {
            doc_key,
            through_heads,
            applied,
            batch_digest,
        } => {
            if let Err(error) = handle_am_ack(
                storage,
                peer_device_id,
                tx,
                authenticated_tx,
                doc_key,
                through_heads,
                applied,
                batch_digest,
            )
            .await
            {
                eprintln!("{TAG} am_ack failed: {error}");
            }
        }
        _ => {}
    }
}

pub(super) async fn handle_am_hello(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    authenticated_tx: &AuthenticatedTx,
    doc_keys: Vec<domain::sync_contracts::wire::AmDocHeads>,
) -> Result<(), String> {
    if !is_am_supported(authenticated_tx, peer_device_id).await {
        return Ok(());
    }
    crate::am_delivery::handle_am_hello(storage.as_ref(), peer_device_id, &doc_keys).await?;
    let messages =
        crate::am_delivery::prepare_am_outbound_messages(storage.as_ref(), peer_device_id).await?;
    for msg in messages {
        send_msg(tx, msg).await?;
    }
    Ok(())
}

pub(super) async fn handle_am_changes(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    local_device_id: &str,
    tx: &ClientMessageSender,
    authenticated_tx: &AuthenticatedTx,
    frame: domain::sync_storage::AmChangesFrame,
) -> Result<(), String> {
    if !is_am_supported(authenticated_tx, peer_device_id).await {
        return Ok(());
    }
    if let Some(ack_msg) = crate::am_delivery::apply_am_inbound_changes(
        storage.as_ref(),
        peer_device_id,
        local_device_id,
        frame,
    )
    .await?
    {
        send_msg(tx, ack_msg).await?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_am_ack(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    authenticated_tx: &AuthenticatedTx,
    doc_key: domain::sync_contracts::wire::AmDocKey,
    through_heads: Vec<String>,
    applied: bool,
    batch_digest: String,
) -> Result<(), String> {
    if !applied || !is_am_supported(authenticated_tx, peer_device_id).await {
        return Ok(());
    }
    let advanced = crate::am_delivery::acknowledge_am_outbound(
        storage.as_ref(),
        peer_device_id,
        &doc_key,
        &through_heads,
        &batch_digest,
    )
    .await?;
    if advanced {
        let messages =
            crate::am_delivery::prepare_am_outbound_messages(storage.as_ref(), peer_device_id)
                .await?;
        for msg in messages {
            send_msg(tx, msg).await?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_feed_ack_message(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    feed_in_flight: &ClientFeedInFlight,
    authenticated_tx: &AuthenticatedTx,
    change_id: &str,
    policy_identity: Option<domain::sync_policy::PolicyIdentity>,
    receipt_ack: bool,
) -> bool {
    if !super::snapshot_ack::was_sent(authenticated_tx).await {
        return true;
    }
    let result = if receipt_ack {
        handle_receipt_ack(
            storage,
            peer_device_id,
            tx,
            feed_in_flight,
            authenticated_tx,
            change_id,
            policy_identity,
        )
        .await
    } else {
        handle_applied_ack(
            storage,
            peer_device_id,
            tx,
            feed_in_flight,
            authenticated_tx,
            change_id,
            policy_identity,
        )
        .await
    };
    if let Err(error) = result {
        let ack_kind = if receipt_ack {
            "receipt"
        } else {
            "committed feed"
        };
        eprintln!("{TAG} {ack_kind} ACK failed: {error}");
        false
    } else {
        true
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_live_change(
    storage: &Arc<dyn SyncRuntimeStorage>,
    authenticated_tx: &AuthenticatedTx,
    local_device_id: &str,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    on_change: &Arc<Mutex<Option<ClientOnChangeCallback>>>,
    change_id: String,
    entity: SyncEntity,
    policy_identity: Option<domain::sync_policy::PolicyIdentity>,
) -> Result<(), String> {
    let (protocol, local_profile) = {
        let session = authenticated_tx.lock().await;
        let profile = storage.load_local_sync_profile(local_device_id).await?;
        (
            session.as_ref().map(|session| session.protocol.clone()),
            profile,
        )
    };
    let notification_entity = entity.clone();
    let prepared = crate::inbound_live_change::prepare_live_change(
        storage.as_ref(),
        crate::inbound_live_change::IncomingLiveChange {
            protocol: protocol.as_ref(),
            local_profile: local_profile.as_ref(),
            local_device_id,
            peer_device_id,
            change_id: change_id.clone(),
            entity,
            policy_identity: policy_identity.clone(),
        },
    )
    .await?;
    if prepared.receipt_recorded {
        send_msg(
            tx,
            LanSyncMessage::LiveReceiptAck {
                policy_identity: policy_identity.clone(),
                change_id: change_id.clone(),
            },
        )
        .await?;
    }

    let result = crate::inbound_live_change::apply_live_change(
        storage.as_ref(),
        prepared,
        if policy_identity.is_some() {
            crate::inbound_live_change::VersionVectorWriteMode::MergeConcurrent
        } else {
            crate::inbound_live_change::VersionVectorWriteMode::Replace
        },
    )
    .await?;
    match result.disposition {
        crate::inbound_live_change::LiveChangeDisposition::Applied { notify_local } => {
            if notify_local {
                if let Some(handler) = on_change.lock().await.as_ref() {
                    handler(notification_entity);
                }
            }
        }
        crate::inbound_live_change::LiveChangeDisposition::Stale => {}
        crate::inbound_live_change::LiveChangeDisposition::Pending => return Ok(()),
    }
    send_msg(
        tx,
        LanSyncMessage::LiveAck {
            change_id,
            policy_identity,
        },
    )
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn handle_feed_ack(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    feed_in_flight: &ClientFeedInFlight,
    change_id: &str,
    ack: domain::sync_storage::OutboundAck,
    receipt_ack: bool,
    policy_bound: bool,
    policy_identity: Option<domain::sync_policy::PolicyIdentity>,
) -> Result<(), String> {
    crate::sync_client::acknowledge_client_feed(
        storage,
        peer_device_id,
        change_id,
        tx,
        feed_in_flight,
        ack,
        receipt_ack,
        policy_bound,
        policy_identity,
    )
    .await
}

pub(super) async fn handle_applied_ack(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    feed_in_flight: &ClientFeedInFlight,
    authenticated_tx: &AuthenticatedTx,
    change_id: &str,
    policy_identity: Option<domain::sync_policy::PolicyIdentity>,
) -> Result<(), String> {
    let receipt_ack = authenticated_tx
        .lock()
        .await
        .as_ref()
        .is_some_and(|session| {
            session
                .protocol
                .capabilities
                .contains(&ProtocolCapability::DurableReceiptAckV1)
        });
    let policy_bound = authenticated_tx
        .lock()
        .await
        .as_ref()
        .is_some_and(|session| {
            session
                .protocol
                .capabilities
                .contains(&ProtocolCapability::PolicyBoundDeliveryV1)
        });
    handle_feed_ack(
        storage,
        peer_device_id,
        tx,
        feed_in_flight,
        change_id,
        OutboundAck::Applied,
        receipt_ack,
        policy_bound,
        policy_identity,
    )
    .await
}

pub(super) async fn handle_receipt_ack(
    storage: &Arc<dyn SyncRuntimeStorage>,
    peer_device_id: &str,
    tx: &ClientMessageSender,
    feed_in_flight: &ClientFeedInFlight,
    authenticated_tx: &AuthenticatedTx,
    change_id: &str,
    policy_identity: Option<domain::sync_policy::PolicyIdentity>,
) -> Result<(), String> {
    let policy_bound = authenticated_tx
        .lock()
        .await
        .as_ref()
        .is_some_and(|session| {
            session
                .protocol
                .capabilities
                .contains(&ProtocolCapability::PolicyBoundDeliveryV1)
        });
    handle_feed_ack(
        storage,
        peer_device_id,
        tx,
        feed_in_flight,
        change_id,
        OutboundAck::DurableReceipt,
        true,
        policy_bound,
        policy_identity,
    )
    .await
}
