//! The composition contract between a binary root and the shared node
//! runtime ([`crate::runtime::run_config`] for a dedicated server process,
//! [`crate::runtime::begin`] for a host binary that embeds the node runtime,
//! such as the Desktop Engine).
//!
//! The server profile keeps the current `mundus-server` behavior unchanged;
//! the desktop profile carries the Engine's policy: its own data-dir gates,
//! its peer-ticket env source, its privileged firewall hook and a
//! background sync start that never gates Engine readiness.

use std::path::Path;
use std::sync::Arc;

use crate::lock;

/// Engine-side privileged check injected by the desktop root: may the sync
/// stack bind all interfaces this boot (the privileged service refreshed the
/// firewall allow rule for this exe)? The shared crate never talks to the
/// privileged service itself — the hook keeps that dependency engine-side.
pub type FirewallHook = Arc<
    dyn Fn() -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>> + Send + Sync,
>;

/// Where the boot peer ticket comes from.
#[derive(Clone, Debug)]
pub enum PeerTicketSource {
    /// `mundus-server-peer-ticket.json` in the data dir, written by the
    /// pairing pump after a completed outgoing pairing (server profile).
    StoredFile,
    /// An environment variable read through the brand prefix (desktop
    /// profile: `MUNDUS_IROH_PEER_TICKET`).
    Env(&'static str),
}

/// The `sync.start` parameter policy that differs per host binary.
#[derive(Clone, Debug)]
pub struct SyncPolicy {
    /// Read the `MUNDUS_IROH` env gate (`0`/`false` disables iroh) instead of
    /// always selecting the iroh transport. The server always selects iroh;
    /// the Desktop Engine has always honored the gate.
    pub iroh_env_gate: bool,
    /// The `discovery_enabled` param handed to `sync.start`. The server pins
    /// it off; the Desktop Engine always omitted the param, which the kernel
    /// defaults to on — the desktop profile passes that default explicitly.
    pub discovery_enabled: bool,
    /// Also pass the legacy relay-transport env (`MUNDUS_RELAY_URL` /
    /// `MUNDUS_RELAY_API_KEY`) through as `relay_url` / `relay_api_key`. Only
    /// the desktop profile ever read those; they select the legacy relay
    /// transport when `MUNDUS_IROH=0`.
    pub legacy_relay_env: bool,
}

/// How the sync start is sequenced against the control-plane bring-up.
#[derive(Clone, Debug)]
pub enum SyncStart {
    /// Inline, before the control listener binds: a sync-start failure fails
    /// the whole startup (server profile — current behavior).
    Inline,
    /// In a background task after the control plane is up: sync never gates
    /// the host binary's readiness and failures are logged, not fatal
    /// (desktop profile — the Engine's long-standing policy).
    Background {
        /// Env var that skips the sync start when set to `1`.
        skip_env: &'static str,
    },
}

/// Policy knobs that differ per host binary, independent of the run
/// parameters in [`crate::config::NodeConfig`].
#[derive(Clone)]
pub struct NodeProfile {
    /// Refuse a data dir that holds a Desktop Engine discovery lock
    /// (`engine.lock.json`): exactly one SQLite writer may own a data dir.
    /// The server profile refuses; the desktop engine must not refuse its
    /// own dir.
    pub refuse_desktop_dir: bool,
    /// Where the boot peer ticket comes from.
    pub peer_ticket_source: PeerTicketSource,
    /// Optional privileged firewall check for the boot bind (desktop only).
    pub firewall_hook: Option<FirewallHook>,
    /// `sync.start` parameter policy.
    pub sync: SyncPolicy,
    /// Sync-start sequencing against the control-plane bring-up.
    pub sync_start: SyncStart,
}

impl std::fmt::Debug for NodeProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeProfile")
            .field("refuse_desktop_dir", &self.refuse_desktop_dir)
            .field("peer_ticket_source", &self.peer_ticket_source)
            .field(
                "firewall_hook",
                &self.firewall_hook.as_ref().map(|_| "<hook>"),
            )
            .field("sync", &self.sync)
            .field("sync_start", &self.sync_start)
            .finish()
    }
}

impl NodeProfile {
    /// The `mundus-server` profile — current server behavior, unchanged.
    pub fn server() -> Self {
        Self {
            refuse_desktop_dir: true,
            peer_ticket_source: PeerTicketSource::StoredFile,
            firewall_hook: None,
            sync: SyncPolicy {
                iroh_env_gate: false,
                discovery_enabled: false,
                legacy_relay_env: false,
            },
            sync_start: SyncStart::Inline,
        }
    }

    /// The Desktop Engine profile: the node runtime embeds into the Engine
    /// process on the Engine's own data dir. The Engine keeps its own
    /// singleton, logging, `engine.lock.json` and Manager-facing API; the
    /// node runtime adds its own loopback control listener and
    /// `mundus-server.lock.json` (open question 1, option A incremental).
    ///
    /// `firewall_hook` is the Engine's privileged firewall-rule refresh;
    /// `skip_sync_env` is the env var that skips the sync start when set to
    /// `1` (`MUNDUS_SKIP_SYNC`).
    pub fn desktop(firewall_hook: FirewallHook, skip_sync_env: &'static str) -> Self {
        Self {
            refuse_desktop_dir: false,
            peer_ticket_source: PeerTicketSource::Env("IROH_PEER_TICKET"),
            firewall_hook: Some(firewall_hook),
            sync: SyncPolicy {
                iroh_env_gate: true,
                // The Engine always omitted `discovery_enabled`; the kernel
                // defaults it to true, so the desktop profile passes that
                // default explicitly instead of the server's pinned false.
                discovery_enabled: true,
                legacy_relay_env: true,
            },
            sync_start: SyncStart::Background {
                skip_env: skip_sync_env,
            },
        }
    }

    /// Read the boot peer ticket per the profile's source.
    pub fn peer_ticket(&self, data_dir: &Path) -> Result<Option<String>, String> {
        match &self.peer_ticket_source {
            PeerTicketSource::StoredFile => lock::read_peer_ticket(data_dir),
            PeerTicketSource::Env(suffix) => Ok(engine_base::brand::env(suffix)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NodeProfile, PeerTicketSource, SyncStart};

    #[test]
    fn server_profile_keeps_the_shipped_policy() {
        let profile = NodeProfile::server();
        assert!(profile.refuse_desktop_dir);
        assert!(matches!(
            profile.peer_ticket_source,
            PeerTicketSource::StoredFile
        ));
        assert!(profile.firewall_hook.is_none());
        assert!(!profile.sync.iroh_env_gate);
        assert!(!profile.sync.discovery_enabled);
        assert!(!profile.sync.legacy_relay_env);
        assert!(matches!(profile.sync_start, SyncStart::Inline));
    }

    #[test]
    fn desktop_profile_carries_the_engine_policy() {
        let hook: super::FirewallHook = std::sync::Arc::new(|| Box::pin(async { false }));
        let profile = NodeProfile::desktop(hook, "MUNDUS_SKIP_SYNC");
        assert!(!profile.refuse_desktop_dir);
        assert!(matches!(
            profile.peer_ticket_source,
            PeerTicketSource::Env("IROH_PEER_TICKET")
        ));
        assert!(profile.firewall_hook.is_some());
        assert!(profile.sync.iroh_env_gate);
        assert!(profile.sync.discovery_enabled);
        assert!(profile.sync.legacy_relay_env);
        assert!(matches!(
            profile.sync_start,
            SyncStart::Background {
                skip_env: "MUNDUS_SKIP_SYNC"
            }
        ));
    }
}
