//! The remote `connectors.run` execution seam (route contract v2).
//!
//! The kernel's management executor delegates admitted `connectors.run`
//! requests to [`NodeConnectorsRuntime`] through
//! [`kernel::service::ConnectorRuntimeHost`] — this module is that impl, kept
//! apart from the local routes in [`crate::connectors`] so the remote
//! contract has one obvious home.
//!
//! The contract (orchestrator-fixed, reviewer-mandated):
//! - Run-by-id-and-version of a package ALREADY INSTALLED on this (target)
//!   node — the package resolves from this node's own local install dir,
//!   its sha256 is re-verified on every run, and the version must match
//!   exactly. No code bytes or filesystem paths ever cross P2P.
//! - Optional data `input {fileName, text}` is relayed VERBATIM to the
//!   entry's `main(input)`, exactly like a local run — a real import on the
//!   target when present. Without input, `main` receives `undefined` and the
//!   run is an activation/availability check, never an import.
//! - The input is validated here against the wire contract (shape + the
//!   1 MiB UTF-8 text limit,
//!   [`domain::sync_contracts::wire::CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES`])
//!   as defense in depth behind the kernel's parameter matrix, which
//!   enforces the same rules on the origin (fail fast) and on this target
//!   (authoritative gate) before the executor ever runs.
//! - Manifest permissions are checked on THIS node pre-host exactly like a
//!   local run — the VM gates every SDK call against the installed
//!   manifest's `permissions[]` before it reaches the host.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::connectors::{run_vm, NodeConnectorsRuntime};

/// The kernel management-executor seam: remote `connectors.run` names the
/// exact installed version the origin expects; a mismatch is refused rather
/// than silently running a different version than the one named. The
/// optional `input` is data relayed verbatim to the entry's `main(input)` —
/// re-validated here before any VM work, then run through the same
/// permission-checked path a local run uses.
impl kernel::service::ConnectorRuntimeHost for NodeConnectorsRuntime {
    fn run(
        &self,
        id: String,
        version: String,
        input: Option<Value>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let installer = self.installer.clone();
        let host = self.host.clone();
        Box::pin(async move {
            if let Some(input) = input.as_ref() {
                domain::sync_contracts::wire::validate_connector_run_input(input)?;
            }
            let host = host
                .upgrade()
                .ok_or_else(|| "node host is shut down".to_string())?;
            run_vm(installer, host, &id, Some(&version), input).await
        })
    }
}
