use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use domain::sync_contracts::pairing_ticket::{
    encode_pairing_ticket, parse_pairing_ticket, PairingTicket,
};
use kernel::SyncBind;

use crate::ark_host::ArkHost;
use crate::auth;
use crate::singleton::SingletonGuard;
use crate::sync;

use super::config::{Config, RelayChoice, TransportKind};
use super::control::{self, ControlState};
use super::lock::{self, LockGuard, SyncdLockFile};
use super::logging;

pub(super) async fn run_config(config: Config) -> Result<(), String> {
    if config.transport == TransportKind::Tailcat {
        return Err(
            "transport tailcat is unsupported in this Rust slice; use --transport iroh".to_string(),
        );
    }
    std::fs::create_dir_all(&config.data_dir)
        .map_err(|error| format!("failed to create data dir: {error}"))?;
    let singleton_path = config.data_dir.join("syncd-singleton.lock.db");
    let _singleton = SingletonGuard::acquire(&singleton_path)
        .map_err(|error| format!("failed to acquire syncd singleton: {error}"))?;
    let mut lock_guard = LockGuard::new(&config.data_dir);
    lock_guard.clear_stale()?;
    let _log_guard = logging::init(&config.data_dir, &config.log_level);
    let db_path = config.data_dir.join("ark.db");
    let db_path = db_path
        .to_str()
        .ok_or_else(|| "data dir is not valid UTF-8".to_string())?;
    let ark = Arc::new(
        ArkHost::open(db_path)
            .await
            .map_err(|error| format!("failed to open ARK: {error}"))?,
    );
    let device_id = resolve_device_id(&config)?;
    let device_name = config
        .device_name
        .clone()
        .unwrap_or_else(sync::resolve_device_name);
    let sync_port = available_sync_port(config.bind).await?;
    let peer_ticket = lock::read_peer_ticket(&config.data_dir)?;
    if let Some(ticket) = peer_ticket.as_deref() {
        match parse_pairing_ticket(ticket)? {
            PairingTicket::Iroh(_) => {}
            PairingTicket::Tailcat { .. } => {
                return Err("stored tailcat ticket is unsupported in this Rust slice".to_string());
            }
        }
    }
    start_sync(
        &ark,
        &config,
        &device_id,
        &device_name,
        sync_port,
        peer_ticket,
    )
    .await?;
    let (pairing_ticket, transport_public_key) = match own_pairing_ticket(&ark).await? {
        Some(ticket) => (Some(ticket.envelope), Some(ticket.public_key)),
        None => (None, None),
    };
    let auth_token = auth::generate_token();
    let listener = TcpListener::bind(config.control_addr)
        .await
        .map_err(|error| format!("failed to bind control listener: {error}"))?;
    let control_port = listener
        .local_addr()
        .map_err(|error| format!("failed to resolve control address: {error}"))?
        .port();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut main_shutdown = shutdown_rx.clone();
    let lock_value = SyncdLockFile {
        pid: std::process::id(),
        control_port,
        auth_token: auth_token.clone(),
        device_id: device_id.clone(),
        transport: config.transport.as_str().to_string(),
        transport_public_key,
        pairing_ticket,
        started_at: chrono::Utc::now().to_rfc3339(),
    };
    let state = Arc::new(ControlState {
        ark: ark.clone(),
        config: Arc::new(config.clone()),
        device_id,
        device_name,
        auth_token,
        control_port,
        shutdown_tx: shutdown_tx.clone(),
        lock: Mutex::new(lock_value.clone()),
        pending_peer_ticket: Mutex::new(None),
        started: Instant::now(),
        requests: std::sync::atomic::AtomicU64::new(0),
    });
    let server_state = state.clone();
    let mut server =
        tokio::spawn(async move { control::serve(listener, server_state, shutdown_rx).await });
    drop(state);
    // This is deliberately the last startup write. Readers use the lock as
    // the discovery record only after the listener and sync runtime exist.
    lock_guard.write(&lock_value)?;
    tracing::info!(control_port, "mundus-syncd ready");

    wait_for_shutdown(&mut main_shutdown, &mut server).await?;
    let _ = shutdown_tx.send(true);
    stop_control(&mut server).await?;
    if let Err(error) = call(&ark, "sync.stop", json!({})).await {
        tracing::warn!(%error, "failed to stop sync cleanly");
    }
    let ark =
        Arc::try_unwrap(ark).map_err(|_| "control server did not release ArkHost".to_string())?;
    let shutdown_result = ark
        .shutdown(Instant::now() + Duration::from_secs(30))
        .await
        .map_err(|error| format!("ARK shutdown failed: {error}"));
    let remove_result = lock_guard.remove();
    shutdown_result?;
    remove_result?;
    Ok(())
}

fn resolve_device_id(config: &Config) -> Result<String, String> {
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
    sync::resolve_device_id(&config.data_dir).map_err(|error| error.to_string())
}

pub(super) async fn available_sync_port(bind: SyncBind) -> Result<u16, String> {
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

pub(super) async fn start_sync(
    ark: &Arc<ArkHost>,
    config: &Config,
    device_id: &str,
    device_name: &str,
    sync_port: u16,
    peer_ticket: Option<String>,
) -> Result<(), String> {
    let relay_url = match &config.relay {
        RelayChoice::Url(url) => Some(url.clone()),
        RelayChoice::Off | RelayChoice::Auto => None,
    };
    call(
        ark,
        "sync.start",
        json!({
            "space_id": sync::resolve_space_id(),
            "device_id": device_id,
            "device_name": device_name,
            "app_version": crate::build_info::display_version(),
            "port": sync_port,
            "seed_addresses": null,
            "use_iroh": true,
            "bind": config.bind,
            "discovery_enabled": false,
            "pairing_connect": false,
            "auth_secret": config.auth_secret,
            "iroh_peer_ticket": peer_ticket,
            "iroh_relay_url": relay_url,
        }),
    )
    .await?;
    Ok(())
}

struct OwnPairingTicket {
    envelope: String,
    public_key: String,
}

async fn own_pairing_ticket(ark: &Arc<ArkHost>) -> Result<Option<OwnPairingTicket>, String> {
    for _ in 0..100 {
        let value = call(ark, "sync.ticket", json!({})).await?;
        if let Some(ticket) = value.as_str().filter(|ticket| !ticket.is_empty()) {
            let address = kernel::iroh_transport::from_pairing_ticket(ticket)?;
            let envelope = encode_pairing_ticket(&PairingTicket::Iroh(ticket.to_string()))?;
            return Ok(Some(OwnPairingTicket {
                envelope,
                public_key: address.id.to_string(),
            }));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(None)
}

async fn call(ark: &Arc<ArkHost>, operation: &str, params: Value) -> Result<Value, String> {
    let response = ark
        .request(operation, params)
        .await
        .map_err(|error| format!("{operation} failed: {error}"))?;
    if response.ok {
        Ok(response.data)
    } else {
        Err(format!(
            "{operation} rejected: {}",
            response
                .error
                .unwrap_or_else(|| "unknown kernel error".to_string())
        ))
    }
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
    match tokio::time::timeout(Duration::from_secs(5), server).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(error))) => Err(format!("control server failed: {error}")),
        Ok(Err(error)) => Err(format!("control server task failed: {error}")),
        Err(_) => Err("control server shutdown deadline elapsed".to_string()),
    }
}
