use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Bidirectional mapping between CRDT device IDs and opaque transport keys.
/// The concrete transport validates key syntax before calling this registry.
#[derive(Default)]
pub struct DeviceRegistry {
    by_endpoint: Mutex<HashMap<String, String>>,
    by_device: Mutex<HashMap<String, PeerBinding>>,
    /// Endpoints that became data-ready since the dial loop last asked.
    readied: Mutex<HashSet<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PeerBinding {
    endpoint: String,
    phase: PeerPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PeerPhase {
    Observed,
    Bound,
    DataReady,
}

impl DeviceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Записывает/перезаписывает маппинг для пары (transport_key, device_id).
    /// Перезапись поддержана осознанно: устройство может переподключиться с
    /// тем же transport key, но потенциально другим заявленным `device_id`
    /// (переименование) — последний `Hello` должен победить.
    pub fn insert(&self, endpoint_id: String, device_id: String) {
        let mut by_endpoint = self.by_endpoint.lock().unwrap_or_else(|e| e.into_inner());
        let mut by_device = self.by_device.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(previous_device_id) = by_endpoint.insert(endpoint_id.clone(), device_id.clone())
        {
            by_device.remove(&previous_device_id);
        }
        if let Some(previous_binding) = by_device.insert(
            device_id.clone(),
            PeerBinding {
                endpoint: endpoint_id.clone(),
                phase: PeerPhase::Observed,
            },
        ) {
            let previous_endpoint_id = previous_binding.endpoint;
            if previous_endpoint_id != endpoint_id {
                by_endpoint.remove(&previous_endpoint_id);
            }
        }
    }

    /// Accepts an unauthenticated Hello only when it cannot replace a bound
    /// endpoint or device mapping.
    pub fn insert_untrusted(&self, endpoint_id: String, device_id: String) -> bool {
        let by_endpoint = self.by_endpoint.lock().unwrap_or_else(|e| e.into_inner());
        let by_device = self.by_device.lock().unwrap_or_else(|e| e.into_inner());
        if by_endpoint.get(&endpoint_id) == Some(&device_id)
            && by_device
                .get(&device_id)
                .is_some_and(|binding| binding.endpoint == endpoint_id)
        {
            return true;
        }
        let is_bound = |id: &str| {
            by_device
                .get(id)
                .is_some_and(|binding| binding.phase != PeerPhase::Observed)
        };
        if by_endpoint
            .get(&endpoint_id)
            .is_some_and(|current| current != &device_id && is_bound(current))
            || by_device
                .get(&device_id)
                .is_some_and(|current| current.endpoint != endpoint_id && is_bound(&device_id))
        {
            return false;
        }
        drop(by_device);
        drop(by_endpoint);
        self.insert(endpoint_id, device_id);
        true
    }

    pub fn device_id_for(&self, endpoint_id: &str) -> Option<String> {
        self.by_endpoint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(endpoint_id)
            .cloned()
    }

    pub fn endpoint_id_for(&self, device_id: &str) -> Option<String> {
        self.by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device_id)
            .map(|binding| binding.endpoint.clone())
    }

    /// Binds an already authorized peer to its control channel.
    ///
    /// The caller matched `transport_public_key` against the *persisted* peer
    /// record, which makes it the authority; this map is only a cache. A
    /// closing connection clears the cache before the peer's next Hello lands,
    /// so a missing entry is re-established instead of failing the admission —
    /// that race used to drop a reconnecting peer. A peer the cache still maps
    /// to a *different* endpoint is a genuine identity change and is refused.
    pub fn bind_peer_for_control(&self, device_id: &str, transport_public_key: &str) -> bool {
        {
            let mut by_device = self.by_device.lock().unwrap_or_else(|e| e.into_inner());
            match by_device.get_mut(device_id) {
                Some(binding) if binding.endpoint == transport_public_key => {
                    binding.phase = PeerPhase::Bound;
                    return true;
                }
                Some(_) => return false,
                None => {}
            }
        }
        self.insert(transport_public_key.to_owned(), device_id.to_owned());
        let mut by_device = self.by_device.lock().unwrap_or_else(|e| e.into_inner());
        match by_device.get_mut(device_id) {
            Some(binding) if binding.endpoint == transport_public_key => {
                binding.phase = PeerPhase::Bound;
                true
            }
            _ => false,
        }
    }

    pub fn mark_data_ready(&self, device_id: &str, transport_public_key: &str) -> bool {
        let mut by_device = self.by_device.lock().unwrap_or_else(|e| e.into_inner());
        let Some(binding) = by_device.get_mut(device_id) else {
            return false;
        };
        if binding.endpoint != transport_public_key || binding.phase != PeerPhase::Bound {
            return false;
        }
        binding.phase = PeerPhase::DataReady;
        self.readied
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(transport_public_key.to_owned());
        true
    }

    /// Whether the endpoint has been data-ready since the previous call, even
    /// if it has been unbound or removed since.
    pub(super) fn take_readied(&self, endpoint_id: &str) -> bool {
        self.readied
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(endpoint_id)
    }

    pub fn is_data_ready_endpoint(&self, endpoint_id: &str) -> bool {
        self.by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|binding| binding.endpoint == endpoint_id && binding.phase == PeerPhase::DataReady)
    }

    /// The endpoint is the one a paired device was bound to, whether or not the
    /// registry exchange with it has finished.
    pub fn is_bound_endpoint(&self, endpoint_id: &str) -> bool {
        self.by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|binding| binding.endpoint == endpoint_id && binding.phase != PeerPhase::Observed)
    }

    /// Remove admission while retaining the endpoint mapping learned from Hello.
    pub fn unbind_peer(&self, device_id: &str) {
        if let Some(binding) = self
            .by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_mut(device_id)
        {
            binding.phase = PeerPhase::Observed;
        }
    }

    pub fn data_ready_endpoint(&self, device_id: &str) -> Option<String> {
        self.by_device
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device_id)
            .filter(|binding| binding.phase == PeerPhase::DataReady)
            .map(|binding| binding.endpoint.clone())
    }

    pub fn remove_endpoint(&self, endpoint_id: &str) {
        let mut by_endpoint = self.by_endpoint.lock().unwrap_or_else(|e| e.into_inner());
        let mut by_device = self.by_device.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(device_id) = by_endpoint.remove(endpoint_id) {
            by_device.remove(&device_id);
        }
    }
}

// ---------------------------------------------------------------------------
// IrohTransport
// ---------------------------------------------------------------------------
