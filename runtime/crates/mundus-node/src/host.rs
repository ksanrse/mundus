//! Minimal in-process host for `kernel::service::MundusCoreService`.
//!
//! The Desktop Engine wraps the service in `runtime/src/mundus_core_host.rs` with
//! event re-publishing for its WebSocket clients; the server has no WS
//! clients, so this wrapper keeps only what the control API needs: open,
//! one operation call, panic count, orderly shutdown. Operation names,
//! params and result shapes are the kernel's own — unchanged.

use std::time::Instant;

use kernel::service::{MundusCoreService, MundusCoreServiceError};
use serde_json::Value;

pub(crate) struct MundusCoreHost {
    service: MundusCoreService,
}

impl MundusCoreHost {
    /// Open (create if needed) the Mundus Core database at `db_path` and start the
    /// service worker. The caller holds the data-dir singleton first, so
    /// this is the only writer for the dir.
    pub(crate) async fn open(db_path: &str) -> Result<Self, String> {
        let service = MundusCoreService::open(db_path).await.map_err(|error| {
            format!("failed to open Mundus Core database at {db_path}: {error}")
        })?;
        Ok(Self { service })
    }

    /// Execute one kernel operation. A handler rejection and an unavailable
    /// service both surface as `Err` — callers report them as operation
    /// failures; the wire names and param shapes are the kernel's own.
    pub(crate) async fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        match self.service.call(operation, params).await {
            Ok(data) => Ok(data),
            Err(MundusCoreServiceError::Request(error)) => {
                Err(format!("{operation} rejected: {error}"))
            }
            Err(error) => Err(format!("{operation} failed: {error}")),
        }
    }

    /// Diagnostics: handler panics the service worker caught.
    pub(crate) fn panic_count(&self) -> u64 {
        self.service.panic_count()
    }

    /// Stop accepting work and close the database owner before the deadline.
    pub(crate) async fn shutdown(self, deadline: Instant) -> Result<(), String> {
        self.service
            .shutdown(deadline)
            .await
            .map_err(|error| format!("Mundus Core shutdown failed: {error}"))
    }
}
