//! Origin-side pending-request map and target-side idempotency cache for the
//! management protocol. Kept free of `SyncSession` so the expiry and
//! duplicate-request semantics are unit-testable in isolation.

use std::time::Instant;

use tokio::sync::oneshot;

use super::*;

/// One in-flight origin request awaiting its response.
pub(crate) struct PendingMgmt {
    pub(crate) target: String,
    pub(crate) reply: oneshot::Sender<MgmtResultWire>,
    pub(crate) expires_at: Instant,
}

/// Origin-side correlation map, keyed by request_id. Expiry drops the
/// oneshot sender, which wakes the waiter as a cancellation (mapped to
/// `timeout`); a disconnect fails the entry with an explicit `peer_offline`
/// result instead.
#[derive(Default)]
pub(crate) struct MgmtPendingMap {
    entries: HashMap<String, PendingMgmt>,
}

impl MgmtPendingMap {
    pub(crate) fn insert(
        &mut self,
        request_id: String,
        target: String,
        reply: oneshot::Sender<MgmtResultWire>,
        now: Instant,
    ) {
        self.purge_expired(now);
        self.entries.insert(
            request_id,
            PendingMgmt {
                target,
                reply,
                expires_at: now + MGMT_DEADLINE,
            },
        );
    }

    pub(crate) fn remove(&mut self, request_id: &str) -> Option<PendingMgmt> {
        self.entries.remove(request_id)
    }

    pub(crate) fn purge_expired(&mut self, now: Instant) {
        self.entries.retain(|_, pending| pending.expires_at > now);
    }

    /// Fail every pending request addressed to `target` with `peer_offline`.
    pub(crate) fn fail_target(&mut self, target: &str) -> usize {
        let stale: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, pending)| pending.target == target)
            .map(|(request_id, _)| request_id.clone())
            .collect();
        let count = stale.len();
        for request_id in stale {
            if let Some(pending) = self.entries.remove(&request_id) {
                let _ = pending.reply.send(MgmtResultWire {
                    ok: false,
                    status: None,
                    payload: None,
                    error: Some("peer_offline".to_string()),
                    message: Some(format!("target {target} disconnected")),
                });
            }
        }
        count
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Target-side idempotency cache, keyed by (origin_device_id, request_id).
#[derive(Default)]
pub(crate) struct MgmtResponseCache {
    entries: HashMap<(String, String), (MgmtResultWire, Instant)>,
}

impl MgmtResponseCache {
    pub(crate) fn get(
        &mut self,
        origin: &str,
        request_id: &str,
        now: Instant,
    ) -> Option<MgmtResultWire> {
        self.entries
            .retain(|_, (_, stored_at)| *stored_at + MGMT_CACHE_TTL > now);
        self.entries
            .get(&(origin.to_string(), request_id.to_string()))
            .map(|(result, _)| result.clone())
    }

    pub(crate) fn insert(
        &mut self,
        origin: &str,
        request_id: &str,
        result: MgmtResultWire,
        now: Instant,
    ) {
        self.entries
            .retain(|_, (_, stored_at)| *stored_at + MGMT_CACHE_TTL > now);
        self.entries
            .insert((origin.to_string(), request_id.to_string()), (result, now));
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}
