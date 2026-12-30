mod am;
mod content_files;
mod messages;
mod mgmt;
pub use am::*;
pub use content_files::*;
pub use messages::*;
pub use mgmt::*;

pub const fn default_sync_policy_active() -> bool {
    true
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncPolicyRuleWire {
    pub resource_kind: String,
    pub resource_id: String,
    pub mode: crate::selective_sync::SyncMode,
    pub filter: serde_json::Value,
}

/// Whether a frame carries replicated or peer-visible data and must wait for
/// authenticated registry admission. Management frames are peer-visible
/// requests too: a sender that has not completed registry admission must
/// never reach the management handler.
pub fn requires_registry_admission(message: &LanSyncMessage) -> bool {
    matches!(
        message,
        LanSyncMessage::VersionVector { .. }
            | LanSyncMessage::SyncChanges { .. }
            | LanSyncMessage::SyncPolicy { .. }
            | LanSyncMessage::SyncAck { .. }
            | LanSyncMessage::LiveChange { .. }
            | LanSyncMessage::LiveAck { .. }
            | LanSyncMessage::LiveReceiptAck { .. }
            | LanSyncMessage::TaskMergeBatch { .. }
            | LanSyncMessage::TaskMergeBatchAck { .. }
            | LanSyncMessage::AmHello { .. }
            | LanSyncMessage::AmChanges { .. }
            | LanSyncMessage::AmAck { .. }
            | LanSyncMessage::PeerList { .. }
            | LanSyncMessage::ContentFile { .. }
            | LanSyncMessage::MgmtRequest { .. }
            | LanSyncMessage::MgmtResponse { .. }
    )
}

/// Data-plane frames carry replicated state. A node paused through
/// `sync.pause` drops these while keeping every control frame — handshake,
/// registry admission and events, policy negotiation, ping/pong and the
/// management channel — flowing, so the pause never severs management.
pub fn is_data_plane_frame(message: &LanSyncMessage) -> bool {
    matches!(
        message,
        LanSyncMessage::VersionVector { .. }
            | LanSyncMessage::SyncChanges { .. }
            | LanSyncMessage::SyncAck { .. }
            | LanSyncMessage::LiveChange { .. }
            | LanSyncMessage::LiveAck { .. }
            | LanSyncMessage::LiveReceiptAck { .. }
            | LanSyncMessage::TaskMergeBatch { .. }
            | LanSyncMessage::TaskMergeBatchAck { .. }
            | LanSyncMessage::AmHello { .. }
            | LanSyncMessage::AmChanges { .. }
            | LanSyncMessage::AmAck { .. }
            | LanSyncMessage::PeerList { .. }
            | LanSyncMessage::ContentFile { .. }
    )
}
