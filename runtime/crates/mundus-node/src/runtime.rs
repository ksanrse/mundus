//! Node lifecycle: data-dir gates, singleton, Mundus Core open, identity, sync
//! start, control listener, lock file, and orderly shutdown.

use std::sync::Arc;
use std::time::Instant;

use engine_base::auth;
use engine_base::singleton::SingletonGuard;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use domain::sync_contracts::pairing_ticket::parse_pairing_ticket;

use crate::config::{NodeConfig, TRANSPORT};
use crate::control::{self, ControlState};
use crate::device;
use crate::guard;
use crate::host::MundusCoreHost;
use crate::lock::{self, LockGuard, ServerLockFile, SINGLETON_FILE_NAME};
use crate::logging;
use crate::profile::NodeProfile;
use crate::pump;
use crate::shutdown::{CONTROL_STOP_TIMEOUT, MUNDUS_CORE_SHUTDOWN_TIMEOUT, SYNC_STOP_TIMEOUT};
use crate::sync;

pub async fn run_config(config: NodeConfig, profile: &NodeProfile) -> Result<(), String> {
    guard::prepare_data_dir(&config.data_dir)?;
    if profile.refuse_desktop_dir {
        guard::refuse_desktop_data_dir(&config.data_dir)?;
    }
    let singleton_path = config.data_dir.join(SINGLETON_FILE_NAME);
    let _singleton = SingletonGuard::acquire(&singleton_path)
        .map_err(|error| format!("failed to acquire server singleton: {error}"))?;
    let mut lock_guard = LockGuard::new(&config.data_dir);
    lock_guard.clear_stale()?;
    let _log_guard = logging::init(&config.data_dir, &config.log_level);
    let db_path = config.data_dir.join("ark.db");
    let db_path = db_path
        .to_str()
        .ok_or_else(|| "data dir is not valid UTF-8".to_string())?;
    let mundus_core = Arc::new(MundusCoreHost::open(db_path).await?);
    let device_id = resolve_device_id(&config)?;
    let device_name = config
        .device_name
        .clone()
        .unwrap_or_else(device::resolve_device_name);
    let peer_ticket = lock::read_peer_ticket(&config.data_dir)?;
    if let Some(ticket) = peer_ticket.as_deref() {
        // Validate the stored ticket before it reaches sync.start; the
        // parser accepts legacy raw iroh tickets and iroh envelopes only.
        parse_pairing_ticket(ticket)?;
    }
    let boot_bind =
        sync::resolve_boot_bind(&mundus_core, config.bind, &device_id, peer_ticket.is_some())
            .await?;
    let pair_bind = sync::pair_escalation_bind(config.bind);
    let sync_port = sync::resolve_sync_port(&config.data_dir, boot_bind).await?;
    sync::start_sync(
        &mundus_core,
        &device_id,
        &device_name,
        sync_port,
        peer_ticket,
        boot_bind,
    )
    .await?;
    let (pairing_ticket, transport_public_key) =
        match sync::own_pairing_ticket(&mundus_core).await? {
            Some(ticket) => (Some(ticket.envelope), Some(ticket.public_key)),
            None => (None, None),
        };
    let auth_token = auth::generate_token();
    let listener = TcpListener::bind(config.control_addr)
        .await
        .map_err(|error| format!("failed to bind control listener: {error}"))?;
    let http_port = listener
        .local_addr()
        .map_err(|error| format!("failed to resolve control address: {error}"))?
        .port();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut main_shutdown = shutdown_rx.clone();
    let lock_value = ServerLockFile {
        pid: std::process::id(),
        http_port,
        auth_token: auth_token.clone(),
        device_id: device_id.clone(),
        transport: TRANSPORT.to_string(),
        transport_public_key,
        pairing_ticket,
        started_at: chrono::Utc::now().to_rfc3339(),
    };
    let state = Arc::new(ControlState {
        mundus_core: mundus_core.clone(),
        config: Arc::new(config.clone()),
        device_id,
        device_name,
        auth_token,
        http_port,
        boot_bind,
        pair_bind,
        shutdown_tx: shutdown_tx.clone(),
        lock: Mutex::new(lock_value.clone()),
        pending_peer_ticket: Mutex::new(None),
        errors: crate::errors::ErrorLog::default(),
        started: Instant::now(),
        requests: std::sync::atomic::AtomicU64::new(0),
    });
    let server_state = state.clone();
    let mut server =
        tokio::spawn(async move { control::serve(listener, server_state, shutdown_rx).await });
    // Persists pairing outcomes without any client poll; joined before the
    // Mundus Core host is unwrapped so no task outlives the service.
    let pairing_pump = pump::spawn(state.clone(), main_shutdown.clone());
    // This is deliberately the last startup write. Readers use the lock as
    // the discovery record only after the listener and sync runtime exist.
    lock_guard.write(&lock_value)?;
    tracing::info!(http_port, "mundus-server ready");

    let wait_result = wait_for_shutdown(&mut main_shutdown, &mut server).await;
    let _ = shutdown_tx.send(true);
    // Every shutdown step runs even when an earlier one failed, so the lock
    // file is removed and the database owner closed on every exit path; the
    // first failure is surfaced at the end.
    let control_result = stop_control(&mut server).await;
    let pump_result = pump::stop(pairing_pump).await;
    drop(state);
    // Bounded: a stuck sync must not skip the database close.
    match tokio::time::timeout(SYNC_STOP_TIMEOUT, mundus_core.call("sync.stop", json!({}))).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!(%error, "failed to stop sync cleanly"),
        Err(_) => {
            tracing::warn!("sync.stop timed out during shutdown; closing the database anyway")
        }
    }
    let shutdown_result = match Arc::try_unwrap(mundus_core) {
        Ok(mundus_core) => mundus_core
            .shutdown(Instant::now() + MUNDUS_CORE_SHUTDOWN_TIMEOUT)
            .await
            .map_err(|error| format!("Mundus Core shutdown failed: {error}")),
        Err(_) => Err("control server did not release MundusCoreHost".to_string()),
    };
    let remove_result = lock_guard.remove();
    wait_result?;
    control_result?;
    pump_result?;
    shutdown_result?;
    remove_result?;
    Ok(())
}

/// `--device-id` must agree with the persisted identity: adopt it on first
/// run, refuse a conflict, then fall through to the shared resolution.
fn resolve_device_id(config: &NodeConfig) -> Result<String, String> {
    if let Some(requested) = config.device_id.as_deref() {
        let requested = requested.trim();
        if requested.is_empty() {
            return Err("--device-id must not be empty".to_string());
        }
        let path = config.data_dir.join("mundus-device-id.txt");
        if path.exists() {
            let existing = std::fs::read_to_string(&path)
                .map_err(|error| format!("failed to read device id: {error}"))?;
            if existing.trim() != requested {
                return Err("--device-id conflicts with the persisted device id".to_string());
            }
        } else {
            std::fs::write(&path, requested)
                .map_err(|error| format!("failed to persist device id: {error}"))?;
        }
    }
    device::resolve_device_id(&config.data_dir)
}

async fn wait_for_shutdown(
    shutdown: &mut watch::Receiver<bool>,
    server: &mut JoinHandle<Result<(), String>>,
) -> Result<(), String> {
    tokio::select! {
        result = &mut *server => {
            match result {
                Ok(Ok(())) => Err("control server exited unexpectedly".to_string()),
                Ok(Err(error)) => Err(format!("control server failed: {error}")),
                Err(error) => Err(format!("control server task failed: {error}")),
            }
        }
        result = wait_for_signal_or_control(shutdown) => result,
    }
}

async fn wait_for_signal_or_control(shutdown: &mut watch::Receiver<bool>) -> Result<(), String> {
    #[cfg(unix)]
    {
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                .map_err(|error| format!("failed to install SIGINT handler: {error}"))?;
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|error| format!("failed to install SIGTERM handler: {error}"))?;
        tokio::select! {
            _ = interrupt.recv() => Ok(()),
            _ = terminate.recv() => Ok(()),
            _ = wait_for_control(shutdown) => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::select! {
            result = tokio::signal::ctrl_c() => result.map_err(|error| error.to_string()),
            _ = wait_for_control(shutdown) => Ok(()),
        }
    }
}

async fn wait_for_control(shutdown: &mut watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

async fn stop_control(server: &mut JoinHandle<Result<(), String>>) -> Result<(), String> {
    match tokio::time::timeout(CONTROL_STOP_TIMEOUT, server).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(error))) => Err(format!("control server failed: {error}")),
        Ok(Err(error)) => Err(format!("control server task failed: {error}")),
        Err(_) => Err("control server shutdown deadline elapsed".to_string()),
    }
}
