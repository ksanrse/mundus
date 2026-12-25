use super::{default_sync_policy_active, SyncPolicyRuleWire};
use crate::types::*;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

pub const LAN_SYNC_PORT: u16 = 21531;
pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_BATCH_SIZE: usize = 100;
pub const MAX_BATCH_BYTES: usize = crate::types::MAX_SYNC_BATCH_BYTES;
pub const BATCH_ACK_TIMEOUT_MS: u64 = 10_000;
pub const LIVE_ACK_TIMEOUT_MS: u64 = 5_000;
pub const MAX_RETRIES: u32 = 3;
pub const PING_INTERVAL_MS: u64 = 15_000;

// ---------------------------------------------------------------------------
// Protocol messages (snake_case JSON)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type")]
pub enum LanSyncMessage {
    #[serde(rename = "hello")]
    Hello {
        protocol_version: u32,
        device_id: String,
        device_name: String,
        space_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        addresses: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_nonce: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_hmac: Option<String>,
        /// Sender's OS (`std::env::consts::OS` spelling: "macos", "windows",
        /// ...) — shown in the device list. Optional so peers built before
        /// this field keep parsing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        platform: Option<String>,
        /// Sender's product version label (the Engine build, not the crate
        /// version). Optional for the same compat reason as `platform`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app_version: Option<String>,
        /// Bounded wire versions understood by this peer. Missing means a
        /// legacy peer that supports only `protocol_version`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        supported_protocol_versions: Option<Vec<u32>>,
        /// Stable capability IDs understood by this peer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        supported_capabilities: Option<Vec<String>>,
        /// Capabilities selected by the responder. Initiators omit this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        negotiated_capabilities: Option<Vec<String>>,
        /// Domain-separated HMAC over this offer or the full selection.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        negotiation_hmac: Option<String>,
    },

    #[serde(rename = "version_vector")]
    VersionVector {
        vector: crate::types::VersionVector,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin_device_id: Option<String>,
    },

    #[serde(rename = "sync_policy")]
    SyncPolicy {
        revision: i64,
        digest: String,
        #[serde(default = "default_sync_policy_active")]
        active: bool,
        rules: Vec<SyncPolicyRuleWire>,
    },

    #[serde(rename = "sync_changes")]
    SyncChanges {
        batch_id: String,
        entities: Vec<SyncEntity>,
        is_last: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy_identity: Option<crate::sync_policy::PolicyIdentity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin_device_id: Option<String>,
        // Per usage origin device, the highest seq the sender can serve
        // completely — its own contiguous `@usage:` coverage (compaction
        // only deletes refs below it). Sent only on the final `is_last`
        // batch: the receiver raises its `@usage:` cursors past compacted
        // holes once the whole stream is applied. Optional so older peers
        // (which ignore unknown fields) and older senders (field absent)
        // keep today's contiguous-only cursor advancement. KOS-302.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage_complete_through: Option<std::collections::HashMap<String, u64>>,
    },

    #[serde(rename = "sync_ack")]
    SyncAck {
        batch_id: String,
        accepted: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy_identity: Option<crate::sync_policy::PolicyIdentity>,
    },

    #[serde(rename = "live_change")]
    LiveChange {
        change_id: String,
        entity: SyncEntity,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy_identity: Option<crate::sync_policy::PolicyIdentity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin_device_id: Option<String>,
    },

    #[serde(rename = "live_ack")]
    LiveAck {
        change_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy_identity: Option<crate::sync_policy::PolicyIdentity>,
    },

    /// The durable inbox has committed the message. This does not mean that
    /// the entity has been applied. Sent only after receipt capability
    /// negotiation succeeds.
    #[serde(rename = "live_receipt_ack")]
    LiveReceiptAck {
        change_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        policy_identity: Option<crate::sync_policy::PolicyIdentity>,
    },

    #[serde(rename = "task_merge_batch")]
    TaskMergeBatch {
        batch: crate::task_merge_sync::TaskMergeBatch,
    },

    #[serde(rename = "task_merge_batch_ack")]
    TaskMergeBatchAck {
        batch_id: String,
        through_position: i64,
        policy_identity: crate::sync_policy::PolicyIdentity,
    },

    /// Refuses an incompatible protocol offer before the peer is admitted.
    /// Relay transports broadcast this frame and use both IDs for routing.
    #[serde(rename = "protocol_rejected")]
    ProtocolRejected {
        origin_device_id: String,
        target_device_id: String,
        reason: String,
        supported_protocol_versions: Vec<u32>,
        offered_protocol_versions: Vec<u32>,
    },

    /// KOS-369: the responder declined the consent prompt. Protocol-level
    /// rejection so the initiator shows «Подключение отклонено» instead of
    /// hanging; peers built before this variant can't parse it and simply
    /// get their connection closed.
    #[serde(rename = "pairing_rejected")]
    PairingRejected { device_id: String },

    /// Sent by the device that received a pairing request only after the
    /// user accepts it. The sender is still identified by the transport key;
    /// this field must match the Hello parked for that endpoint.
    #[serde(rename = "pairing_accepted")]
    PairingAccepted { device_id: String },

    /// Initiator's nonce for the mutual Iroh-identity proof used by direct
    /// WebSocket sessions before they exchange registry history or data.
    #[serde(rename = "registry_admission_start")]
    RegistryAdmissionStart {
        session_id: String,
        initiator_device_id: String,
        responder_device_id: String,
        initiator_nonce: String,
        protocol_version: u32,
        negotiated_capabilities: Vec<String>,
    },

    /// Responder's proof over the full negotiated handshake transcript.
    #[serde(rename = "registry_admission_proof")]
    RegistryAdmissionProof {
        session_id: String,
        responder_nonce: String,
        signer_device_id: String,
        signature: String,
    },

    /// Initiator's proof, completing mutual device identity verification.
    #[serde(rename = "registry_admission_confirm")]
    RegistryAdmissionConfirm {
        session_id: String,
        signer_device_id: String,
        signature: String,
    },

    /// Starts a bounded exchange of the append-only signed device registry history.
    #[serde(rename = "registry_sync_start")]
    RegistrySyncStart { session_id: String },

    /// One bounded page of the append-only signed device registry history.
    #[serde(rename = "registry_events_page")]
    RegistryEventsPage {
        session_id: String,
        page_index: u32,
        page_count: u32,
        events: Vec<crate::device_registry::RegistryEvent>,
    },

    /// Confirms that the complete registry projection for a session matches.
    #[serde(rename = "registry_sync_ready")]
    RegistrySyncReady { session_id: String, digest: String },

    /// Delivers a signed registry event after initial admission completed.
    #[serde(rename = "registry_event_update")]
    RegistryEventUpdate {
        session_id: String,
        event: crate::device_registry::RegistryEvent,
    },

    #[serde(rename = "peer_list")]
    PeerList { peers: Vec<PeerRecord> },

    #[serde(rename = "ping")]
    Ping { ts: u64 },

    #[serde(rename = "pong")]
    Pong { ts: u64 },

    /// P2P node-management request (v1 allowlist: `status` only). Never sent
    /// to a peer that did not negotiate the `mgmt_v1` capability — old peers
    /// drop unknown variants silently on deserialize.
    #[serde(rename = "mgmt_request")]
    MgmtRequest {
        request_id: String,
        target_device_id: String,
        origin_device_id: String,
        operation: String,
        params: MgmtParamsWire,
        /// Absolute unix-epoch milliseconds by which the origin stops
        /// waiting; receivers drop frames stale by more than the 60s hint.
        deadline_ms: u64,
    },

    /// Reply to a `mgmt_request`, correlated by (origin_device_id, request_id).
    #[serde(rename = "mgmt_response")]
    MgmtResponse {
        request_id: String,
        origin_device_id: String,
        target_device_id: String,
        result: MgmtResultWire,
    },
}

/// Closed parameter bag for management operations. v1 carries no parameters;
/// unknown fields are rejected so a future op cannot smuggle data past an
/// old peer's parser.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct MgmtParamsWire {}

/// The `status` operation payload: the target's own identity and its
/// authenticated peer set. Deliberately free of secrets — the CLI redacts
/// before printing anyway.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MgmtStatusWire {
    pub device_id: String,
    pub device_name: String,
    pub running: bool,
    pub peers: Vec<String>,
}

/// Closed result bag: either an `ok` payload or an error code string.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MgmtResultWire {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<MgmtStatusWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Serialization helpers
// ---------------------------------------------------------------------------

pub fn serialize_message(msg: &LanSyncMessage) -> String {
    match serde_json::to_string(msg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[kernel] serialize_message failed: {e}");
            String::new()
        }
    }
}

pub fn deserialize_message(raw: &str) -> Option<LanSyncMessage> {
    serde_json::from_str(raw).ok()
}

pub fn message_origin_device_id(msg: &LanSyncMessage) -> Option<String> {
    match msg {
        LanSyncMessage::Hello { device_id, .. }
        | LanSyncMessage::PairingRejected { device_id }
        | LanSyncMessage::PairingAccepted { device_id } => Some(device_id.clone()),
        LanSyncMessage::ProtocolRejected {
            origin_device_id, ..
        } => Some(origin_device_id.clone()),
        LanSyncMessage::VersionVector {
            origin_device_id, ..
        }
        | LanSyncMessage::SyncChanges {
            origin_device_id, ..
        }
        | LanSyncMessage::LiveChange {
            origin_device_id, ..
        } => origin_device_id.clone(),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// ID generation
// ---------------------------------------------------------------------------

pub fn generate_id() -> String {
    use rand::RngExt;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let mut rng = rand::rng();
    let random: String = (0..6)
        .map(|_| {
            let idx = rng.random_range(0..36);
            if idx < 10 {
                (b'0' + idx) as char
            } else {
                (b'a' + idx - 10) as char
            }
        })
        .collect();
    format!("{ts}-{random}")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mgmt_request_round_trips_through_the_wire_format() {
        let message = LanSyncMessage::MgmtRequest {
            request_id: "req-1".to_string(),
            target_device_id: "device-b".to_string(),
            origin_device_id: "device-a".to_string(),
            operation: "status".to_string(),
            params: MgmtParamsWire::default(),
            deadline_ms: 1_700_000_000_000,
        };
        let raw = serialize_message(&message);
        assert!(raw.contains("\"type\":\"mgmt_request\""), "{raw}");
        assert_eq!(deserialize_message(&raw), Some(message));
    }

    #[test]
    fn mgmt_response_round_trips_with_status_and_error_results() {
        let ok = LanSyncMessage::MgmtResponse {
            request_id: "req-1".to_string(),
            origin_device_id: "device-a".to_string(),
            target_device_id: "device-b".to_string(),
            result: MgmtResultWire {
                ok: true,
                status: Some(MgmtStatusWire {
                    device_id: "device-b".to_string(),
                    device_name: "B".to_string(),
                    running: true,
                    peers: vec!["device-a".to_string()],
                }),
                error: None,
            },
        };
        let raw = serialize_message(&ok);
        assert!(raw.contains("\"type\":\"mgmt_response\""), "{raw}");
        assert_eq!(deserialize_message(&raw), Some(ok));

        let err = LanSyncMessage::MgmtResponse {
            request_id: "req-2".to_string(),
            origin_device_id: "device-a".to_string(),
            target_device_id: "device-b".to_string(),
            result: MgmtResultWire {
                ok: false,
                status: None,
                error: Some("unauthorized".to_string()),
            },
        };
        assert_eq!(deserialize_message(&serialize_message(&err)), Some(err));
    }

    #[test]
    fn mgmt_params_reject_unknown_fields() {
        let raw = "{\"type\":\"mgmt_request\",\"request_id\":\"r\",\
                   \"target_device_id\":\"t\",\"origin_device_id\":\"o\",\
                   \"operation\":\"status\",\"params\":{\"smuggled\":true},\
                   \"deadline_ms\":1}";
        assert_eq!(deserialize_message(raw), None);
    }
}
