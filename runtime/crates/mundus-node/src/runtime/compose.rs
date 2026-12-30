//! Embeddable node bring-up: everything the node runtime does after the
//! Mundus Core host is open — the sync start (sequenced per profile policy),
//! the loopback control plane, the pairing-state pump and the node lock
//! file — returned as a [`NodeHandle`] the composing binary root drives.
//!
//! Two roots compose this module:
//! - `mundus-server` via [`crate::runtime::run_config`] under
//!   [`NodeProfile::server`](crate::profile::NodeProfile::server): the sync
//!   start runs inline before the control listener and a failure is fatal —
//!   the current server behavior, unchanged.
//! - the Desktop Engine under
//!   [`NodeProfile::desktop`](crate::profile::NodeProfile::desktop): the
//!   control plane comes up first and the sync start runs in a background
//!   task ([`super::background_sync`]), so sync never gates Engine readiness
//!   and failures are logged, not fatal — the Engine's long-standing policy.

use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::time::Instant;

use engine_base::auth;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::{watch, Mutex};
use tokio::task::JoinHandle;

use domain::sync_contracts::pairing_ticket::parse_pairing_ticket;

use super::background_sync::spawn_background_sync;
use super::lifecycle::{stop_control, wait_for_shutdown, ShutdownWait};
use crate::config::{NodeConfig, TRANSPORT};
use crate::control::{self, ControlState};
use crate::host::MundusCoreHost;
use crate::lock::{LockGuard, ServerLockFile};
use crate::profile::{NodeProfile, SyncStart};
use crate::pump;
use crate::shutdown::{MUNDUS_CORE_SHUTDOWN_TIMEOUT, SYNC_STOP_TIMEOUT};
use crate::sync;

/// The device identity the composing root resolved for the node runtime.
/// Roots resolve identity themselves (the server honors its `--device-id` /
/// `--device-name` flags; the Desktop Engine keeps its own device-name
/// source and fallback policy) and hand the result over, so both roots and
/// the shared sync start agree on one identity.
pub struct NodeIdentity {
    pub device_id: String,
    pub device_name: String,
}

/// A running node runtime: control plane, pump, optional background sync
/// start and the node lock file, with the teardown entry points each root
/// needs.
pub struct NodeHandle {
    state: Arc<ControlState>,
    shutdown_tx: watch::Sender<bool>,
    /// None once the wait consumed the handle to completion: a tokio
    /// JoinHandle panics when polled again, so stop_control reads a
    /// missing handle as an already-stopped control plane.
    control_task: Option<JoinHandle<Result<(), String>>>,

    pump_task: JoinHandle<()>,
    sync_task: Option<JoinHandle<()>>,
    lock_guard: LockGuard,
    http_port: u16,
    auth_token: String,
    device_id: String,
    device_name: String,
}

impl NodeHandle {
    pub fn http_port(&self) -> u16 {
        self.http_port
    }

    pub fn auth_token(&self) -> &str {
        &self.auth_token
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Wait for the node shutdown signal (the control admin.shutdown
    /// route) or a control-server exit. When the control task exits first,
    /// its JoinHandle was polled to Ready and is deliberately NOT put back:
    /// a tokio JoinHandle panics when polled again, so shutdown() reads the
    /// missing handle as an already-stopped control plane.
    pub async fn wait(&mut self) -> Result<(), String> {
        let mut shutdown = self.shutdown_tx.subscribe();
        let mut task = self
            .control_task
            .take()
            .ok_or_else(|| "control task already consumed".to_string())?;
        match wait_for_shutdown(&mut shutdown, &mut task).await {
            ShutdownWait::Signalled(result) => {
                // Not polled to completion: hand the handle back so
                // shutdown() can bound-wait it and surface its result.
                self.control_task = Some(task);
                result
            }
            ShutdownWait::ControlStopped => Ok(()),
            ShutdownWait::ControlFailed(message) => Err(message),
        }
    }

    /// Full server-order teardown: stop the control plane and pump, bounded
    /// `sync.stop`, Mundus Core host shutdown and node lock removal. Every
    /// step runs even when an earlier one failed; the first failure is
    /// surfaced at the end. `host` must be the root's own `Arc` clone — it is
    /// unwrapped here, so the root must hold no other clone at this point.
    pub async fn shutdown(mut self, host: Arc<MundusCoreHost>) -> Result<(), String> {
        let _ = self.shutdown_tx.send(true);
        let control_result = stop_control(self.control_task.as_mut()).await;
        let pump_result = pump::stop(self.pump_task).await;
        if let Some(task) = self.sync_task.take() {
            task.abort();
        }
        drop(self.state);
        // Bounded: a stuck sync must not skip the database close. sync.stop
        // failures are logged, not propagated.
        match tokio::time::timeout(SYNC_STOP_TIMEOUT, host.call("sync.stop", json!({}))).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::warn!(%error, "failed to stop sync cleanly"),
            Err(_) => {
                tracing::warn!("sync.stop timed out during shutdown; closing the database anyway")
            }
        }
        let shutdown_result = match Arc::try_unwrap(host) {
            Ok(host) => host
                .shutdown(Instant::now() + MUNDUS_CORE_SHUTDOWN_TIMEOUT)
                .await
                .map_err(|error| format!("Mundus Core shutdown failed: {error}")),
            Err(_) => Err("control server did not release MundusCoreHost".to_string()),
        };
        let remove_result = self.lock_guard.remove();
        control_result?;
        pump_result?;
        shutdown_result?;
        remove_result?;
        Ok(())
    }

    /// Control-plane-only teardown for an embedding host (the Desktop
    /// Engine): stop the listener and pump, abort the background sync start
    /// and remove the node lock file. The host binary owns the Mundus Core
    /// host and the sync lifecycle itself.
    pub async fn stop_control_plane(mut self) -> Result<(), String> {
        let _ = self.shutdown_tx.send(true);
        let control_result = stop_control(self.control_task.as_mut()).await;
        let pump_result = pump::stop(self.pump_task).await;
        if let Some(task) = self.sync_task.take() {
            task.abort();
        }
        let remove_result = self.lock_guard.remove();
        control_result?;
        pump_result?;
        remove_result?;
        Ok(())
    }
}

/// Bring the node runtime up on an already-open Mundus Core host.
///
/// The node lock file is deliberately the last startup write: readers use it
/// as the discovery record only after the listener exists.
pub async fn begin(
    config: &NodeConfig,
    profile: &NodeProfile,
    host: Arc<MundusCoreHost>,
    identity: NodeIdentity,
) -> Result<NodeHandle, String> {
    let mut lock_guard = LockGuard::new(&config.data_dir);
    lock_guard.clear_stale()?;

    // The bundled official connector packages: verify the shipment
    // bundle against its catalog digests and pre-install it into the
    // node data dir before the control plane binds — idempotent (a
    // repeat bring-up is a no-op, a newer bundled version updates), and
    // fail-closed per package (a tampered package is refused and logged,
    // never installed). Dev runs with no bundle skip silently.
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf));
    crate::connectors_bundle::preinstall_at_bringup(
        &config.data_dir,
        std::env::var_os(crate::connectors_bundle::BUNDLE_ENV_VAR).as_deref(),
        exe_dir.as_deref(),
    );

    // The connector runtime: local install/list/run routes plus the
    // host-side seam the kernel's management executor delegates remote
    // `connectors.run` to. Wired before sync starts so every session the
    // service starts can execute admitted connector runs. The service holds
    // the runtime from here on (the local routes construct their own per
    // call), so no ControlState field is needed.
    let connectors = crate::connectors::NodeConnectorsRuntime::new(&config.data_dir, &host);
    host.set_connector_runtime(connectors);

    // Sync start, sequenced per the profile policy. Inline (server): before
    // the control plane binds, failures are fatal. Background (desktop): the
    // task is spawned after the control plane is up (below).
    let (boot_bind, own_ticket) = match &profile.sync_start {
        SyncStart::Inline => {
            let peer_ticket = profile.peer_ticket(&config.data_dir)?;
            if let Some(ticket) = peer_ticket.as_deref() {
                // Validate the stored ticket before it reaches sync.start; the
                // parser accepts legacy raw iroh tickets and iroh envelopes only.
                parse_pairing_ticket(ticket)?;
            }
            let boot_bind = sync::resolve_boot_bind(
                &host,
                config.bind,
                &identity.device_id,
                peer_ticket.is_some(),
                profile.firewall_hook.as_ref(),
            )
            .await?;
            let sync_port = sync::resolve_sync_port(&config.data_dir, boot_bind).await?;
            sync::start_sync(
                &host,
                &identity.device_id,
                &identity.device_name,
                sync_port,
                peer_ticket,
                boot_bind,
                &profile.sync,
            )
            .await?;
            let own_ticket = sync::own_pairing_ticket(&host).await?;
            (Some(boot_bind), own_ticket)
        }
        SyncStart::Background { .. } => (None, None),
    };

    let pair_bind = sync::pair_escalation_bind(config.bind);
    let auth_token = auth::generate_token();
    let listener = TcpListener::bind(config.control_addr)
        .await
        .map_err(|error| format!("failed to bind control listener: {error}"))?;
    let http_port = listener
        .local_addr()
        .map_err(|error| format!("failed to resolve control address: {error}"))?
        .port();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let lock_value = ServerLockFile {
        pid: std::process::id(),
        http_port,
        auth_token: auth_token.clone(),
        device_id: identity.device_id.clone(),
        transport: TRANSPORT.to_string(),
        transport_public_key: own_ticket.as_ref().map(|ticket| ticket.public_key.clone()),
        pairing_ticket: own_ticket.as_ref().map(|ticket| ticket.envelope.clone()),
        started_at: chrono::Utc::now().to_rfc3339(),
        official_build: Some(data_guard::OFFICIAL_BUILD),
    };
    let state = Arc::new(ControlState {
        mundus_core: host.clone(),
        config: Arc::new(config.clone()),
        device_id: identity.device_id.clone(),
        device_name: identity.device_name.clone(),
        auth_token: auth_token.clone(),
        http_port,
        boot_bind: Mutex::new(boot_bind),
        pair_bind,
        sync_policy: profile.sync.clone(),
        shutdown_tx: shutdown_tx.clone(),
        lock: Mutex::new(lock_value.clone()),
        pending_peer_ticket: Mutex::new(None),
        errors: crate::errors::ErrorLog::default(),
        started: Instant::now(),
        requests: AtomicU64::new(0),
    });
    let server_state = state.clone();
    let control_task =
        tokio::spawn(async move { control::serve(listener, server_state, shutdown_rx).await });
    // Persists pairing outcomes without any client poll; joined before the
    // Mundus Core host is unwrapped so no task outlives the service.
    let pump_task = pump::spawn(state.clone(), shutdown_tx.subscribe());
    lock_guard.write(&lock_value)?;
    // The desktop profile starts sync only now, after the control plane and
    // the lock file exist, so the background task can safely update the lock
    // with the own pairing ticket once sync is up.
    let sync_task = match &profile.sync_start {
        SyncStart::Inline => None,
        SyncStart::Background { skip_env } => Some(spawn_background_sync(
            config,
            profile,
            host,
            state.clone(),
            skip_env,
        )),
    };
    Ok(NodeHandle {
        state,
        shutdown_tx,
        control_task: Some(control_task),
        pump_task,
        sync_task,
        lock_guard,
        http_port,
        auth_token,
        device_id: identity.device_id,
        device_name: identity.device_name,
    })
}
