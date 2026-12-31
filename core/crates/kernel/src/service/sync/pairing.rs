//! Pairing — the two explicit "turn sync on" transitions:
//! entering a peer's code and showing our own. Both escalate a
//! loopback-bound runtime to `AllInterfaces` and the iroh transport; the
//! restart lives here so the firewall prompt is owned by a user action, not
//! by boot.

use std::time::Duration;

use super::*;

/// Restart params for the explicit "turn sync on" transitions: both force
/// the iroh transport (pairing codes are iroh tickets) and the
/// all-interfaces bind — a loopback endpoint can neither reach a remote
/// ticket nor hand out one that remote devices can reach (it would
/// advertise 127.0.0.1). The escalation is also the moment the Windows
/// firewall prompt legitimately appears for an unprivileged Engine.
pub(crate) fn lan_opt_in_params(
    runtime: &SyncRuntime,
    peer_ticket: Option<String>,
    bind: SyncBind,
) -> SyncStartParams {
    let mut params = runtime.start_params.clone();
    params.use_iroh = true;
    params.iroh_peer_ticket = peer_ticket;
    params.bind = bind;
    params
}

pub(crate) fn build_pairing_restart_params(
    runtime: &SyncRuntime,
    pairing_code: &str,
    bind: SyncBind,
) -> SyncStartParams {
    let mut params = lan_opt_in_params(runtime, Some(pairing_code.trim().to_string()), bind);
    params.pairing_connect = true;
    params
}

/// Stop the running sync and restart it with `params`; on failure restore
/// `restore`. Shared by `connect_with_pairing_code` and `show_pairing_code`.
async fn restart_sync_with_restore(
    state: &Arc<ServiceState>,
    params: SyncStartParams,
    restore: SyncStartParams,
    op_name: &str,
) -> Result<Value, String> {
    handle_stop_sync(state).await;
    match handle_start_sync_with_params(state, params).await {
        Ok(result) => Ok(result),
        Err(err) => {
            if let Err(restore_err) = handle_start_sync_with_params(state, restore).await {
                return Err(format!(
                    "{op_name} failed: {err}; restoring previous sync also failed: {restore_err}"
                ));
            }
            Err(format!("{op_name} failed: {err}; previous sync restored"))
        }
    }
}

/// entering a code kicks off an *asynchronous* pairing attempt.
/// The RPC answers `pending` right after the sync restart — the outcome
/// (the other human pressing «Принять»/«Отклонить») is reported through
/// `get_sync_snapshot` as `outgoing_pairing`. A blocking wait here stalled
/// the sequential service worker and still could not span a human
/// decision.
pub(crate) async fn handle_connect_with_pairing_code(
    state: &Arc<ServiceState>,
    pairing_code: String,
    bind: SyncBind,
) -> Result<Value, String> {
    let code = pairing_code.trim();
    if code.is_empty() {
        return Err("pairing code is empty".to_string());
    }
    // Validate before touching the running sync: a malformed code used to
    // tear sync down and restore it for nothing.
    let expected_endpoint = ::net::iroh::from_pairing_ticket(code)
        .map_err(|err| format!("invalid pairing code: {err}"))?
        .id
        .to_string();

    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };

    // When iroh is already running on the requested bind, add the new peer
    // ticket directly to the live dial pool instead of tearing down existing
    // peer connections.
    if runtime.start_params.use_iroh && runtime.start_params.bind == bind {
        if let Some(relay) = runtime.relay.as_ref() {
            relay
                .begin_outgoing_pairing(expected_endpoint.clone(), code.to_string())
                .await;
            relay.add_peer_ticket(code)?;
            return Ok(json!({
                "status": "pending",
                "endpoint": expected_endpoint,
            }));
        }
    }

    let restart_params = build_pairing_restart_params(&runtime, code, bind);
    let restore_params = runtime.start_params.clone();

    // `handle_start_sync` marks the dialed endpoint as the outgoing pairing
    // before the transport starts dialing — a responder Hello arriving
    // during the first connect attempt must already be recognized as
    // consented.
    restart_sync_with_restore(state, restart_params, restore_params, "sync.pair.connect").await?;

    Ok(json!({
        "status": "pending",
        "endpoint": expected_endpoint,
    }))
}

/// «Принять» on the receiving side: authenticate and persist the pending
/// device exactly like a fresh pairing.
pub(crate) async fn handle_accept_pairing(
    state: &Arc<ServiceState>,
    device_id: String,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };
    let relay = runtime
        .relay
        .as_ref()
        .ok_or_else(|| "pairing requires the iroh transport".to_string())?;
    let peer = relay.accept_pairing(device_id.trim()).await?;
    Ok(json!({
        "status": "connected",
        "device_id": peer.device_id,
        "device_name": peer.device_name,
    }))
}

/// «Отклонить» on the receiving side: send `pairing_rejected`, close the
/// connection, persist nothing.
pub(crate) async fn handle_decline_pairing(
    state: &Arc<ServiceState>,
    device_id: String,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };
    let relay = runtime
        .relay
        .as_ref()
        .ok_or_else(|| "pairing requires the iroh transport".to_string())?;
    relay.decline_pairing(device_id.trim()).await?;
    Ok(json!({ "status": "declined" }))
}

/// «Отмена»/dismiss on the initiator: clear the outgoing attempt; while it
/// is still pending this also cuts the dialled connection so the
/// responder's prompt disappears.
pub(crate) async fn handle_cancel_pairing(state: &Arc<ServiceState>) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Ok(json!(true)),
        }
    };
    if let Some(relay) = runtime.relay.as_ref() {
        relay.cancel_outgoing_pairing().await;
    }
    Ok(json!(true))
}

/// Snapshot slice for `get_sync_snapshot`: pending consent requests and the
/// outgoing attempt status.
pub(super) async fn snapshot(relay: &SyncSession) -> (Vec<Value>, Value) {
    let incoming = relay
        .pending_pairing_requests()
        .await
        .into_iter()
        .map(|entry| {
            json!({
                "device_id": entry.device_id,
                "device_name": entry.device_name,
                "platform": entry.platform,
                "app_version": entry.app_version,
            })
        })
        .collect();
    let outgoing = relay.outgoing_pairing_status().await.unwrap_or(Value::Null);
    (incoming, outgoing)
}

/// `show_pairing_code`: the explicit LAN opt-in for the device
/// that *shows* its code. A loopback-booted sync runs iroh with
/// `RelayMode::Disabled` and would hand out a ticket advertising only
/// 127.0.0.1 — unreachable for the other device — so the bind is escalated
/// here first. Kept separate from `get_own_iroh_ticket`, which stays a
/// passive read for callers that only inspect the running runtime: only an
/// explicit user action may escalate the bind.
pub(crate) async fn handle_show_pairing_code(
    state: &Arc<ServiceState>,
    bind: SyncBind,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };

    // Restart only when the current runtime cannot produce a LAN-reachable
    // ticket: loopback bind, or iroh wasn't the selected transport. A
    // merely-pending ticket (`our_ticket()` still waiting on relay homing)
    // is not a reason to restart — the wait below covers it.
    let needs_restart = runtime.start_params.bind == SyncBind::Loopback
        || !matches!(runtime.transport_choice, Some(TransportChoice::Iroh));
    if needs_restart {
        let restore_params = runtime.start_params.clone();
        restart_sync_with_restore(
            state,
            lan_opt_in_params(&runtime, None, bind),
            restore_params,
            "sync.pair.show",
        )
        .await?;
    }

    let mut ticket_rx = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.iroh_our_ticket.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };
    // The ticket resolves asynchronously after start (relay homing). Wait
    // for it here — bounded by the same 8s `our_ticket()` timeout — so the
    // pairing UI still gets the code in one request when it can.
    let _ = tokio::time::timeout(Duration::from_secs(9), async {
        while ticket_rx.borrow().is_none() {
            if ticket_rx.changed().await.is_err() {
                break;
            }
        }
    })
    .await;
    let ticket = ticket_rx.borrow().clone();
    Ok(json!(ticket))
}
