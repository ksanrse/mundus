//! Pairing-derived authentication of the capability negotiation.
//!
//! Since the pairing flow, both sides persist a binding
//! `device_id ↔ iroh transport public key` (device-registry authorized key and
//! `sync.peer_transport_keys`), established under explicit user consent.
//! The iroh handshake proves the remote peer holds the private key of the
//! connection's transport public key, so a Hello whose connection key matches
//! the persisted binding for the claimed device id is mutually authenticated
//! by pairing-confirmed trust — no shared secret required.
//!
//! The peer's offer must also carry [`PAIRING_NEGOTIATION_AUTH_V1`]: only then
//! does the peer compute the same authenticated flag, so both sides always
//! agree on the negotiated capability set. Builds without the signal (older
//! peers, relay/WS transports) negotiate exactly like before, which keeps
//! pre-existing pairs working after a one-sided upgrade.

use super::*;

impl SyncSession {
    /// Whether the Hello from `device_id` over the connection keyed
    /// `transport_public_key` is authenticated by pairing-derived trust.
    /// Fails closed on every storage error and on any missing signal.
    pub(super) async fn pairing_negotiation_authenticated(
        &self,
        device_id: &str,
        transport_public_key: Option<&str>,
        remote_capabilities: Option<&[String]>,
    ) -> bool {
        // Only addressed peer sessions (iroh) carry pairing-bound transport
        // keys; the shared-relay transport has no such binding.
        if self.transport.session().is_none() {
            return false;
        }
        let Some(endpoint) = transport_public_key else {
            return false;
        };
        // The peer must implement pairing-derived negotiation auth too,
        // otherwise the two sides would compute different selections.
        let peer_signals = remote_capabilities.is_some_and(|capabilities| {
            capabilities
                .iter()
                .any(|id| id == PAIRING_NEGOTIATION_AUTH_V1)
        });
        if !peer_signals {
            return false;
        }
        // The connection key must match the pairing binding for the claimed
        // device id: the in-memory binding installed by `admit_transport_hello`
        // (which runs only after the persisted-key match or explicit consent),
        // or the persisted bindings themselves.
        if self
            .transport_keys
            .lock()
            .await
            .get(device_id)
            .is_some_and(|key| key == endpoint)
        {
            return true;
        }
        if let Ok(Some(key)) = self
            .storage
            .authorized_transport_public_key(device_id)
            .await
        {
            if key == endpoint {
                return true;
            }
        }
        matches!(
            crate::sync_server::load_peer_transport_keys(&self.storage).await,
            Ok(keys) if keys.get(device_id).is_some_and(|key| key == endpoint)
        )
    }
}

#[cfg(test)]
#[path = "negotiation_auth_tests.rs"]
mod tests;
