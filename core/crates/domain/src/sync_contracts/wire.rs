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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedPeerTicket {
    pub device_id: String,
    pub ticket: String,
    pub issued_at_ms: u64,
    pub signature: String,
}

pub fn peer_ticket_signing_payload(device_id: &str, issued_at_ms: u64, ticket: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(32 + device_id.len() + ticket.len());
    payload.extend_from_slice(b"mundus-peer-ticket-v1\0");
    payload.extend_from_slice(device_id.as_bytes());
    payload.push(0);
    payload.extend_from_slice(&issued_at_ms.to_be_bytes());
    payload.push(0);
    payload.extend_from_slice(ticket.as_bytes());
    payload
}

pub fn sign_peer_ticket(
    signing_key: &ed25519_dalek::SigningKey,
    device_id: &str,
    ticket: &str,
    issued_at_ms: u64,
) -> SignedPeerTicket {
    use ed25519_dalek::Signer;
    let payload = peer_ticket_signing_payload(device_id, issued_at_ms, ticket);
    let sig = signing_key.sign(&payload);
    SignedPeerTicket {
        device_id: device_id.to_owned(),
        ticket: ticket.to_owned(),
        issued_at_ms,
        signature: sig.to_bytes().iter().map(|b| format!("{b:02x}")).collect(),
    }
}

pub fn sign_peer_ticket_with_hex_secret(
    secret_hex: &str,
    device_id: &str,
    ticket: &str,
    issued_at_ms: u64,
) -> Result<SignedPeerTicket, String> {
    let hex = secret_hex.trim();
    if hex.len() != 64 {
        return Err("iroh secret key must be 32 hex bytes".to_string());
    }
    let mut bytes = [0u8; 32];
    for (idx, chunk) in hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let s = std::str::from_utf8(chunk)
            .map_err(|_| "iroh secret key is not valid utf-8".to_string())?;
        bytes[idx] = u8::from_str_radix(s, 16)
            .map_err(|_| "iroh secret key is not valid hex".to_string())?;
    }
    let signing_key = ed25519_dalek::SigningKey::from_bytes(&bytes);
    Ok(sign_peer_ticket(
        &signing_key,
        device_id,
        ticket,
        issued_at_ms,
    ))
}

pub fn verify_peer_ticket(
    verifying_key: &ed25519_dalek::VerifyingKey,
    announcement: &SignedPeerTicket,
) -> Result<(), String> {
    use ed25519_dalek::Verifier;
    let sig_hex = announcement.signature.trim();
    if sig_hex.len() != 128 {
        return Err("peer ticket signature must be 64 hex bytes".to_string());
    }
    let mut bytes = [0u8; 64];
    for (idx, chunk) in sig_hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let s = std::str::from_utf8(chunk)
            .map_err(|_| "peer ticket signature is not valid utf-8".to_string())?;
        bytes[idx] = u8::from_str_radix(s, 16)
            .map_err(|_| "peer ticket signature is not valid hex".to_string())?;
    }
    let sig = ed25519_dalek::Signature::from_bytes(&bytes);
    let payload = peer_ticket_signing_payload(
        &announcement.device_id,
        announcement.issued_at_ms,
        &announcement.ticket,
    );
    verifying_key
        .verify(&payload, &sig)
        .map_err(|_| "peer ticket signature verification failed".to_string())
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
            | LanSyncMessage::PeerTickets { .. }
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
