//! Connector runtime wiring: the node hosts `mundus-connectors` VMs on its
//! loopback control plane, bridges the SDK's sync [`HostOps`] calls to the
//! async in-process Mundus Core host, and provides the host-side execution
//! seam the kernel's management executor delegates remote `connectors.run`
//! requests to.
//!
//! Local routes (bearer-auth loopback, same as the rest of the control API;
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
//! Run input contract (orchestrator-fixed): a local run relays the
//! UI-supplied `{fileName, text}` verbatim — raw file content as text,
//! entries parse minimally in-entry (full canonicalization stays with the
//! Node CLI path). With no input `main` receives `undefined` and answers a
//! ready/status response instead of importing.
//!
//! Remote execution (the node-selection slice, contract v2): the kernel
//! management executor delegates `connectors.run` to [`NodeConnectorsRuntime`]
//! through [`kernel::service::ConnectorRuntimeHost`] — the impl lives in
//! [`crate::remote_connector_run`] — relayed by
//! `POST /v1/node/connectors/run {node, id, version, input?}` (see
//! `node_ops`). The wire params carry `{connector_id, connector_version}`
//! plus an optional DATA input `{fileName, text}` relayed verbatim to the
//! entry's `main(input)` — no code bytes or paths cross P2P — and the
//! target resolves the package from its own local install dir, re-verifies
//! the sha256 on every run and requires an exact version match. Without
//! input the remote run is an activation/availability check (`main` receives
//! `undefined`), never an import. Installing remains a local, human-approved
//! act; a self-declared hash is integrity, never authorization.
//!
//! Execution: the QuickJS VM is `!Send` and confined to its thread, so runs
//! happen on a `spawn_blocking` thread while SDK calls bridge back to the
//! async host through [`NodeConnectorHost`].

use std::path::Path;
use std::sync::{Arc, Weak};

use hyper::StatusCode;
use mundus_connectors::{ConnectorInstaller, ConnectorVm, HostOps, LoadedConnector, VmLimits};
use serde_json::{json, Value};

use crate::connector_import::stage::ImportStageSink;
use crate::connector_import::BatchPublisher;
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
/// thread (or a persisted import-session thread), where `Handle::block_on`
/// only parks that thread while the node runtime's workers execute the
/// kernel operation.
///
/// The host reference is weak and upgraded per call: a persisted streaming
/// import VM must not pin the host (the runtime holds the host weakly on
/// purpose so the host's unique-ownership shutdown stays reachable); a
/// one-shot run still pins the host through `run_vm`'s own strong
/// reference for its duration.
pub(crate) struct NodeConnectorHost {
    mundus_core: Weak<MundusCoreHost>,
    handle: tokio::runtime::Handle,
    /// The import session's stage spool — `Some` only for the persisted VM
    /// of a streaming-import session; one-shot runs have no stage sink and
    /// `mundus.import.stage` is not even exposed in their prelude.
    stage_sink: Option<Arc<ImportStageSink>>,
}

impl NodeConnectorHost {
    pub(crate) fn new(mundus_core: &Arc<MundusCoreHost>, handle: tokio::runtime::Handle) -> Self {
        Self {
            mundus_core: Arc::downgrade(mundus_core),
            handle,
            stage_sink: None,
        }
    }

    /// The host bridge of a streaming-import session VM: `mundus.import.stage`
    /// appends per-row records to the session's stage spool.
    pub(crate) fn with_import_stage(
        mundus_core: &Arc<MundusCoreHost>,
        handle: tokio::runtime::Handle,
        stage_sink: Arc<ImportStageSink>,
    ) -> Self {
        Self {
            mundus_core: Arc::downgrade(mundus_core),
            handle,
            stage_sink: Some(stage_sink),
        }
    }

    fn host(&self) -> Result<Arc<MundusCoreHost>, String> {
        self.mundus_core
            .upgrade()
            .ok_or_else(|| "node host is shut down".to_string())
    }
}

impl HostOps for NodeConnectorHost {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        let host = self.host()?;
        self.handle.block_on(host.call(operation, params))
    }

    fn call_write(&self, operation: &str, params: Value) -> Result<Value, String> {
        // Writes never reach the kernel raw: the validating host checks the
        // payload against the domain type schema and owns the write
        // envelope before dispatch.
        let host = self.host()?;
        crate::connector_writes::dispatch_write(&host, &self.handle, operation, params)
    }

    fn call_import_stage(&self, operation: &str, params: Value) -> Result<Value, String> {
        // Staging is a host-side spool append, NOT a store write: the sync
        // version does not move. Records are domain-validated at publish
        // time, when the host builds the batch envelopes.
        let sink = self.stage_sink.as_ref().ok_or_else(|| {
            format!("operation {operation:?} is only available inside an import session")
        })?;
        let records = crate::connector_import::stage::records_from_params(&params)?;
        let staged = sink.append_records(&records)?;
        Ok(json!({ "ok": true, "staged": staged }))
    }
}

/// The node's connector runtime, rooted at `<data dir>/connectors/`.
///
/// Shared by the local control routes ([`execute`]) and the kernel
/// management-executor seam ([`kernel::service::ConnectorRuntimeHost`]) for
/// remote `connectors.run`. The host reference is weak on purpose: the
/// kernel service holds this runtime and the runtime bridges SDK calls to
/// the host — a strong reference would cycle host → service → runtime →
/// host and prevent the host's unique-ownership shutdown.
pub struct NodeConnectorsRuntime {
    pub(crate) installer: ConnectorInstaller,
    pub(crate) host: Weak<MundusCoreHost>,
    /// The streaming-import session manager (contract v3): spool files,
    /// seq idempotency, TTL, cancel/status and the persisted per-session
    /// VMs. Lives as long as this runtime — the kernel service holds the
    /// runtime from bring-up, so import sessions survive across requests.
    pub(crate) imports: Arc<crate::connector_import::ImportSessionManager>,
}

impl NodeConnectorsRuntime {
    /// The runtime for a node data dir, bridging SDK calls to `host`.
    pub fn new(data_dir: &Path, host: &Arc<MundusCoreHost>) -> Arc<Self> {
        let installer = ConnectorInstaller::new(data_dir);
        Arc::new(Self {
            imports: Arc::new(crate::connector_import::ImportSessionManager::new(
                data_dir,
                installer.clone(),
                host,
            )),
            installer,
            host: Arc::downgrade(host),
        })
    }

    /// The runtime with an explicit batch publisher — the seam tests use to
    /// mock the kernel's `objects.upsert.batch` (implemented on the parallel
    /// kernel branch) until the branches merge; production wiring uses
    /// [`NodeConnectorsRuntime::new`].
    pub fn with_batch_publisher(
        data_dir: &Path,
        host: &Arc<MundusCoreHost>,
        batch_publisher: Arc<dyn BatchPublisher>,
    ) -> Arc<Self> {
        let installer = ConnectorInstaller::new(data_dir);
        Arc::new(Self {
            imports: Arc::new(
                crate::connector_import::ImportSessionManager::with_batch_publisher(
                    data_dir,
                    installer.clone(),
                    host,
                    batch_publisher,
                ),
            ),
            installer,
            host: Arc::downgrade(host),
        })
    }

    /// The installed connectors, in the list route's answer shape.
    pub fn list(&self) -> Value {
        list_json(&self.installer)
    }

    /// Install (or update) the package from a server-local directory; a
    /// repeat import of the same version is a no-op, a strictly older
    /// candidate is refused.
    pub fn install(&self, source_dir: &Path) -> Result<Value, String> {
        install_json(&self.installer, source_dir)
    }

    /// Load an installed connector, re-verifying its entry sha256. The id
    /// is validated before any path work — it is joined onto the install
    /// root — and refuses anything that is not a single safe path
    /// component (the kernel's parameter matrix enforces the same rule on
    /// the wire; defense in depth for the local routes too).
    pub fn load(&self, id: &str) -> Result<LoadedConnector, String> {
        load_installed(&self.installer, id)
    }

    /// Run an installed connector locally, passing `input` to its `main`
    /// (`Value::Null` means no input — `main` receives `undefined`).
    pub async fn run_local(&self, id: &str, input: Value) -> Result<Value, String> {
        let host = self
            .host
            .upgrade()
            .ok_or_else(|| "node host is shut down".to_string())?;
        let input = if input.is_null() { None } else { Some(input) };
        run_vm(self.installer.clone(), host, id, None, input).await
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
pub(crate) fn list(data_dir: &Path) -> Result<Value, RouteError> {
    Ok(list_json(&ConnectorInstaller::new(data_dir)))
}

/// The list payload shared by the route and the runtime.
fn list_json(installer: &ConnectorInstaller) -> Value {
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
    json!({ "connectors": connectors })
}

/// `POST /v1/connectors/install` `{path}`: install (or update) the package
/// from a server-local dist directory.
pub(crate) fn install(data_dir: &Path, body: &Value) -> Result<Value, RouteError> {
    let path = string_field(body, &["path"])
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "path is required".to_string()))?;
    install_json(&ConnectorInstaller::new(data_dir), Path::new(&path))
        .map_err(|message| (StatusCode::BAD_REQUEST, message))
}

/// The install payload shared by the route and the runtime.
fn install_json(installer: &ConnectorInstaller, source_dir: &Path) -> Result<Value, String> {
    let installed = installer
        .install_or_existing(source_dir)
        .map_err(|error| error.to_string())?;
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
    let input = body.get("input").cloned().unwrap_or(Value::Null);
    let runtime = NodeConnectorsRuntime::new(data_dir, mundus_core);
    // Load-phase refusals — an id that was never installed, an invalid id
    // or a tampered install — are client errors, refused before any VM.
    runtime
        .load(&id)
        .map_err(|message| (StatusCode::BAD_REQUEST, message))?;
    let outcome = runtime.run_local(&id, input).await.map_err(|message| {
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

/// Load, verify and run one installed connector on a blocking thread.
///
/// `expected_version` is the remote-run contract (exact semver match
/// against the installed manifest); local runs pass `None`. The load
/// re-verifies the entry sha256 before every run, so a tampered local
/// package is refused here, and the VM gates every SDK call against the
/// manifest's declared `permissions` before it reaches the host.
pub(crate) async fn run_vm(
    installer: ConnectorInstaller,
    host: Arc<MundusCoreHost>,
    id: &str,
    expected_version: Option<&str>,
    input: Option<Value>,
) -> Result<Value, String> {
    let loaded = load_for_version(&installer, id, expected_version)?;
    let entry_source = loaded.entry_source.clone();
    let manifest = loaded.manifest.clone();
    let handle = tokio::runtime::Handle::current();
    // The VM is !Send and confined to its thread: create, wire and run it
    // on this one blocking thread, bridging SDK calls back to the async
    // host through NodeConnectorHost.
    tokio::task::spawn_blocking(move || {
        let vm = ConnectorVm::new(VmLimits::default()).map_err(|error| error.to_string())?;
        let host = NodeConnectorHost::new(&host, handle);
        vm.install_sdk(Arc::new(host), &manifest.id, &manifest.permissions)
            .map_err(|error| error.to_string())?;
        vm.run_connector(&entry_source, input.as_ref())
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("connector task failed: {error}"))?
}

/// Load an installed connector for a run or an import begin, re-verifying
/// its integrity and — when `expected_version` is given (the remote
/// contract) — requiring an exact semver match against the installed
/// manifest. Shared by the one-shot run path and the streaming-import
/// session begin so both gate the package identically.
pub(crate) fn load_for_version(
    installer: &ConnectorInstaller,
    id: &str,
    expected_version: Option<&str>,
) -> Result<LoadedConnector, String> {
    let loaded = load_installed(installer, id)?;
    if let Some(expected) = expected_version {
        let installed = loaded
            .manifest
            .version()
            .map_err(|error| error.to_string())?;
        let requested = semver::Version::parse(expected)
            .map_err(|_| format!("requested version {expected:?} is not semver"))?;
        if installed != requested {
            return Err(format!(
                "connector {id:?} version mismatch: installed {installed}, requested {requested}"
            ));
        }
    }
    Ok(loaded)
}

/// Load an installed connector with the id validated first: the id is
/// joined onto the install root, so anything that is not a single safe
/// path component is refused before any path work.
fn load_installed(installer: &ConnectorInstaller, id: &str) -> Result<LoadedConnector, String> {
    if !valid_connector_id(id) {
        return Err(format!("invalid connector id: {id:?}"));
    }
    installer.load(id).map_err(|error| error.to_string())
}

/// The connector id rule shared with the manifest validation and the
/// kernel's parameter matrix: non-empty lowercase `[a-z0-9._-]`, a single
/// path component (`.`/`..` excluded — the id is joined onto the install
/// root).
fn valid_connector_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

#[cfg(test)]
#[path = "connectors_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "connectors_runtime_tests.rs"]
mod runtime_tests;

#[cfg(test)]
#[path = "connectors_run_contract_tests.rs"]
mod run_contract_tests;
