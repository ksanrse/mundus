use std::collections::BTreeSet;

pub const SUPPORTED_PROTOCOL_VERSIONS: &[u32] = &[1];
pub const MAX_PROTOCOL_OFFER_VERSIONS: usize = 8;
pub const MAX_PROTOCOL_CAPABILITIES: usize = 32;
const MAX_CAPABILITY_ID_BYTES: usize = 64;

const DURABLE_RECEIPT_ACK_V1: &str = "durable_receipt_ack_v1";
const REGISTRY_HISTORY_V1: &str = "registry_history_v1";
const SELECTIVE_SYNC_POLICY_V1: &str = "selective_sync_policy_v1";
const POLICY_BOUND_DELIVERY_V1: &str = "policy_bound_delivery_v1";
const TASK_MERGE_BOOTSTRAP_V2: &str = "task_merge_bootstrap_v2";
const AUTOMERGE_SYNC_V1: &str = "automerge_sync_v1";
const MGMT_V1: &str = "mgmt_v1";
const CONTENT_FILES_V1: &str = "content_files_v1";
/// Handshake signal (not a `ProtocolCapability`): the sender authenticates
/// capability negotiation with pairing-derived transport trust — the iroh
/// connection key matched against the device-id binding persisted at pairing
/// — instead of a shared secret. Advertised only on addressed peer-session
/// Hellos. A receiver treats the negotiation as pairing-authenticated only
/// when the peer's offer carries this signal too, so both sides always
/// compute the same authenticated flag and never disagree about the
/// negotiated capability set (a build without the signal negotiates exactly
/// like before). Never selected: `ProtocolCapability::parse` rejects it.
pub const PAIRING_NEGOTIATION_AUTH_V1: &str = "pairing_negotiation_auth_v1";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ProtocolCapability {
    DurableReceiptAckV1,
    RegistryHistoryV1,
    SelectiveSyncPolicyV1,
    PolicyBoundDeliveryV1,
    TaskMergeBootstrapV2,
    AutomergeSyncV1,
    MgmtV1,
    ContentFilesV1,
}

impl ProtocolCapability {
    pub fn wire_id(self) -> &'static str {
        match self {
            Self::DurableReceiptAckV1 => DURABLE_RECEIPT_ACK_V1,
            Self::RegistryHistoryV1 => REGISTRY_HISTORY_V1,
            Self::SelectiveSyncPolicyV1 => SELECTIVE_SYNC_POLICY_V1,
            Self::PolicyBoundDeliveryV1 => POLICY_BOUND_DELIVERY_V1,
            Self::TaskMergeBootstrapV2 => TASK_MERGE_BOOTSTRAP_V2,
            Self::AutomergeSyncV1 => AUTOMERGE_SYNC_V1,
            Self::MgmtV1 => MGMT_V1,
            Self::ContentFilesV1 => CONTENT_FILES_V1,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            DURABLE_RECEIPT_ACK_V1 => Some(Self::DurableReceiptAckV1),
            REGISTRY_HISTORY_V1 => Some(Self::RegistryHistoryV1),
            SELECTIVE_SYNC_POLICY_V1 => Some(Self::SelectiveSyncPolicyV1),
            POLICY_BOUND_DELIVERY_V1 => Some(Self::PolicyBoundDeliveryV1),
            TASK_MERGE_BOOTSTRAP_V2 => Some(Self::TaskMergeBootstrapV2),
            AUTOMERGE_SYNC_V1 => Some(Self::AutomergeSyncV1),
            MGMT_V1 => Some(Self::MgmtV1),
            CONTENT_FILES_V1 => Some(Self::ContentFilesV1),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProtocolOffer {
    pub preferred_version: u32,
    pub supported_versions: BTreeSet<u32>,
    pub supported_capabilities: BTreeSet<String>,
}

impl ProtocolOffer {
    pub fn current(include_capabilities: bool) -> Self {
        Self {
            preferred_version: SUPPORTED_PROTOCOL_VERSIONS[0],
            supported_versions: SUPPORTED_PROTOCOL_VERSIONS.iter().copied().collect(),
            supported_capabilities: if include_capabilities {
                BTreeSet::from([DURABLE_RECEIPT_ACK_V1.to_owned()])
            } else {
                BTreeSet::new()
            },
        }
    }

    pub fn current_with_registry_history(include_capabilities: bool) -> Self {
        let mut offer = Self::current(include_capabilities);
        if include_capabilities {
            offer
                .supported_capabilities
                .insert(REGISTRY_HISTORY_V1.to_owned());
            offer
                .supported_capabilities
                .insert(SELECTIVE_SYNC_POLICY_V1.to_owned());
            offer
                .supported_capabilities
                .insert(POLICY_BOUND_DELIVERY_V1.to_owned());
        }
        offer
    }

    /// Opts into the task merge wire protocol. Keep this explicit until every
    /// local task mutation and snapshot delivery path is merge-safe.
    pub fn with_task_merge_bootstrap_v2(mut self) -> Self {
        self.supported_capabilities
            .insert(TASK_MERGE_BOOTSTRAP_V2.to_owned());
        self
    }

    /// Opts into the Automerge CRDT sync wire protocol (`am_hello` /
    /// `am_changes` / `am_ack`). Gated by `capabilities_authenticated`.
    pub fn with_content_files_v1(mut self) -> Self {
        self.supported_capabilities
            .insert(CONTENT_FILES_V1.to_owned());
        self
    }

    pub fn with_automerge_sync_v1(mut self) -> Self {
        self.supported_capabilities
            .insert(AUTOMERGE_SYNC_V1.to_owned());
        self
    }

    /// Opts into the P2P node-management wire protocol (`mgmt_request` /
    /// `mgmt_response` frames). Like every capability except registry
    /// history, `mgmt_v1` is only *selected* when the capability negotiation
    /// is HMAC-authenticated — see `negotiate_protocol`. The opt-in itself is
    /// subject to the `MUNDUS_DISABLE_MGMT=1` test gate so acceptance
    /// scenarios can run a target that refuses management frames; production
    /// never sets it.
    pub fn with_mgmt_v1(mut self) -> Self {
        if std::env::var("MUNDUS_DISABLE_MGMT").ok().as_deref() != Some("1") {
            self.supported_capabilities.insert(MGMT_V1.to_owned());
        }
        self
    }

    /// Advertises pairing-derived negotiation authentication on an addressed
    /// peer-session offer. Signalling only — see [`PAIRING_NEGOTIATION_AUTH_V1`].
    pub fn with_pairing_negotiation_auth(mut self) -> Self {
        self.supported_capabilities
            .insert(PAIRING_NEGOTIATION_AUTH_V1.to_owned());
        self
    }

    pub fn new(
        preferred_version: u32,
        supported_versions: Option<&[u32]>,
        supported_capabilities: Option<&[String]>,
    ) -> Result<Self, ProtocolNegotiationError> {
        let versions = match supported_versions {
            Some(values) => {
                if values.is_empty() || values.len() > MAX_PROTOCOL_OFFER_VERSIONS {
                    return Err(ProtocolNegotiationError::InvalidVersionOffer);
                }
                let versions = values.iter().copied().collect::<BTreeSet<_>>();
                if versions.len() != values.len()
                    || versions.contains(&0)
                    || !versions.contains(&preferred_version)
                {
                    return Err(ProtocolNegotiationError::InvalidVersionOffer);
                }
                versions
            }
            None if preferred_version != 0 => BTreeSet::from([preferred_version]),
            None => return Err(ProtocolNegotiationError::InvalidVersionOffer),
        };

        let mut capabilities = BTreeSet::new();
        if let Some(values) = supported_capabilities {
            if values.len() > MAX_PROTOCOL_CAPABILITIES {
                return Err(ProtocolNegotiationError::InvalidCapabilityOffer);
            }
            for value in values {
                if value.is_empty()
                    || value.len() > MAX_CAPABILITY_ID_BYTES
                    || !value.bytes().all(|byte| {
                        byte.is_ascii_lowercase()
                            || byte.is_ascii_digit()
                            || byte == b'_'
                            || byte == b'.'
                            || byte == b'-'
                    })
                    || !capabilities.insert(value.clone())
                {
                    return Err(ProtocolNegotiationError::InvalidCapabilityOffer);
                }
            }
        }

        Ok(Self {
            preferred_version,
            supported_versions: versions,
            supported_capabilities: capabilities,
        })
    }

    fn canonical_versions(&self) -> Vec<u32> {
        self.supported_versions.iter().copied().collect()
    }

    pub fn version_ids(&self) -> Vec<u32> {
        self.canonical_versions()
    }

    fn canonical_capabilities(&self) -> Vec<String> {
        self.supported_capabilities.iter().cloned().collect()
    }

    pub fn capability_ids(&self) -> Vec<String> {
        self.canonical_capabilities()
    }

    pub fn selected_capability_ids(&self, other: &Self) -> Vec<String> {
        self.supported_capabilities
            .intersection(&other.supported_capabilities)
            .filter(|id| ProtocolCapability::parse(id).is_some())
            .cloned()
            .collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NegotiatedProtocol {
    pub version: u32,
    pub capabilities: BTreeSet<ProtocolCapability>,
}

pub struct ProtocolSelectionTranscript<'a> {
    pub space_id: &'a str,
    pub initiator_device_id: &'a str,
    pub responder_device_id: &'a str,
    pub initiator_nonce: &'a str,
    pub responder_nonce: &'a str,
    pub initiator_offer: &'a ProtocolOffer,
    pub responder_offer: &'a ProtocolOffer,
    pub selection: &'a NegotiatedProtocol,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolNegotiationError {
    InvalidVersionOffer,
    InvalidCapabilityOffer,
    NoCommonVersion,
    InvalidSelection,
    InvalidSelectionProof,
    MissingRegistryHistory,
}

impl ProtocolNegotiationError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidVersionOffer => "invalid_version_offer",
            Self::InvalidCapabilityOffer => "invalid_capability_offer",
            Self::NoCommonVersion => "upgrade_required",
            Self::InvalidSelection => "invalid_protocol_selection",
            Self::InvalidSelectionProof => "invalid_protocol_selection_proof",
            Self::MissingRegistryHistory => "upgrade_required_registry_history",
        }
    }
}

/// Validates the responder half of a Hello exchange. A response without any
/// negotiation fields is a legacy v1 peer and has no semantic capabilities.
#[allow(clippy::too_many_arguments)]
pub fn validate_protocol_selection(
    local_offer: &ProtocolOffer,
    selected_version: u32,
    remote_versions: Option<&[u32]>,
    remote_capabilities: Option<&[String]>,
    selected_capabilities: Option<&[String]>,
    secret: Option<&str>,
    space_id: &str,
    initiator_device_id: &str,
    responder_device_id: &str,
    initiator_nonce: Option<&str>,
    responder_nonce: Option<&str>,
    selection_hmac: Option<&str>,
) -> Result<NegotiatedProtocol, ProtocolNegotiationError> {
    if remote_versions.is_none()
        && remote_capabilities.is_none()
        && selected_capabilities.is_none()
        && selection_hmac.is_none()
    {
        if local_offer.supported_versions.contains(&selected_version)
            && SUPPORTED_PROTOCOL_VERSIONS.contains(&selected_version)
        {
            return Ok(NegotiatedProtocol {
                version: selected_version,
                capabilities: BTreeSet::new(),
            });
        }
        return Err(ProtocolNegotiationError::NoCommonVersion);
    }

    let remote_offer = ProtocolOffer::new(selected_version, remote_versions, remote_capabilities)?;
    let response_capabilities =
        selected_capabilities.ok_or(ProtocolNegotiationError::InvalidSelection)?;
    if response_capabilities.len() > MAX_PROTOCOL_CAPABILITIES
        || response_capabilities.iter().any(|id| {
            id.is_empty()
                || id.len() > MAX_CAPABILITY_ID_BYTES
                || !id.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || byte == b'_'
                        || byte == b'.'
                        || byte == b'-'
                })
        })
    {
        return Err(ProtocolNegotiationError::InvalidCapabilityOffer);
    }
    let response_set = response_capabilities
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    if response_set.len() != response_capabilities.len() {
        return Err(ProtocolNegotiationError::InvalidSelection);
    }

    let selection = match (secret, selection_hmac) {
        (Some(secret), Some(proof)) => {
            let (Some(initiator_nonce), Some(responder_nonce)) = (initiator_nonce, responder_nonce)
            else {
                return Err(ProtocolNegotiationError::InvalidSelectionProof);
            };
            let selection = negotiate_protocol(local_offer, &remote_offer, true)?;
            let transcript = ProtocolSelectionTranscript {
                space_id,
                initiator_device_id,
                responder_device_id,
                initiator_nonce,
                responder_nonce,
                initiator_offer: local_offer,
                responder_offer: &remote_offer,
                selection: &selection,
            };
            if !verify_negotiation_selection_hmac(secret, &transcript, proof) {
                return Err(ProtocolNegotiationError::InvalidSelectionProof);
            }
            selection
        }
        (None, Some(_)) => return Err(ProtocolNegotiationError::InvalidSelectionProof),
        (_, None) => negotiate_protocol(local_offer, &remote_offer, false)?,
    };

    if selection.version != selected_version
        || response_set
            != selection
                .capabilities
                .iter()
                .map(|capability| capability.wire_id().to_owned())
                .collect::<BTreeSet<_>>()
    {
        return Err(ProtocolNegotiationError::InvalidSelection);
    }
    Ok(selection)
}

pub fn negotiate_protocol(
    local: &ProtocolOffer,
    remote: &ProtocolOffer,
    capabilities_authenticated: bool,
) -> Result<NegotiatedProtocol, ProtocolNegotiationError> {
    let version = local
        .supported_versions
        .intersection(&remote.supported_versions)
        .copied()
        .filter(|version| SUPPORTED_PROTOCOL_VERSIONS.contains(version))
        .max()
        .ok_or(ProtocolNegotiationError::NoCommonVersion)?;

    let common = local
        .supported_capabilities
        .intersection(&remote.supported_capabilities);
    // Registry and content file support only select a wire flow; data still
    // stays closed until signed history is verified. The durable receipt capability
    // changes persistence guarantees and remains HMAC-authenticated.
    let mut capabilities = common
        .filter_map(|id| ProtocolCapability::parse(id))
        .filter(|capability| {
            matches!(
                capability,
                ProtocolCapability::RegistryHistoryV1 | ProtocolCapability::ContentFilesV1
            ) || capabilities_authenticated
        })
        .collect::<BTreeSet<_>>();
    if !capabilities_authenticated {
        capabilities.remove(&ProtocolCapability::DurableReceiptAckV1);
    }
    if !capabilities.contains(&ProtocolCapability::SelectiveSyncPolicyV1) {
        capabilities.remove(&ProtocolCapability::PolicyBoundDeliveryV1);
    }

    Ok(NegotiatedProtocol {
        version,
        capabilities,
    })
}

pub fn compute_negotiation_offer_hmac(
    secret: &str,
    space_id: &str,
    device_id: &str,
    nonce: &str,
    offer: &ProtocolOffer,
) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"sync-v1:negotiation-offer\0");
    push_field(&mut bytes, space_id.as_bytes());
    push_field(&mut bytes, device_id.as_bytes());
    push_field(&mut bytes, nonce.as_bytes());
    push_offer(&mut bytes, offer);
    super::auth::hmac_sha256_hex(secret.as_bytes(), &bytes)
}

pub fn verify_negotiation_offer_hmac(
    secret: &str,
    space_id: &str,
    device_id: &str,
    nonce: &str,
    offer: &ProtocolOffer,
    provided_hmac: &str,
) -> bool {
    let expected = compute_negotiation_offer_hmac(secret, space_id, device_id, nonce, offer);
    super::auth::constant_time_eq(expected.as_bytes(), provided_hmac.as_bytes())
}

pub fn compute_negotiation_selection_hmac(
    secret: &str,
    transcript: &ProtocolSelectionTranscript<'_>,
) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"sync-v1:negotiation-selection\0");
    push_field(&mut bytes, transcript.space_id.as_bytes());
    push_field(&mut bytes, transcript.initiator_device_id.as_bytes());
    push_field(&mut bytes, transcript.responder_device_id.as_bytes());
    push_field(&mut bytes, transcript.initiator_nonce.as_bytes());
    push_field(&mut bytes, transcript.responder_nonce.as_bytes());
    push_offer(&mut bytes, transcript.initiator_offer);
    push_offer(&mut bytes, transcript.responder_offer);
    bytes.extend_from_slice(&transcript.selection.version.to_be_bytes());
    let mut capabilities = transcript
        .selection
        .capabilities
        .iter()
        .map(|capability| capability.wire_id())
        .collect::<Vec<_>>();
    capabilities.sort_unstable();
    push_count(&mut bytes, capabilities.len());
    for capability in capabilities {
        push_field(&mut bytes, capability.as_bytes());
    }
    super::auth::hmac_sha256_hex(secret.as_bytes(), &bytes)
}

pub fn verify_negotiation_selection_hmac(
    secret: &str,
    transcript: &ProtocolSelectionTranscript<'_>,
    provided_hmac: &str,
) -> bool {
    let expected = compute_negotiation_selection_hmac(secret, transcript);
    super::auth::constant_time_eq(expected.as_bytes(), provided_hmac.as_bytes())
}

fn push_offer(bytes: &mut Vec<u8>, offer: &ProtocolOffer) {
    bytes.extend_from_slice(&offer.preferred_version.to_be_bytes());
    let versions = offer.canonical_versions();
    push_count(bytes, versions.len());
    for version in versions {
        bytes.extend_from_slice(&version.to_be_bytes());
    }
    let capabilities = offer.canonical_capabilities();
    push_count(bytes, capabilities.len());
    for capability in capabilities {
        push_field(bytes, capability.as_bytes());
    }
}

fn push_count(bytes: &mut Vec<u8>, count: usize) {
    bytes.extend_from_slice(&(count as u32).to_be_bytes());
}

fn push_field(bytes: &mut Vec<u8>, value: &[u8]) {
    push_count(bytes, value.len());
    bytes.extend_from_slice(value);
}

#[cfg(test)]
#[path = "negotiation/tests.rs"]
mod tests;
