// ---------------------------------------------------------------------------
// Sync handlers
// ---------------------------------------------------------------------------

use super::*;
use ::domain::sync_storage::SyncEntityMutationPort;

mod disconnect;
mod events;
mod mgmt;
mod pairing;
mod start;
pub(crate) use self::disconnect::handle_disconnect_peer;
#[cfg(test)]
pub(crate) use self::events::announce_inbound_change;
use self::events::{
    wire_relay_registry_fanout, wire_server_registry_fanout, wire_sync_session_events,
};
pub(crate) use self::mgmt::{handle_node_op, handle_node_status, mgmt_executor};
// Re-exported so `service.rs` can import it as `self::sync::handle_start_sync`.
pub(crate) use self::start::handle_start_sync;
// The pairing handlers; the param builders are exercised by tests only.
#[cfg(test)]
pub(crate) use self::pairing::{build_pairing_restart_params, lan_opt_in_params};
pub(crate) use self::pairing::{
    handle_accept_pairing, handle_cancel_pairing, handle_connect_with_pairing_code,
    handle_decline_pairing, handle_show_pairing_code,
};

pub(crate) use crate::sync_session::automerge_sync_enabled_from_env;

#[derive(Clone)]
struct ClientEnv {
    server: Arc<SyncServer>,
    storage: Arc<SqliteStorageBackend>,
    clients: Arc<TokioMutex<HashMap<String, Arc<DirectClient>>>>,
    device_id: String,
    device_name: String,
    space_id: String,
    own_addresses: Vec<String>,
    auth_secret: Option<String>,
    relay: Option<Arc<SyncSession>>,
    enable_automerge_sync: bool,
}

async fn spawn_sync_client(env: &ClientEnv, peer: PeerRecord) {
    let ClientEnv {
        server,
        storage,
        clients,
        device_id,
        device_name,
        space_id,
        own_addresses,
        auth_secret,
        relay,
        enable_automerge_sync,
    } = env;
    if peer.device_id == *device_id {
        return;
    }

    let mut cfg = crate::direct_client::DirectClientConfig::new(
        peer.clone(),
        device_id.clone(),
        device_name.clone(),
        space_id.clone(),
        own_addresses.clone(),
        auth_secret.clone(),
    )
    .with_platform(
        Some(::net::host::local_platform()),
        ::net::host::app_version(),
    );
    if *enable_automerge_sync {
        cfg = cfg.with_automerge_sync_v1();
    }

    let client = Arc::new(crate::direct_client::create_direct_client(
        storage.clone() as Arc<dyn SyncRuntimeStorage>,
        cfg,
    ));

    client
        .set_on_change(Arc::new(|entity| {
            emit_event(json!({
                "event": "entity_changed",
                "entity": entity,
            }));
        }))
        .await;

    let registry = client.callback_task_registry();
    let server_for_registry = Arc::downgrade(server);
    let clients_for_registry = Arc::downgrade(clients);
    let relay_for_registry = relay.as_ref().map(Arc::downgrade);
    let registry_tasks = registry.clone();
    client
        .set_on_registry_events(Arc::new(move |events| {
            let server = server_for_registry.clone();
            let clients = clients_for_registry.clone();
            let relay = relay_for_registry.clone();
            registry_tasks.track(crate::task_set::spawn(async move {
                if let Some(server) = server.upgrade() {
                    for event in &events {
                        server.broadcast_registry_event(event.clone()).await;
                    }
                }
                let Some(clients) = clients.upgrade() else {
                    return;
                };
                let peers = clients.lock().await.values().cloned().collect::<Vec<_>>();
                for client in peers {
                    for event in &events {
                        client.broadcast_registry_event(event.clone()).await;
                    }
                }
                if let Some(relay) = relay.and_then(|relay| relay.upgrade()) {
                    for event in &events {
                        if let Err(error) = relay.publish_registry_event(event.clone()).await {
                            eprintln!("sync failed to fan out registry event over Iroh: {error}");
                        }
                    }
                }
            }));
        }))
        .await;

    let server_for_connect = server.clone();
    let peer_addrs = peer.addresses.clone();
    let registry_for_connect = registry.clone();
    client
        .set_on_connected(Arc::new(move |connected: PeerRecord| {
            let server = server_for_connect.clone();
            let addrs = peer_addrs.clone();
            let record = connected.clone();
            registry_for_connect.track(crate::task_set::spawn(async move {
                if let Err(error) = server
                    .register_external_peer(PeerRecord {
                        addresses: addrs,
                        ..record
                    })
                    .await
                {
                    eprintln!("sync failed to register connected peer: {error}");
                }
            }));
            emit_event(json!({
                "event": "peer_connected",
                "device_id": connected.device_id,
                "device_name": connected.device_name,
            }));
        }))
        .await;

    let server_for_disconnect = server.clone();
    let registry_for_disconnect = registry.clone();
    client
        .set_on_disconnected(Arc::new(move |peer_device_id| {
            let server = server_for_disconnect.clone();
            let peer_device_id_clone = peer_device_id.clone();
            registry_for_disconnect.track(crate::task_set::spawn(async move {
                let remaining = server.connected_peer_count().await;
                emit_event(json!({
                    "event": "peer_disconnected",
                    "device_id": peer_device_id_clone,
                    "remaining": remaining,
                }));
            }));
        }))
        .await;

    client.start();
    clients.lock().await.insert(peer.device_id.clone(), client);
}

async fn start_seed_client(env: &ClientEnv, addresses: Vec<String>, bind: SyncBind) {
    let ClientEnv { own_addresses, .. } = env;
    let reachable: Vec<String> = addresses
        .into_iter()
        .filter(|a| !own_addresses.contains(a) && bind.accepts_peer_address(a))
        .collect();
    if reachable.is_empty() {
        return;
    }
    let temp_id = format!("seed-{}", chrono::Utc::now().timestamp_millis());
    let peer = PeerRecord {
        device_id: temp_id.clone(),
        device_name: "Bootstrap".to_string(),
        addresses: reachable,
        last_seen: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        last_address: None,
        platform: None,
        app_version: None,
    };
    spawn_sync_client(env, peer).await;
}

pub(super) async fn handle_stop_sync(state: &Arc<ServiceState>) {
    let runtime = {
        let mut guard = state.sync.lock().await;
        guard.take()
    };
    if let Some(runtime) = runtime {
        runtime.beacon.stop().await;
        if let Some(relay) = runtime.relay.as_ref() {
            relay.stop().await;
        }
        let clients: Vec<Arc<DirectClient>> = {
            let clients = runtime.clients.lock().await;
            clients.values().cloned().collect()
        };
        for client in clients {
            client.stop_and_join().await;
        }
        runtime.server.stop().await;
    }
}

pub(super) async fn handle_start_sync_with_params(
    state: &Arc<ServiceState>,
    params: SyncStartParams,
) -> Result<Value, String> {
    handle_start_sync(
        state,
        StartSyncParams {
            space_id: params.space_id,
            device_id: params.device_id,
            device_name: Some(params.device_name),
            port: params.port,
            seed_addresses: params.seed_addresses,
            relay_url: params.relay_url,
            relay_api_key: params.relay_api_key,
            auth_secret: params.auth_secret,
            use_iroh: params.use_iroh,
            iroh_peer_ticket: params.iroh_peer_ticket,
            iroh_relay_url: params.iroh_relay_url,
            pairing_connect: params.pairing_connect,
            discovery_enabled: params.discovery_enabled,
            bind: params.bind,
            app_version: params.app_version,
        },
    )
    .await
}

pub(super) async fn handle_broadcast_change(
    state: &Arc<ServiceState>,
    mut entity: SyncEntity,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };

    // Stamp HLC on the outgoing entity.
    let hlc = runtime.server.update_entity_hlc(&entity.id).await?;
    entity.hlc = hlc;

    // Persist locally so future version-vector exchanges reflect it.
    runtime.storage.apply_entity(&entity).await?;

    // Broadcast via the inbound server sessions.
    runtime.server.broadcast_live_change(None).await;

    // Broadcast via outbound clients.
    let clients: Vec<_> = runtime.clients.lock().await.values().cloned().collect();
    for client in clients {
        client.broadcast_live_change().await;
    }
    if let Some(relay) = runtime.relay.as_ref() {
        relay.broadcast_live_change(entity.clone()).await?;
    }
    Ok(json!(true))
}

/// Step 4a: surface our iroh pairing ticket for the runtime/UI. `null` when
/// sync isn't running or the running runtime didn't select iroh (relay/no
/// transport).
pub(super) async fn handle_get_own_iroh_ticket(state: &Arc<ServiceState>) -> Result<Value, String> {
    let guard = state.sync.lock().await;
    let ticket = guard
        .as_ref()
        .and_then(|runtime| runtime.iroh_our_ticket.borrow().clone());
    Ok(json!(ticket))
}

pub(super) async fn handle_get_sync_snapshot(state: &Arc<ServiceState>) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => {
                return Ok(json!({
                    "running": false,
                    "transport": "unknown",
                    "pairing_available": false,
                    "own_pairing_code_available": false,
                    "peers": [],
                    "incoming_pairing_requests": [],
                    "outgoing_pairing": Value::Null,
                }));
            }
        }
    };

    let mut connected = runtime.server.get_connected_peer_entries().await;
    // consent surface: unknown endpoints that Hello'd us wait in
    // `incoming_pairing_requests` for «Принять / Отклонить»; `outgoing_pairing`
    // reports our own attempt (pending / declined / connected) to the
    // initiator's UI.
    let mut incoming_pairing_requests = Vec::new();
    let mut outgoing_pairing = Value::Null;
    if let Some(relay) = runtime.relay.as_ref() {
        connected.extend(relay.get_connected_peer_entries().await);
        (incoming_pairing_requests, outgoing_pairing) = pairing::snapshot(relay).await;
    }
    let known = runtime.server.get_known_peers().await?;
    // Fresh Hello metadata wins over the persisted record: a peer that just
    // upgraded keeps its old platform/version in storage until it reconnects.
    let connected_meta: std::collections::HashMap<String, (Option<String>, Option<String>)> =
        connected
            .iter()
            .map(|entry| {
                (
                    entry.device_id.clone(),
                    (entry.platform.clone(), entry.app_version.clone()),
                )
            })
            .collect();
    let mut represented_ids = std::collections::HashSet::new();
    let mut peers: Vec<Value> = known
        .into_iter()
        .filter(|peer| peer.device_id != runtime.device_id)
        .map(|peer| {
            represented_ids.insert(peer.device_id.clone());
            let status = if connected_meta.contains_key(&peer.device_id) {
                "online"
            } else {
                "offline"
            };
            let (platform, app_version) = connected_meta
                .get(&peer.device_id)
                .cloned()
                .unwrap_or_default();
            json!({
                "device_id": peer.device_id,
                "device_name": peer.device_name,
                "last_seen": peer.last_seen,
                "status": status,
                "platform": platform.or(peer.platform),
                "app_version": app_version.or(peer.app_version),
            })
        })
        .collect();
    peers.extend(
        connected
            .into_iter()
            .filter(|entry| {
                entry.device_id != runtime.device_id && !represented_ids.contains(&entry.device_id)
            })
            .map(|entry| {
                json!({
                    "device_id": entry.device_id,
                    "device_name": entry.device_name,
                    "last_seen": chrono::Utc::now().to_rfc3339(),
                    "status": "online",
                    "platform": entry.platform,
                    "app_version": entry.app_version,
                })
            }),
    );

    Ok(json!({
        "running": true,
        "transport": match runtime.transport_choice {
            Some(TransportChoice::Iroh) => "iroh",
            Some(TransportChoice::Relay) => "relay",
            Some(TransportChoice::None) => "lan",
            None => "unknown",
        },
        "pairing_available": runtime.iroh_our_ticket.borrow().is_some(),
        "own_pairing_code_available": runtime.iroh_our_ticket.borrow().is_some(),
        "peers": peers,
        "incoming_pairing_requests": incoming_pairing_requests,
        "outgoing_pairing": outgoing_pairing,
        "local_device": {
            "device_id": runtime.device_id.clone(),
            "device_name": runtime.device_name.clone(),
        },
    }))
}

pub(super) async fn handle_get_connected_peers(state: &Arc<ServiceState>) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Ok(json!([])),
        }
    };
    let entries = runtime.server.get_connected_peer_entries().await;

    // Merge in outbound-connected clients (not yet visible in the server peer
    // table if the connection is outbound-only).
    let mut seen: HashMap<String, PeerEntry> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for entry in entries {
        if !seen.contains_key(&entry.device_id) {
            order.push(entry.device_id.clone());
        }
        seen.insert(entry.device_id.clone(), entry);
    }
    let clients: Vec<_> = runtime
        .clients
        .lock()
        .await
        .iter()
        .map(|(device_id, client)| (device_id.clone(), client.clone()))
        .collect();
    for (device_id, client) in clients {
        if seen.contains_key(&device_id) {
            continue;
        }
        let peer = client.current_peer().await;
        if !peer.device_id.is_empty() {
            order.push(peer.device_id.clone());
            seen.insert(
                peer.device_id.clone(),
                PeerEntry {
                    device_id: peer.device_id,
                    device_name: peer.device_name,
                    platform: peer.platform,
                    app_version: peer.app_version,
                },
            );
        }
    }

    if let Some(relay) = runtime.relay.as_ref() {
        for entry in relay.get_connected_peer_entries().await {
            if seen.contains_key(&entry.device_id) {
                continue;
            }
            order.push(entry.device_id.clone());
            seen.insert(entry.device_id.clone(), entry);
        }
    }
    let list: Vec<Value> = order
        .into_iter()
        .filter_map(|id| {
            seen.remove(&id).map(|entry| {
                json!({
                    "device_id": entry.device_id,
                    "device_name": entry.device_name,
                    "platform": entry.platform,
                    "app_version": entry.app_version,
                })
            })
        })
        .collect();
    Ok(json!(list))
}
pub(super) async fn handle_add_seed_peer(
    state: &Arc<ServiceState>,
    addresses: Vec<String>,
) -> Result<Value, String> {
    let runtime = {
        let guard = state.sync.lock().await;
        match guard.as_ref() {
            Some(r) => r.clone(),
            None => return Err("Sync not running".to_string()),
        }
    };
    let env = ClientEnv {
        server: runtime.server.clone(),
        storage: runtime.storage.clone(),
        clients: runtime.clients.clone(),
        device_id: runtime.device_id.clone(),
        device_name: runtime.device_name.clone(),
        space_id: runtime.space_id.clone(),
        own_addresses: runtime.own_addresses.lock().await.clone(),
        auth_secret: runtime.auth_secret.clone(),
        relay: runtime.relay.clone(),
        enable_automerge_sync: automerge_sync_enabled_from_env(),
    };
    start_seed_client(&env, addresses, runtime.start_params.bind).await;
    Ok(json!(true))
}
