//! Unified in-process host for `kernel::service::MundusCoreService`.
//!
//! One wrapper over the kernel service, shared by every Mundus Core host
//! binary. The server path stays minimal: [`MundusCoreHost::open`] with no
//! host config and no event forwarding, [`MundusCoreHost::call`] with the
//! server's error strings. The Desktop Engine opens through
//! [`MundusCoreHost::open_with_options`] with its host config (the real
//! %SystemRoot%) and event forwarding, and maps [`MundusCoreHost::call_raw`]
//! errors into its own `{"ok","data","error"}` response envelope — the
//! engine-side adapter lives in `runtime/src/mundus_core_host.rs` so its
//! ~36 callers keep their contract unchanged.
//!
//! Operation names, params and result shapes are the kernel's own —
//! unchanged.

use std::time::Instant;

use kernel::service::{MundusCoreHostConfig, MundusCoreService, MundusCoreServiceError};
use serde_json::Value;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// Construction-time options for [`MundusCoreHost::open_with_options`].
#[derive(Clone, Debug, Default)]
pub struct HostOptions {
    /// Host-provided environment facts the kernel must not discover on its
    /// own (the real %SystemRoot% on Windows — desktop only). `None` leaves
    /// the kernel defaults, which is what [`MundusCoreHost::open`] uses.
    pub host_config: Option<MundusCoreHostConfig>,
    /// Forward kernel events into a broadcast bus ([`MundusCoreHost::subscribe_events`],
    /// [`MundusCoreHost::emit_event`]) for WebSocket clients. Off keeps the
    /// host minimal: no channel, no forwarder task.
    pub forward_events: bool,
}

pub struct MundusCoreHost {
    service: Option<MundusCoreService>,
    events_tx: Option<broadcast::Sender<(String, Value)>>,
    events_task: Option<JoinHandle<()>>,
}

impl Drop for MundusCoreHost {
    fn drop(&mut self) {
        if let Some(events_task) = self.events_task.take() {
            events_task.abort();
        }
    }
}

impl MundusCoreHost {
    /// Open (create if needed) the Mundus Core database at `db_path` and start
    /// the service worker, with kernel-default host config and no event
    /// forwarding — the minimal server path. The caller holds the data-dir
    /// singleton first, so this is the only writer for the dir.
    pub async fn open(db_path: &str) -> Result<Self, String> {
        Self::open_with_options(db_path, HostOptions::default())
            .await
            .map_err(|error| format!("failed to open Mundus Core database at {db_path}: {error}"))
    }

    /// Open with explicit options: optional host config and optional event
    /// forwarding. The error is the kernel's own so adapters can map it into
    /// their own error contract.
    pub async fn open_with_options(
        db_path: &str,
        options: HostOptions,
    ) -> Result<Self, MundusCoreServiceError> {
        let service = MundusCoreService::open_with_host_config(
            db_path,
            options.host_config.unwrap_or_default(),
        )
        .await?;
        let (events_tx, events_task) = if options.forward_events {
            let (tx, _) = broadcast::channel(128);
            let mut service_events = service.subscribe();
            let forwarder_tx = tx.clone();
            let events_task = tokio::spawn(async move {
                loop {
                    match service_events.recv().await {
                        Ok(value) => {
                            if let Some(name) = value.get("event").and_then(Value::as_str) {
                                let _ = forwarder_tx.send((name.to_owned(), value));
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            (Some(tx), Some(events_task))
        } else {
            (None, None)
        };
        Ok(Self {
            service: Some(service),
            events_tx,
            events_task,
        })
    }

    /// Execute one kernel operation with the server's error strings: a handler
    /// rejection and an unavailable service both surface as `Err` — callers
    /// report them as operation failures; the wire names and param shapes are
    /// the kernel's own.
    pub async fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        match self.call_raw(operation, params).await {
            Ok(data) => Ok(data),
            Err(MundusCoreServiceError::Request(error)) => {
                Err(format!("{operation} rejected: {error}"))
            }
            Err(error) => Err(format!("{operation} failed: {error}")),
        }
    }

    /// Execute one kernel operation, surfacing the kernel's own error so
    /// adapters can distinguish handler rejections from an unavailable
    /// service and map them into their own response envelope.
    pub async fn call_raw(
        &self,
        operation: &str,
        params: Value,
    ) -> Result<Value, MundusCoreServiceError> {
        self.service
            .as_ref()
            .expect("MundusCoreHost service is present until shutdown")
            .call(operation, params)
            .await
    }

    /// Diagnostics: handler panics the service worker caught.
    pub fn panic_count(&self) -> u64 {
        self.service
            .as_ref()
            .expect("MundusCoreHost service is present until shutdown")
            .panic_count()
    }

    /// Wire the host-provided connector runtime into the kernel service so
    /// admitted remote `connectors.run` management requests can execute on
    /// this node (see [`crate::connectors::NodeConnectorsRuntime`]). Called
    /// by the node bring-up right after open, before sync starts.
    pub fn set_connector_runtime(
        &self,
        runtime: std::sync::Arc<dyn kernel::service::ConnectorRuntimeHost>,
    ) {
        self.service
            .as_ref()
            .expect("MundusCoreHost service is present until shutdown")
            .set_connector_runtime(runtime);
    }

    /// Subscribe to the forwarded event bus. `None` when the host was opened
    /// without event forwarding (the minimal server path has no bus).
    pub fn subscribe_events(&self) -> Option<broadcast::Receiver<(String, Value)>> {
        self.events_tx.as_ref().map(|tx| tx.subscribe())
    }

    /// Publish a host-side event into the shared broadcast — connected WS
    /// clients receive it as an ordinary Mundus Core event. For events the
    /// runtime itself produces (e.g. `db_restored` after a backup restore:
    /// the Core answers the restore synchronously and sends no event of its
    /// own). No-op without event forwarding.
    pub fn emit_event(&self, payload: Value) {
        if let Some(events_tx) = &self.events_tx {
            if let Some(name) = payload.get("event").and_then(Value::as_str) {
                let _ = events_tx.send((name.to_owned(), payload));
            }
        }
    }

    /// Stop accepting work and close the database owner before the deadline.
    /// The error is the kernel's own so adapters can map it into their own
    /// error contract.
    pub async fn shutdown(mut self, deadline: Instant) -> Result<(), MundusCoreServiceError> {
        if let Some(events_task) = self.events_task.take() {
            events_task.abort();
            let _ = events_task.await;
        }
        let service = self
            .service
            .take()
            .expect("MundusCoreHost service is present until shutdown");
        service.shutdown(deadline).await
    }
}
