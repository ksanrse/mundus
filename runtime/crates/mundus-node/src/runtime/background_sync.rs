//! The desktop-profile sync start: a background task that runs after the
//! control plane is up, so sync never gates the host binary's readiness and
//! failures are logged instead of failing startup. Carries the Engine's
//! dev-flow pairing-code print.

use std::sync::Arc;

use serde_json::json;
use tokio::task::JoinHandle;

use crate::config::NodeConfig;
use crate::control::ControlState;
use crate::host::MundusCoreHost;
use crate::profile::NodeProfile;
use crate::routes;
use crate::sync;

pub(crate) fn spawn_background_sync(
    config: &NodeConfig,
    profile: &NodeProfile,
    host: Arc<MundusCoreHost>,
    state: Arc<ControlState>,
    skip_env: &'static str,
) -> JoinHandle<()> {
    let config = config.clone();
    let profile = profile.clone();
    tokio::spawn(async move {
        if std::env::var(skip_env).as_deref() == Ok("1") {
            tracing::info!("{skip_env}=1 — sync start skipped");
            return;
        }
        if let Err(error) = start_background_sync(&config, &profile, &host, &state).await {
            tracing::warn!(
                %error,
                "sync start failed; Mundus Core ops continue, sync does not"
            );
        }
    })
}

async fn start_background_sync(
    config: &NodeConfig,
    profile: &NodeProfile,
    host: &Arc<MundusCoreHost>,
    state: &Arc<ControlState>,
) -> Result<(), String> {
    let peer_ticket = profile.peer_ticket(&config.data_dir)?;
    let boot_bind = sync::resolve_boot_bind(
        host,
        config.bind,
        &state.device_id,
        peer_ticket.is_some(),
        profile.firewall_hook.as_ref(),
    )
    .await?;
    let sync_port = sync::resolve_sync_port(&config.data_dir, boot_bind).await?;
    sync::start_sync(
        host,
        &state.device_id,
        &state.device_name,
        sync_port,
        peer_ticket,
        boot_bind,
        &profile.sync,
    )
    .await?;
    *state.boot_bind.lock().await = Some(boot_bind);
    tracing::info!(
        device_id = %state.device_id,
        device_name = ?state.device_name,
        "LAN sync started"
    );
    if let Some(ticket) = sync::own_pairing_ticket(host).await? {
        routes::update_lock_ticket(state, Some(ticket.envelope)).await?;
    }
    print_iroh_pairing_code_if_enabled(host).await;
    Ok(())
}

/// Dev-flow cross-network step (desktop profile): when iroh was requested
/// (`MUNDUS_IROH=1`), fetch our own pairing ticket from the service and
/// print it BIG and unmistakable to stderr so the dev can copy it into the
/// other machine's `MUNDUS_IROH_PEER_TICKET`. No-op (and cheap — no RPC
/// call) when iroh wasn't requested. Call only after the sync start returned
/// `Ok(())` — `sync.ticket` returns null until sync has actually started
/// with iroh selected.
async fn print_iroh_pairing_code_if_enabled(mundus_core: &MundusCoreHost) {
    let iroh_requested = engine_base::brand::env("IROH")
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if !iroh_requested {
        return;
    }
    match mundus_core.call("sync.ticket", json!({})).await {
        Ok(value) => match value.as_str() {
            Some(ticket) if !ticket.is_empty() => {
                let banner = "=".repeat(ticket.len().max(24) + 22);
                eprintln!("\n{banner}");
                eprintln!("=== IROH PAIRING CODE: {ticket} ===");
                eprintln!("{banner}\n");
            }
            _ => tracing::warn!(
                "MUNDUS_IROH set, but sync.ticket returned no ticket \
                 (sync did not select the iroh transport)"
            ),
        },
        Err(error) => {
            tracing::warn!(%error, "sync.ticket request failed");
        }
    }
}
