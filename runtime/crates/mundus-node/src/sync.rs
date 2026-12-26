//! Sync startup helpers: boot bind resolution, port allocation, the
//! `sync.start` call and our own pairing ticket. All operation names and
//! param shapes are the kernel's own.

use kernel::SyncBind;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

use crate::config::BindChoice;
use crate::device;
use crate::host::MundusCoreHost;
use crate::profile::{FirewallHook, SyncPolicy};

const KNOWN_PEERS_KEY: &str = "sync.peers";
const REMOVED_PEERS_KEY: &str = "sync.removed_peers";

/// Pure boot decision: all interfaces once sync is actually enabled (a
/// paired peer exists or a peer ticket is stored), loopback otherwise — the
/// same policy the Desktop Engine boots with.
pub(crate) fn boot_bind(sync_enabled: bool) -> SyncBind {
    if sync_enabled {
        SyncBind::AllInterfaces
    } else {
        SyncBind::Loopback
    }
}

/// Does the persisted `sync.peers` set contain a real pairing — a peer that
/// is neither us nor one the user explicitly disconnected?
pub(crate) fn has_paired_peers(
    known_peers_raw: Option<&str>,
    removed_peers_raw: Option<&str>,
    self_device_id: &str,
) -> bool {
    let known: Vec<Value> = known_peers_raw
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let removed: Vec<String> = removed_peers_raw
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    known.iter().any(|peer| {
        let device_id = peer.get("device_id").and_then(Value::as_str);
        device_id.is_some_and(|id| id != self_device_id && !removed.iter().any(|r| r == id))
    })
}

/// The bind pairing routes escalate to. Pairing is an explicit user action,
/// so it owns the escalation to all interfaces — exactly what the Manager
/// passes for `sync.pair.show`/`sync.pair.connect`. An explicit
/// `--bind loopback` keeps everything loopback (single-machine, tests).
pub(crate) fn pair_escalation_bind(choice: BindChoice) -> SyncBind {
    match choice {
        BindChoice::Loopback => SyncBind::Loopback,
        BindChoice::Auto | BindChoice::Lan => SyncBind::AllInterfaces,
    }
}

pub(crate) async fn resolve_boot_bind(
    mundus_core: &MundusCoreHost,
    choice: BindChoice,
    device_id: &str,
    has_peer_ticket: bool,
    firewall_hook: Option<&FirewallHook>,
) -> Result<SyncBind, String> {
    match choice {
        BindChoice::Loopback => Ok(SyncBind::Loopback),
        BindChoice::Lan => Ok(SyncBind::AllInterfaces),
        BindChoice::Auto => {
            // The desktop profile's privileged hook: a refreshed firewall
            // allow rule for this exe means the LAN bind is safe unconditionally.
            if let Some(hook) = firewall_hook {
                if hook().await {
                    return Ok(SyncBind::AllInterfaces);
                }
            }
            let known = get_sync_kv(mundus_core, KNOWN_PEERS_KEY).await;
            let removed = get_sync_kv(mundus_core, REMOVED_PEERS_KEY).await;
            Ok(boot_bind(
                has_paired_peers(known.as_deref(), removed.as_deref(), device_id)
                    || has_peer_ticket,
            ))
        }
    }
}

async fn get_sync_kv(mundus_core: &MundusCoreHost, key: &str) -> Option<String> {
    let value = mundus_core
        .call("kv.get", json!({ "key": key }))
        .await
        .ok()?;
    value.as_str().map(str::to_owned)
}

/// Allocate an ephemeral port on the bind address, released before
/// `sync.start` rebinds it.
pub(crate) async fn available_sync_port(bind: SyncBind) -> Result<u16, String> {
    let listener = TcpListener::bind(bind.ws_bind_addr(0))
        .await
        .map_err(|error| format!("failed to allocate sync port: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("failed to resolve sync port: {error}"))?
        .port();
    drop(listener);
    Ok(port)
}

/// Resolve the sync port for this boot: reuse the persisted port when one
/// is stored and still bindable, otherwise allocate a fresh ephemeral port
/// and persist it. A stable port keeps the iroh endpoint address — and
/// therefore every peer's stored ticket — valid across restarts; without it
/// a restarted loopback node (relays disabled, no discovery) is unreachable
/// at its old ticket forever.
pub(crate) async fn resolve_sync_port(
    data_dir: &std::path::Path,
    bind: SyncBind,
) -> Result<u16, String> {
    if let Some(persisted) = crate::lock::read_sync_port(data_dir) {
        // Confirm the persisted port is still free before committing to it.
        if TcpListener::bind(bind.ws_bind_addr(persisted))
            .await
            .is_ok()
        {
            return Ok(persisted);
        }
        tracing::warn!(
            port = persisted,
            "persisted sync port is no longer available; allocating a fresh one"
        );
    }
    let port = available_sync_port(bind).await?;
    crate::lock::write_sync_port(data_dir, port);
    Ok(port)
}

pub(crate) async fn start_sync(
    mundus_core: &Arc<MundusCoreHost>,
    device_id: &str,
    device_name: &str,
    sync_port: u16,
    peer_ticket: Option<String>,
    bind: SyncBind,
    policy: &SyncPolicy,
) -> Result<(), String> {
    // A custom iroh relay comes from the environment, never from argv (a URL
    // can embed credentials). Relay mode otherwise follows the bind inside
    // the kernel: loopback disables relays, all-interfaces uses the defaults.
    let iroh_relay_url = engine_base::brand::env("IROH_RELAY_URL");
    // The sync shared secret likewise stays out of argv; like the Desktop
    // Engine it is read from the environment when present.
    let auth_secret = engine_base::brand::env("AUTH_SECRET");
    // The iroh transport selection: the server always selects iroh; the
    // desktop profile keeps the Engine's MUNDUS_IROH env gate.
    let use_iroh = if policy.iroh_env_gate {
        !matches!(
            engine_base::brand::env("IROH").as_deref(),
            Some(flag) if flag == "0" || flag.eq_ignore_ascii_case("false")
        )
    } else {
        true
    };
    // The legacy relay transport env, read only by profiles that ever used
    // it (the Desktop Engine): it selects the relay transport when iroh is
    // gated off. Passing None is identical to omitting the params.
    let (relay_url, relay_api_key) = if policy.legacy_relay_env {
        (
            engine_base::brand::env("RELAY_URL"),
            engine_base::brand::env("RELAY_API_KEY"),
        )
    } else {
        (None, None)
    };
    mundus_core
        .call(
            "sync.start",
            json!({
                "space_id": device::resolve_space_id(),
                "device_id": device_id,
                "device_name": device_name,
                "app_version": engine_base::build_info::display_version(),
                "port": sync_port,
                "seed_addresses": null,
                "use_iroh": use_iroh,
                "bind": bind,
                "discovery_enabled": policy.discovery_enabled,
                "pairing_connect": false,
                "auth_secret": auth_secret,
                "iroh_peer_ticket": peer_ticket,
                "iroh_relay_url": iroh_relay_url,
                "relay_url": relay_url,
                "relay_api_key": relay_api_key,
            }),
        )
        .await?;
    Ok(())
}

pub(crate) struct OwnPairingTicket {
    pub(crate) envelope: String,
    pub(crate) public_key: String,
}

/// Our own iroh pairing ticket, resolved asynchronously after the transport
/// binds (relay homing can take a moment). `None` when no ticket appeared
/// within the bounded wait — the lock file is still written without one.
pub(crate) async fn own_pairing_ticket(
    mundus_core: &Arc<MundusCoreHost>,
) -> Result<Option<OwnPairingTicket>, String> {
    for _ in 0..100 {
        let value = mundus_core.call("sync.ticket", json!({})).await?;
        if let Some(ticket) = value.as_str().filter(|ticket| !ticket.is_empty()) {
            let address = kernel::iroh_transport::from_pairing_ticket(ticket)?;
            let envelope = domain::sync_contracts::pairing_ticket::encode_pairing_ticket(
                &domain::sync_contracts::pairing_ticket::PairingTicket::Iroh(ticket.to_string()),
            )?;
            return Ok(Some(OwnPairingTicket {
                envelope,
                public_key: address.id.to_string(),
            }));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{boot_bind, has_paired_peers, pair_escalation_bind};
    use crate::config::BindChoice;
    use kernel::SyncBind;

    #[test]
    fn sync_not_enabled_binds_loopback() {
        assert_eq!(boot_bind(false), SyncBind::Loopback);
        assert_eq!(boot_bind(true), SyncBind::AllInterfaces);
    }

    #[test]
    fn paired_peers_ignore_self_and_removed() {
        let known = serde_json::json!([
            {"device_id": "self", "device_name": "Me"},
            {"device_id": "laptop", "device_name": "Laptop"},
        ])
        .to_string();
        assert!(has_paired_peers(Some(&known), None, "self"));

        let removed = serde_json::json!(["laptop"]).to_string();
        assert!(!has_paired_peers(Some(&known), Some(&removed), "self"));

        let only_self = serde_json::json!([{ "device_id": "self" }]).to_string();
        assert!(!has_paired_peers(Some(&only_self), None, "self"));
        assert!(!has_paired_peers(None, None, "self"));
        assert!(!has_paired_peers(Some("not json"), None, "self"));
    }

    #[test]
    fn pairing_escalates_unless_loopback_was_pinned() {
        assert_eq!(
            pair_escalation_bind(BindChoice::Auto),
            SyncBind::AllInterfaces
        );
        assert_eq!(
            pair_escalation_bind(BindChoice::Lan),
            SyncBind::AllInterfaces
        );
        assert_eq!(
            pair_escalation_bind(BindChoice::Loopback),
            SyncBind::Loopback
        );
    }
}
