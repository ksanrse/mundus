use super::*;
use crate::replication_storage::{PeerIdentityBackend, RegistryPageApply};
use ::domain::sync_storage::PeerSyncPolicyPort;

#[async_trait::async_trait]
impl PeerSyncPolicyPort for SqliteStorageBackend {
    async fn accepted_policy_identity_for_peer(
        &self,
        peer_device_id: &str,
    ) -> Result<Option<::domain::sync_policy::PolicyIdentity>, String> {
        Ok(Some(
            self.load_accepted_peer_sync_policy(peer_device_id)
                .await?
                .map_or_else(
                    ::domain::sync_policy::default_sync_policy_identity,
                    |policy| policy.identity(),
                ),
        ))
    }
}

#[async_trait::async_trait]
impl PeerIdentityBackend for SqliteStorageBackend {
    async fn load_local_sync_profile(
        &self,
        local_device_id: &str,
    ) -> Result<Option<::domain::sync_policy::SyncProfile>, String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                crate::db::LoadSyncProfileForSyncQuery::new(local_device_id.to_owned()),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn accept_peer_sync_policy(
        &self,
        peer_device_id: &str,
        revision: i64,
        digest: &str,
        active: bool,
        rules: &[::domain::sync_policy::SyncProfileRule],
    ) -> Result<::domain::sync_policy::AcceptedPeerSyncPolicy, String> {
        self.db
            .accept_peer_sync_policy(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                crate::db::AcceptPeerSyncPolicyCommand::new(
                    peer_device_id.to_owned(),
                    revision,
                    digest.to_owned(),
                    active,
                    rules.to_vec(),
                ),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn load_accepted_peer_sync_policy(
        &self,
        peer_device_id: &str,
    ) -> Result<Option<::domain::sync_policy::AcceptedPeerSyncPolicy>, String> {
        self.db
            .query_with_store(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                crate::db::LoadAcceptedPeerSyncPolicyQuery::new(peer_device_id.to_owned()),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn sync_session_is_admitted(&self, peer_device_id: &str) -> Result<bool, String> {
        self.db
            .query_with_store(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                crate::db::RegistryPeerAdmissionQuery::new(peer_device_id.to_owned()),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn registry_device_is_enabled(
        &self,
        peer_device_id: &str,
    ) -> Result<Option<bool>, String> {
        self.db
            .query_with_store(
                CommandContext::sync_peer(peer_device_id.to_owned(), CommandClass::SyncLive),
                crate::db::RegistryDeviceEnabledQuery::new(peer_device_id.to_owned()),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn load_peer_transport_keys(
        &self,
    ) -> Result<std::collections::HashMap<String, String>, String> {
        Ok(
            load_progress_value(self, ::store::device_registry::PEER_TRANSPORT_KEYS_KEY)
                .await?
                .unwrap_or_default(),
        )
    }

    async fn store_peer_transport_keys(
        &self,
        keys: &std::collections::HashMap<String, String>,
    ) -> Result<(), String> {
        store_progress_value(
            self,
            ::store::device_registry::PEER_TRANSPORT_KEYS_KEY,
            keys,
        )
        .await
    }

    async fn enroll_paired_device(
        &self,
        local_device_id: &str,
        target_device_id: &str,
        transport_public_key: &str,
    ) -> Result<(), String> {
        self.db
            .enroll_paired_device(
                CommandContext::engine(),
                crate::db::EnrollPairedDeviceCommand::new(
                    local_device_id.to_owned(),
                    target_device_id.to_owned(),
                    transport_public_key.to_owned(),
                ),
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    async fn load_device_registry_events_page(
        &self,
        after_position: i64,
        high_watermark: Option<i64>,
        limit: usize,
    ) -> Result<(i64, usize, Vec<::domain::device_registry::RegistryEvent>), String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                crate::db::LoadRegistryEventsQuery::new(after_position, high_watermark, limit),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn apply_device_registry_events(
        &self,
        sender_device_id: &str,
        events: &[::domain::device_registry::RegistryEvent],
    ) -> Result<RegistryPageApply, String> {
        self.db
            .apply_registry_events(
                CommandContext::sync_peer(sender_device_id.to_owned(), CommandClass::SyncLive),
                crate::db::ApplyRegistryEventsCommand::new(
                    sender_device_id.to_owned(),
                    events.to_vec(),
                ),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn sign_registry_handshake(
        &self,
        local_device_id: &str,
        transcript: &::domain::device_registry::RegistryHandshakeTranscript,
    ) -> Result<::domain::device_registry::RegistryHandshakeProof, String> {
        self.db
            .sign_registry_handshake(
                CommandContext::engine(),
                local_device_id.to_owned(),
                transcript.clone(),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn verify_registry_handshake(
        &self,
        peer_device_id: &str,
        transcript: &::domain::device_registry::RegistryHandshakeTranscript,
        proof: &::domain::device_registry::RegistryHandshakeProof,
    ) -> Result<(), String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                crate::db::VerifyRegistryHandshakeQuery::new(
                    peer_device_id.to_owned(),
                    transcript.clone(),
                    proof.clone(),
                ),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn authorized_transport_public_key(
        &self,
        device_id: &str,
    ) -> Result<Option<String>, String> {
        self.db
            .query_with_store(
                CommandContext::sync_peer(device_id.to_owned(), CommandClass::SyncLive),
                AuthorizedTransportKeyQuery::new(device_id.to_owned()),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn sign_local_peer_ticket(
        &self,
        local_device_id: &str,
        ticket: &str,
        issued_at_ms: u64,
    ) -> Result<::domain::sync_contracts::wire::SignedPeerTicket, String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                crate::db::SignPeerTicketQuery::new(
                    local_device_id.to_owned(),
                    ticket.to_owned(),
                    issued_at_ms,
                ),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn verify_peer_ticket(
        &self,
        announcement: &::domain::sync_contracts::wire::SignedPeerTicket,
    ) -> Result<(), String> {
        self.db
            .query_with_store(
                CommandContext::sync_system(CommandClass::SyncLive),
                crate::db::VerifyPeerTicketQuery::new(announcement.clone()),
            )
            .await
            .map_err(|error| error.to_string())
    }

    async fn load_peer_tickets(
        &self,
    ) -> Result<
        std::collections::HashMap<String, ::domain::sync_contracts::wire::SignedPeerTicket>,
        String,
    > {
        Ok(
            load_progress_value(self, ::store::device_registry::PEER_TICKETS_KEY)
                .await?
                .unwrap_or_default(),
        )
    }

    async fn store_peer_tickets(
        &self,
        tickets: &std::collections::HashMap<
            String,
            ::domain::sync_contracts::wire::SignedPeerTicket,
        >,
    ) -> Result<(), String> {
        store_progress_value(self, ::store::device_registry::PEER_TICKETS_KEY, tickets).await
    }

    async fn load_peer_dial_tickets(
        &self,
    ) -> Result<std::collections::HashMap<String, String>, String> {
        Ok(
            load_progress_value(self, ::store::device_registry::PEER_DIAL_TICKETS_KEY)
                .await?
                .unwrap_or_default(),
        )
    }

    async fn store_peer_dial_tickets(
        &self,
        tickets: &std::collections::HashMap<String, String>,
    ) -> Result<(), String> {
        store_progress_value(
            self,
            ::store::device_registry::PEER_DIAL_TICKETS_KEY,
            tickets,
        )
        .await
    }
}
