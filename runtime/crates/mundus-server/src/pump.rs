//! Background pairing-state pump.
//!
//! The `pair` CLI exits right after the kernel accepts the dial, so nothing
//! would observe the Manager's decision afterwards. This pump polls
//! `sync.snapshot` on a bounded interval for the life of the process and
//! persists the outcome of an outgoing pairing on its own:
//!
//! - `connected` → the peer ticket is written to
//!   `mundus-server-peer-ticket.json` (owner-only, atomic) so the next boot
//!   re-admits the peer without a fresh pairing;
//! - `declined` → the in-memory attempt is dropped and the previous peer
//!   ticket is KEPT — a failed replacement pairing must not destroy a
//!   working one;
//! - sync not running → the attempt is abandoned (the kernel does not
//!   resurrect one-shot pairing intents), previous peer state kept.
//!
//! The pump is shutdown-aware: it exits on the shutdown watch channel and is
//! joined before the ARK host is unwrapped.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::control::ControlState;
use crate::lock;

const POLL_INTERVAL: Duration = Duration::from_millis(500);

pub(crate) fn spawn(
    state: Arc<ControlState>,
    mut shutdown: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
                _ = tokio::time::sleep(POLL_INTERVAL) => {
                    if let Err(error) = pump_once(&state).await {
                        tracing::warn!(%error, "pairing-state pump step failed");
                        state
                            .set_last_error(format!("sync state poll failed: {error}"))
                            .await;
                    }
                }
            }
        }
    })
}

/// Wait for the pump to exit after the shutdown signal; abort it if it does
/// not finish within the deadline.
pub(crate) async fn stop(pump: JoinHandle<()>) -> Result<(), String> {
    match tokio::time::timeout(Duration::from_secs(5), pump).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => Err(format!("pairing-state pump task failed: {error}")),
        Err(_) => Err("pairing-state pump shutdown deadline elapsed".to_string()),
    }
}

async fn pump_once(state: &ControlState) -> Result<(), String> {
    let snapshot = state.ark.call("sync.snapshot", json!({})).await?;
    let running = snapshot
        .get("running")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let status = snapshot
        .get("outgoing_pairing")
        .and_then(|outgoing| outgoing.get("status"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let pending = state.pending_peer_ticket.lock().await.clone();
    let Some(ticket) = pending else {
        return Ok(());
    };
    match (running, status.as_deref()) {
        (true, Some("connected")) => {
            // Atomic owner-only write; replaces any previous ticket only now
            // that the replacement pairing actually succeeded.
            lock::write_peer_ticket(&state.config.data_dir, &ticket)?;
            *state.pending_peer_ticket.lock().await = None;
            tracing::info!("outgoing pairing connected; peer ticket persisted for the next boot");
        }
        (true, Some("declined")) => {
            *state.pending_peer_ticket.lock().await = None;
            state
                .set_last_error(
                    "pairing declined by the peer; previous peer state kept".to_string(),
                )
                .await;
            tracing::info!("outgoing pairing declined; previous peer ticket kept");
        }
        (false, _) => {
            // Sync was stopped under the attempt (operator action or test
            // op): the kernel will not resume a one-shot intent, so drop the
            // in-memory marker. The stored peer ticket stays untouched.
            *state.pending_peer_ticket.lock().await = None;
            tracing::info!(
                "sync stopped during an outgoing pairing; attempt dropped, peer ticket kept"
            );
        }
        _ => {}
    }
    Ok(())
}
