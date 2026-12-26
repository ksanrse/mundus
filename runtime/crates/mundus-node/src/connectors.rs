//! The node's connector runtime: local install/list/run plus the host-side
//! execution seam the kernel's management executor delegates remote
//! `connectors.run` requests to.
//!
//! Trust model: installing a package is the local, human-approved act; a
//! self-declared sha256 verifies integrity, never authorization. The remote
//! operation therefore never carries code bytes or paths — it names only
//! `{id, version}` of a package ALREADY INSTALLED in this node's own
//! `<data dir>/connectors/` dir, and this runtime resolves, re-verifies
//! (sha256 against the installed manifest, on every run) and version-checks
//! it locally before running it in an isolated VM. Remote install over P2P
//! is deliberately not offered in this slice.
//!
//! Threading: the QuickJS VM is `!Send` and confined to its thread, so the
//! run happens on a blocking thread while SDK calls bridge back to the async
//! [`MundusCoreHost`] through a channel — the same arrangement the
//! mundus-connectors integration test uses. The kernel service processes
//! those SDK calls on its own worker loop, which stays free while a remote
//! run executes (target-side management execution runs in the sync session
//! task, not the request worker).

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Weak};

use mundus_connectors::{ConnectorInstaller, ConnectorVm, HostOps, VmLimits};
use serde_json::{json, Value};
use tokio::sync::mpsc;

use crate::host::MundusCoreHost;

/// One SDK host call marshalled from the VM thread to the async host.
struct HostCall {
    operation: String,
    params: Value,
    reply: std::sync::mpsc::Sender<Result<Value, String>>,
}

/// The [`HostOps`] bridge installed inside the VM thread: it blocks on the
/// async host through the channel. Blocking is safe here — the VM runs on a
/// dedicated blocking thread, which is exactly what keeps the bridge simple.
struct BridgeHostOps {
    tx: mpsc::Sender<HostCall>,
}

impl HostOps for BridgeHostOps {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        let (reply_tx, reply_rx) = std::sync::mpsc::channel();
        self.tx
            .blocking_send(HostCall {
                operation: operation.to_string(),
                params,
                reply: reply_tx,
            })
            .map_err(|_| "connector host bridge is closed".to_string())?;
        reply_rx
            .recv()
            .map_err(|_| "connector host bridge dropped the reply".to_string())?
    }
}

/// The node's connector runtime, rooted at `<data dir>/connectors/`.
///
/// The host reference is weak on purpose: the kernel service holds this
/// runtime (as the management-executor seam) and the runtime bridges SDK
/// calls to the host — a strong reference would cycle host → service →
/// runtime → host and prevent the host's unique-ownership shutdown.
pub struct NodeConnectorsRuntime {
    installer: ConnectorInstaller,
    host: Weak<MundusCoreHost>,
}

impl NodeConnectorsRuntime {
    /// The runtime for a node data dir, bridging SDK calls to `host`.
    pub fn new(data_dir: &Path, host: &Arc<MundusCoreHost>) -> Arc<Self> {
        Arc::new(Self {
            installer: ConnectorInstaller::new(data_dir),
            host: Arc::downgrade(host),
        })
    }

    /// Local list (GET `/v1/connectors`): every installed connector.
    pub fn list(&self) -> Value {
        let connectors: Vec<Value> = self
            .installer
            .list()
            .iter()
            .map(|connector| {
                json!({
                    "id": connector.manifest.id,
                    "name": connector.manifest.name,
                    "version": connector.manifest.version,
                    "permissions": connector.manifest.permissions,
                })
            })
            .collect();
        json!({ "connectors": connectors })
    }

    /// Local install (POST `/v1/connectors/install` `{path}`) — the human
    /// approval act on this node. The installer verifies the manifest and
    /// the entry sha256 before copying anything.
    pub fn install(&self, source_dir: &Path) -> Result<Value, String> {
        let installed = self
            .installer
            .install(source_dir)
            .map_err(|error| error.to_string())?;
        Ok(json!({
            "id": installed.manifest.id,
            "name": installed.manifest.name,
            "version": installed.manifest.version,
        }))
    }

    /// Local run (POST `/v1/connectors/run` `{id, input}`): run whatever
    /// version is installed, passing `input` to the connector's `main`.
    pub async fn run_local(&self, id: &str, input: Value) -> Result<Value, String> {
        let host = self
            .host
            .upgrade()
            .ok_or_else(|| "node host is shut down".to_string())?;
        run_vm(self.installer.clone(), host, id, None, input).await
    }
}

/// The kernel management-executor seam: remote `connectors.run` names the
/// exact installed version the origin expects; a mismatch is refused rather
/// than silently running a different version than the one named.
impl kernel::service::ConnectorRuntimeHost for NodeConnectorsRuntime {
    fn run(
        &self,
        id: String,
        version: String,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let installer = self.installer.clone();
        let host = self.host.clone();
        Box::pin(async move {
            let host = host
                .upgrade()
                .ok_or_else(|| "node host is shut down".to_string())?;
            run_vm(installer, host, &id, Some(&version), Value::Null).await
        })
    }
}

/// Load, verify and run one installed connector.
///
/// `expected_version` is the remote-run contract (exact semver match against
/// the installed manifest); the local run passes `None`. `installer.load`
/// re-verifies the entry sha256 before every run, so a tampered local
/// package is refused here, and the VM gates every SDK call against the
/// manifest's declared `permissions` before it reaches the host.
async fn run_vm(
    installer: ConnectorInstaller,
    host: Arc<MundusCoreHost>,
    id: &str,
    expected_version: Option<&str>,
    input: Value,
) -> Result<Value, String> {
    // The id is joined onto the install root below; refuse anything that is
    // not a single safe path component before any path work (the kernel's
    // parameter matrix enforces the same rule on the wire — defense in
    // depth, since this runtime is also reachable through local routes).
    if !valid_connector_id(id) {
        return Err(format!("invalid connector id: {id:?}"));
    }
    let loaded = installer.load(id).map_err(|error| error.to_string())?;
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
    let entry_source = loaded.entry_source.clone();
    let manifest = loaded.manifest.clone();
    let (tx, mut rx) = mpsc::channel::<HostCall>(8);
    let forwarder = {
        let host = Arc::clone(&host);
        tokio::spawn(async move {
            while let Some(call) = rx.recv().await {
                let result = host.call(&call.operation, call.params).await;
                let _ = call.reply.send(result);
            }
        })
    };
    // The VM is !Send and confined to its thread: run it on a blocking
    // thread, bridging SDK calls back to the async host through the channel.
    let result = tokio::task::spawn_blocking(move || {
        let vm = ConnectorVm::new(VmLimits::default()).map_err(|error| error.to_string())?;
        let bridge = Arc::new(BridgeHostOps { tx });
        vm.install_sdk(bridge, &manifest.id, &manifest.permissions)
            .map_err(|error| error.to_string())?;
        vm.run_connector_with_input(&entry_source, &input)
            .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| format!("connector task failed: {error}"))?;
    // Wait out the cancelled forwarder so it releases its host clone
    // before the run returns (hosts are unwrapped at shutdown).
    forwarder.abort();
    let _ = forwarder.await;
    result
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
