use super::*;
use ::domain::sync_contracts::sync_log;

pub(super) async fn handle_message(
    relay: &SyncSession,
    from_device_id: &str,
    transport_public_key: Option<&str>,
    message: LanSyncMessage,
) {
    match message {
        LanSyncMessage::TaskMergeBatch { batch } => {
            if let Err(error) = relay
                .apply_task_merge_batch(from_device_id, transport_public_key, batch)
                .await
            {
                sync_log::emit_error(&format!(
                    "{TAG} task merge batch rejected from {from_device_id}: {error}"
                ));
            }
        }
        LanSyncMessage::TaskMergeBatchAck {
            batch_id,
            through_position,
            policy_identity,
        } => {
            if let Err(error) = relay
                .acknowledge_task_merge_batch(
                    from_device_id,
                    &batch_id,
                    through_position,
                    &policy_identity,
                )
                .await
            {
                sync_log::emit_error(&format!(
                    "{TAG} task merge ACK rejected from {from_device_id}: {error}"
                ));
            }
        }
        _ => (),
    }
}
