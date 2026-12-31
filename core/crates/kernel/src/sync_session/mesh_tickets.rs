use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use ::domain::sync_contracts::protocol_negotiation::ProtocolCapability;
use ::domain::sync_contracts::wire::{LanSyncMessage, SignedPeerTicket};

use super::types::TAG;
use super::SyncSession;

const MAX_PEER_TICKET_ANNOUNCEMENTS: usize = 128;

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl SyncSession {
    /// Records our own resolved iroh pairing ticket, signs it with our
    /// `device_registry` Ed25519 key, and gossips it (along with any other
    /// known mesh peer tickets) to every currently data-ready peer.
    pub async fn set_local_ticket(&self, ticket: String) {
        let trimmed = ticket.trim();
        if trimmed.is_empty() {
            return;
        }
        let signed = match self
            .storage
            .sign_local_peer_ticket(&self.config.device_id, trimmed, now_unix_ms())
            .await
        {
            Ok(signed) => signed,
            Err(error) => {
                eprintln!("{TAG} failed to sign local peer ticket: {error}");
                return;
            }
        };
        *self.local_signed_ticket.lock().await = Some(signed);

        let peers = self.connected_mesh_capable_peers().await;
        for (peer_device_id, endpoint) in peers {
            self.send_mesh_peer_tickets_to_peer(&peer_device_id, &endpoint)
                .await;
        }
    }

    /// Adds a peer ticket directly to the live transport dial-pool without
    /// restarting the endpoint.
    pub fn add_peer_ticket(&self, ticket: &str) -> Result<(), String> {
        let session = self
            .transport
            .session()
            .ok_or_else(|| "adding a peer ticket requires a peer-session transport".to_owned())?;
        session.add_peer_ticket(ticket)
    }

    /// Loads all persisted, non-removed mesh peer tickets from `sync_kv`.
    pub async fn load_persisted_peer_tickets(&self) -> Vec<String> {
        let map = self.load_peer_tickets_map().await;
        let removed = self.load_removed_peer_ids().await;
        let mut tickets = Vec::new();
        for (device_id, ann) in map {
            if device_id == self.config.device_id || removed.contains(&device_id) {
                continue;
            }
            if matches!(
                self.storage.registry_device_is_enabled(&device_id).await,
                Ok(Some(false))
            ) {
                continue;
            }
            tickets.push(ann.ticket);
        }
        tickets
    }

    /// Starts dial-loops for every persisted, non-removed mesh peer ticket and
    /// every locally trusted dial ticket (accepted pairing codes and the stored
    /// boot ticket). The latter keep reconnecting to peers that never gossip a
    /// signed mesh ticket, e.g. devices paired before mesh tickets existed.
    pub async fn start_persisted_peer_dialers(&self) {
        let mut tickets = self.load_persisted_peer_tickets().await;
        let dial = self.load_peer_dial_tickets_map().await;
        if !dial.is_empty() {
            let removed = self.load_removed_peer_ids().await;
            let transport_keys = self
                .storage
                .load_peer_transport_keys()
                .await
                .unwrap_or_default();
            for (endpoint, ticket) in dial {
                if tickets.iter().any(|existing| existing == &ticket) {
                    continue;
                }
                if let Some((device_id, _)) =
                    transport_keys.iter().find(|(_, key)| *key == &endpoint)
                {
                    if removed.contains(device_id) {
                        continue;
                    }
                    if matches!(
                        self.storage.registry_device_is_enabled(device_id).await,
                        Ok(Some(false))
                    ) {
                        continue;
                    }
                }
                tickets.push(ticket);
            }
        }
        for ticket in tickets {
            if let Err(error) = self.add_peer_ticket(&ticket) {
                eprintln!("{TAG} skipped persisted peer ticket: {error}");
            }
        }
    }

    /// Persists a ticket the user explicitly paired with (entered pairing
    /// code or stored boot ticket) as a trusted dial target, keyed by its
    /// endpoint id. No peer signature is needed: the consent is local, and an
    /// older peer may never send a signed mesh ticket.
    pub async fn remember_peer_dial_ticket(&self, ticket: &str) {
        let trimmed = ticket.trim();
        let endpoint = match ::net::iroh::from_pairing_ticket(trimmed) {
            Ok(addr) => addr.id.to_string(),
            Err(error) => {
                eprintln!("{TAG} ignored invalid dial ticket: {error}");
                return;
            }
        };
        let mut map = self.load_peer_dial_tickets_map().await;
        if map.get(&endpoint).map(String::as_str) == Some(trimmed) {
            return;
        }
        map.insert(endpoint, trimmed.to_owned());
        self.store_peer_dial_tickets_map(&map).await;
    }

    /// A boot start that is not a pairing attempt replays a stored ticket
    /// (the server's peer-ticket file or the desktop env ticket): remember it
    /// so it survives a later pairing from the same data dir.
    pub async fn boot_ticket(&self, pairing_connect: bool, ticket: Option<&str>) {
        if !pairing_connect {
            if let Some(ticket) = ticket {
                self.remember_peer_dial_ticket(ticket).await;
            }
        }
    }

    /// Drops the locally trusted dial ticket for `endpoint`, when present.
    pub(super) async fn forget_peer_dial_ticket_for_endpoint(&self, endpoint: &str) {
        let mut map = self.load_peer_dial_tickets_map().await;
        if map.remove(endpoint).is_some() {
            self.store_peer_dial_tickets_map(&map).await;
        }
    }

    /// Sends our own signed ticket and all known mesh peer tickets to one
    /// newly data-ready peer (if that peer negotiated `MeshPeerTicketsV1`).
    pub(super) async fn send_mesh_peer_tickets_to_peer(
        &self,
        peer_device_id: &str,
        endpoint: &str,
    ) {
        if !self.peer_supports_mesh_tickets(peer_device_id).await {
            return;
        }
        let announcements = self.collect_mesh_announcements(Some(peer_device_id)).await;
        if announcements.is_empty() {
            return;
        }
        if let Err(error) = self
            .send_registry_control(endpoint, LanSyncMessage::PeerTickets { announcements })
            .await
        {
            eprintln!("{TAG} failed to send mesh peer tickets to {peer_device_id}: {error}");
        }
    }

    /// Verifies incoming signed peer-ticket announcements, pins each device's
    /// transport public key, persists the ticket for future boots, immediately
    /// adds it to the live iroh dial-pool, and forwards newly learned tickets
    /// to other connected peers.
    pub(super) async fn handle_peer_tickets(
        &self,
        from_device_id: &str,
        endpoint: &str,
        announcements: Vec<SignedPeerTicket>,
    ) {
        if !self.transport_key_matches(from_device_id, endpoint).await {
            return;
        }
        if !self.peer_supports_mesh_tickets(from_device_id).await {
            return;
        }
        if announcements.is_empty() {
            return;
        }

        let mut stored = self.load_peer_tickets_map().await;
        let removed = self.load_removed_peer_ids().await;
        let mut transport_keys = match self.storage.load_peer_transport_keys().await {
            Ok(keys) => keys,
            Err(error) => {
                eprintln!("{TAG} failed to load peer transport keys: {error}");
                return;
            }
        };

        let mut newly_learned: Vec<SignedPeerTicket> = Vec::new();
        let mut transport_keys_dirty = false;
        let mut tickets_dirty = false;

        for ann in announcements
            .into_iter()
            .take(MAX_PEER_TICKET_ANNOUNCEMENTS)
        {
            if ann.device_id.is_empty()
                || ann.device_id == self.config.device_id
                || removed.contains(&ann.device_id)
            {
                continue;
            }
            if stored
                .get(&ann.device_id)
                .is_some_and(|existing| existing.issued_at_ms >= ann.issued_at_ms)
            {
                continue;
            }
            if let Err(error) = self.storage.verify_peer_ticket(&ann).await {
                eprintln!(
                    "{TAG} ignored unverified mesh peer ticket for {}: {error}",
                    ann.device_id
                );
                continue;
            }
            let peer_endpoint = match ::net::iroh::from_pairing_ticket(&ann.ticket) {
                Ok(addr) => addr.id.to_string(),
                Err(error) => {
                    eprintln!(
                        "{TAG} ignored invalid mesh peer ticket for {}: {error}",
                        ann.device_id
                    );
                    continue;
                }
            };
            if transport_keys
                .get(&ann.device_id)
                .is_some_and(|existing| existing != &peer_endpoint)
            {
                eprintln!(
                    "{TAG} ignored conflicting transport key in mesh ticket for {}",
                    ann.device_id
                );
                continue;
            }
            if !transport_keys.contains_key(&ann.device_id) {
                transport_keys.insert(ann.device_id.clone(), peer_endpoint);
                transport_keys_dirty = true;
            }
            stored.insert(ann.device_id.clone(), ann.clone());
            tickets_dirty = true;
            newly_learned.push(ann);
        }

        if transport_keys_dirty {
            if let Err(error) = self
                .storage
                .store_peer_transport_keys(&transport_keys)
                .await
            {
                eprintln!("{TAG} failed to persist mesh peer transport keys: {error}");
                return;
            }
        }
        if tickets_dirty {
            self.store_peer_tickets_map(&stored).await;
        }

        if newly_learned.is_empty() {
            return;
        }

        if let Some(session) = self.transport.session() {
            for ann in &newly_learned {
                // If this mesh peer already connected a moment before its
                // gossiped ticket arrived and was parked awaiting consent,
                // accept it now that its signed registry identity is verified.
                let was_pending = self
                    .pending_pairing
                    .lock()
                    .await
                    .contains_key(&ann.device_id);
                if was_pending {
                    let _ = Box::pin(self.accept_pairing(&ann.device_id)).await;
                }
                if let Err(error) = session.add_peer_ticket(&ann.ticket) {
                    eprintln!(
                        "{TAG} failed to add mesh peer {} to dial pool: {error}",
                        ann.device_id
                    );
                }
            }
        }

        // Gossip newly learned tickets to all other connected mesh-capable peers.
        let other_peers = self.connected_mesh_capable_peers().await;
        for (peer_device_id, peer_endpoint) in other_peers {
            if peer_device_id == from_device_id {
                continue;
            }
            let forward: Vec<SignedPeerTicket> = newly_learned
                .iter()
                .filter(|ann| ann.device_id != peer_device_id)
                .cloned()
                .collect();
            if forward.is_empty() {
                continue;
            }
            if let Err(error) = self
                .send_registry_control(
                    &peer_endpoint,
                    LanSyncMessage::PeerTickets {
                        announcements: forward,
                    },
                )
                .await
            {
                eprintln!("{TAG} failed to forward mesh peer tickets to {peer_device_id}: {error}");
            }
        }
    }

    pub(super) async fn is_authenticated_peer(&self, device_id: &str) -> bool {
        self.peers
            .lock()
            .await
            .get(device_id)
            .is_some_and(|p| p.authenticated)
    }

    /// Removes persisted tickets and stops dial-loops for revoked/removed devices.
    pub(super) async fn remove_mesh_tickets(&self, device_ids: &[String]) {
        if device_ids.is_empty() {
            return;
        }
        let mut stored = self.load_peer_tickets_map().await;
        let mut changed = false;
        let session = self.transport.session();
        for device_id in device_ids {
            if let Some(removed) = stored.remove(device_id) {
                changed = true;
                if let (Some(session), Ok(addr)) =
                    (&session, ::net::iroh::from_pairing_ticket(&removed.ticket))
                {
                    let _ = session.remove_peer_endpoint(&addr.id.to_string());
                }
            }
        }
        if changed {
            self.store_peer_tickets_map(&stored).await;
        }
        let mut dial = self.load_peer_dial_tickets_map().await;
        let mut dial_changed = false;
        let transport_keys = self
            .storage
            .load_peer_transport_keys()
            .await
            .unwrap_or_default();
        for device_id in device_ids {
            if let Some(endpoint) = transport_keys.get(device_id) {
                if dial.remove(endpoint).is_some() {
                    dial_changed = true;
                    if let Some(session) = &session {
                        let _ = session.remove_peer_endpoint(endpoint);
                    }
                }
            }
        }
        if dial_changed {
            self.store_peer_dial_tickets_map(&dial).await;
        }
    }

    async fn peer_supports_mesh_tickets(&self, peer_device_id: &str) -> bool {
        self.peers
            .lock()
            .await
            .get(peer_device_id)
            .is_some_and(|peer| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::MeshPeerTicketsV1)
                    })
            })
    }

    async fn connected_mesh_capable_peers(&self) -> Vec<(String, String)> {
        let peers = self.peers.lock().await;
        let transport_keys = self.transport_keys.lock().await;
        peers
            .iter()
            .filter(|(_, peer)| {
                peer.authenticated
                    && peer.negotiated_protocol.as_ref().is_some_and(|protocol| {
                        protocol
                            .capabilities
                            .contains(&ProtocolCapability::MeshPeerTicketsV1)
                    })
            })
            .filter_map(|(device_id, _)| {
                transport_keys
                    .get(device_id)
                    .map(|endpoint| (device_id.clone(), endpoint.clone()))
            })
            .collect()
    }

    async fn collect_mesh_announcements(
        &self,
        exclude_device_id: Option<&str>,
    ) -> Vec<SignedPeerTicket> {
        let mut out = Vec::new();
        if let Some(local) = self.local_signed_ticket.lock().await.clone() {
            out.push(local);
        }
        let stored = self.load_peer_tickets_map().await;
        let removed = self.load_removed_peer_ids().await;
        for (device_id, ann) in stored {
            if Some(device_id.as_str()) == exclude_device_id
                || device_id == self.config.device_id
                || removed.contains(&device_id)
            {
                continue;
            }
            if matches!(
                self.storage.registry_device_is_enabled(&device_id).await,
                Ok(Some(false))
            ) {
                continue;
            }
            out.push(ann);
            if out.len() >= MAX_PEER_TICKET_ANNOUNCEMENTS {
                break;
            }
        }
        out
    }

    async fn load_peer_tickets_map(&self) -> HashMap<String, SignedPeerTicket> {
        self.storage.load_peer_tickets().await.unwrap_or_default()
    }

    async fn store_peer_tickets_map(&self, map: &HashMap<String, SignedPeerTicket>) {
        if let Err(error) = self.storage.store_peer_tickets(map).await {
            eprintln!("{TAG} failed to persist mesh peer tickets: {error}");
        }
    }

    async fn load_peer_dial_tickets_map(&self) -> HashMap<String, String> {
        self.storage
            .load_peer_dial_tickets()
            .await
            .unwrap_or_default()
    }

    async fn store_peer_dial_tickets_map(&self, map: &HashMap<String, String>) {
        if let Err(error) = self.storage.store_peer_dial_tickets(map).await {
            eprintln!("{TAG} failed to persist trusted peer dial tickets: {error}");
        }
    }

    async fn load_removed_peer_ids(&self) -> Vec<String> {
        self.storage
            .load_removed_peer_ids()
            .await
            .unwrap_or_default()
    }
}
