use super::super::{sealed, CommandClass, CommandContext, DbError, StoreReadQuery};
use ::domain::device_registry::{
    state::DeviceRegistry, DeviceId, RegistryHandshakeProof, RegistryHandshakeTranscript,
};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct VerifyRegistryHandshakeQuery {
    expected_signer: String,
    transcript: RegistryHandshakeTranscript,
    proof: RegistryHandshakeProof,
}

impl VerifyRegistryHandshakeQuery {
    pub(crate) fn new(
        expected_signer: String,
        transcript: RegistryHandshakeTranscript,
        proof: RegistryHandshakeProof,
    ) -> Self {
        Self {
            expected_signer,
            transcript,
            proof,
        }
    }
}

impl sealed::Sealed for VerifyRegistryHandshakeQuery {}

impl StoreReadQuery for VerifyRegistryHandshakeQuery {
    type Output = ();

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        super::serialized_weight(self)
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_sync_peer_or_system()?;
        let signer = DeviceId::parse(self.expected_signer)
            .map_err(|error| DbError::Invalid(error.to_string()))?;
        let registry = capabilities
            .device_registry()
            .registry()
            .map_err(DbError::Storage)?;
        let device = known_registry_device(&registry, &signer)?;
        let verifying_key = device
            .signing_public_key
            .verifying_key()
            .map_err(|error| DbError::Invalid(error.to_string()))?;
        self.proof
            .verify(&self.transcript, &signer, &verifying_key)
            .map_err(|error| DbError::Permission(error.to_string()))
    }
}

fn known_registry_device<'a>(
    registry: &'a DeviceRegistry,
    device_id: &DeviceId,
) -> Result<&'a ::domain::device_registry::DeviceRecord, DbError> {
    registry
        .device(device_id)
        .ok_or_else(|| DbError::Permission("device_registry_peer_unknown".into()))
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct SignPeerTicketQuery {
    local_device_id: String,
    ticket: String,
    issued_at_ms: u64,
}

impl SignPeerTicketQuery {
    pub(crate) fn new(local_device_id: String, ticket: String, issued_at_ms: u64) -> Self {
        Self {
            local_device_id,
            ticket,
            issued_at_ms,
        }
    }
}

impl sealed::Sealed for SignPeerTicketQuery {}

impl StoreReadQuery for SignPeerTicketQuery {
    type Output = ::domain::sync_contracts::wire::SignedPeerTicket;

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        super::serialized_weight(self)
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_sync_peer_or_system()?;
        let secret_hex = capabilities
            .sync()
            .sync_key_value("iroh.secret_key")
            .map_err(DbError::Storage)?
            .ok_or_else(|| DbError::Invalid("iroh.secret_key missing in sync_kv".into()))?;
        ::domain::sync_contracts::wire::sign_peer_ticket_with_hex_secret(
            &secret_hex,
            &self.local_device_id,
            &self.ticket,
            self.issued_at_ms,
        )
        .map_err(DbError::Invalid)
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct VerifyPeerTicketQuery {
    announcement: ::domain::sync_contracts::wire::SignedPeerTicket,
}

impl VerifyPeerTicketQuery {
    pub(crate) fn new(announcement: ::domain::sync_contracts::wire::SignedPeerTicket) -> Self {
        Self { announcement }
    }
}

impl sealed::Sealed for VerifyPeerTicketQuery {}

impl StoreReadQuery for VerifyPeerTicketQuery {
    type Output = ();

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        super::serialized_weight(self)
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_sync_peer_or_system()?;
        let signer = DeviceId::parse(self.announcement.device_id.clone())
            .map_err(|error| DbError::Invalid(error.to_string()))?;
        let registry = capabilities
            .device_registry()
            .registry()
            .map_err(DbError::Storage)?;
        let device = known_registry_device(&registry, &signer)?;
        if device.disabled_event_id.is_some() {
            return Err(DbError::Permission("device_registry_peer_disabled".into()));
        }
        let verifying_key = device
            .signing_public_key
            .verifying_key()
            .map_err(|error| DbError::Invalid(error.to_string()))?;
        ::domain::sync_contracts::wire::verify_peer_ticket(&verifying_key, &self.announcement)
            .map_err(DbError::Permission)
    }
}
