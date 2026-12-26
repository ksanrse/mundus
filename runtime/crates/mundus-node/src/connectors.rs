//! Connector runtime wiring: the node hosts `mundus-connectors` VMs on its
//! loopback control plane and bridges the SDK's sync [`HostOps`] calls to
//! the async in-process Mundus Core host.
//!
//! Routes (bearer-auth loopback, same as the rest of the control API;
//! path-addressed only, no `/v1/rpc` aliases — same as the node-management
//! routes):
//! - `GET  /v1/connectors`          → `{connectors: [{id, version, name}]}`
//! - `POST /v1/connectors/install`  body `{path}` → `{id, version}`;
//!   installs from a SERVER-LOCAL dist dir (manifest + sha256 verified by
//!   `ConnectorInstaller`); a repeat import of the same version is a no-op,
//!   a newer version updates in place, an older one is refused
//! - `POST /v1/connectors/run`      body `{id, input?}` → `{result}`; the
//!   installed entry runs in its isolated QuickJS VM and its SDK calls
//!   execute against the real in-process kernel, permission-checked against
//!   the installed manifest's `permissions[]`
//!
//! Execution happens on the LOCAL node in this slice. Remote-node execution
//! over the P2P mgmt channel is out of scope: the kernel mgmt allowlist is
//! fixed and shipping packages over P2P needs its own kernel design slice.

use std::path::Path;
use std::sync::Arc;

use hyper::StatusCode;
use mundus_connectors::{ConnectorInstaller, ConnectorVm, HostOps, VmLimits};
use serde_json::{json, Value};

use crate::host::MundusCoreHost;
use crate::routes::{internal, string_field, RouteError};

/// One connector control operation and its loopback route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConnectorsOp {
    List,
    Install,
    Run,
}

/// The loopback paths, one per operation.
pub(crate) const ROUTES: &[(&str, ConnectorsOp)] = &[
    ("/v1/connectors", ConnectorsOp::List),
    ("/v1/connectors/install", ConnectorsOp::Install),
    ("/v1/connectors/run", ConnectorsOp::Run),
];

/// The route a path addresses, for the control plane's path dispatch.
pub(crate) fn route_for_path(path: &str) -> Option<ConnectorsOp> {
    ROUTES
        .iter()
        .find(|(candidate, _)| *candidate == path)
        .map(|(_, op)| *op)
}

/// The SDK host seam over the node's in-process Mundus Core host.
///
/// [`HostOps::call`] is sync — the connector VM thread blocks on it — while
/// [`MundusCoreHost::call`] is async. The VM runs on a `spawn_blocking`
/// thread, where `Handle::block_on` only parks that thread while the node
/// runtime's workers execute the kernel operation.
struct NodeConnectorHost {
    mundus_core: Arc<MundusCoreHost>,
    handle: tokio::runtime::Handle,
}

impl HostOps for NodeConnectorHost {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        self.handle
            .block_on(self.mundus_core.call(operation, params))
    }
}

/// Dispatch one connector control operation.
pub(crate) async fn execute(
    op: ConnectorsOp,
    mundus_core: &Arc<MundusCoreHost>,
    data_dir: &Path,
    body: &Value,
) -> Result<Value, RouteError> {
    match op {
        ConnectorsOp::List => list(data_dir),
        ConnectorsOp::Install => install(data_dir, body),
        ConnectorsOp::Run => run(mundus_core, data_dir, body).await,
    }
}

/// `GET /v1/connectors`: the installed connectors.
fn list(data_dir: &Path) -> Result<Value, RouteError> {
    let installer = ConnectorInstaller::new(data_dir);
    let connectors: Vec<Value> = installer
        .list_installed()
        .iter()
        .map(|manifest| {
            json!({
                "id": manifest.id,
                "version": manifest.version,
                "name": manifest.name,
            })
        })
        .collect();
    Ok(json!({ "connectors": connectors }))
}

/// `POST /v1/connectors/install` `{path}`: install (or update) the package
/// from a server-local dist directory.
fn install(data_dir: &Path, body: &Value) -> Result<Value, RouteError> {
    let path = string_field(body, &["path"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "path is required".to_string()))?;
    let installer = ConnectorInstaller::new(data_dir);
    let installed = installer
        .install_or_existing(Path::new(&path))
        .map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?;
    Ok(json!({
        "id": installed.manifest.id,
        "version": installed.manifest.version,
    }))
}

/// `POST /v1/connectors/run` `{id, input?}`: run the installed connector's
/// entry in its isolated VM against the real in-process host.
async fn run(
    mundus_core: &Arc<MundusCoreHost>,
    data_dir: &Path,
    body: &Value,
) -> Result<Value, RouteError> {
    let id = string_field(body, &["id"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "id is required".to_string()))?;
    let input = body.get("input").cloned();
    let installer = ConnectorInstaller::new(data_dir);
    let loaded = installer
        .load(&id)
        .map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?;
    let host = NodeConnectorHost {
        mundus_core: Arc::clone(mundus_core),
        handle: tokio::runtime::Handle::current(),
    };
    let manifest = loaded.manifest;
    let entry_source = loaded.entry_source;
    let outcome = tokio::task::spawn_blocking(move || {
        // ConnectorVm is !Send: create, wire and run it on this one thread.
        let vm = ConnectorVm::new(VmLimits::default()).map_err(|error| error.to_string())?;
        vm.install_sdk(Arc::new(host), &manifest.id, &manifest.permissions)
            .map_err(|error| error.to_string())?;
        vm.run_connector(&entry_source, input.as_ref())
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| internal(format!("connector task failed: {error}")))?
    .map_err(|message: String| {
        // The SDK's permission refusal is a stable message contract of
        // mundus-connectors; map it to 403 so callers can tell it apart
        // from a connector bug.
        if message.contains("has not declared permission") {
            (StatusCode::FORBIDDEN, message)
        } else {
            internal(message)
        }
    })?;
    Ok(json!({ "result": outcome }))
}

#[cfg(test)]
#[path = "connectors_tests.rs"]
mod tests;
