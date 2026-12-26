//! Integration test: the demo «hello» connector installed from its package
//! directory runs inside the real in-process node host
//! (`mundus_node::host::MundusCoreHost` on a throwaway data dir) and its
//! SDK call round-trips through the kernel.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mundus_connectors::{ConnectorInstaller, ConnectorVm, HostOps, VmLimits};
use serde_json::Value;

type Request = (String, Value, Sender<Result<Value, String>>);

/// The node host on a dedicated worker thread: `HostOps::call` is sync
/// (the VM thread blocks on it), the host itself is async.
struct NodeHost {
    tx: Option<Sender<Request>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl NodeHost {
    fn open(db_path: &Path) -> Self {
        let (tx, rx) = channel::<Request>();
        let db_path = db_path.to_path_buf();
        let worker = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            runtime.block_on(async move {
                let db = db_path.to_string_lossy().into_owned();
                let host = mundus_node::host::MundusCoreHost::open(&db)
                    .await
                    .expect("open node host");
                while let Ok((operation, params, respond)) = rx.recv() {
                    let result = host.call(&operation, params).await;
                    if respond.send(result).is_err() {
                        break;
                    }
                }
                host.shutdown(Instant::now() + Duration::from_secs(5))
                    .await
                    .expect("shutdown node host");
            });
        });
        Self {
            tx: Some(tx),
            worker: Some(worker),
        }
    }
}

impl HostOps for NodeHost {
    fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        let (respond_tx, respond_rx) = channel();
        self.tx
            .as_ref()
            .expect("host open")
            .send((operation.to_owned(), params, respond_tx))
            .map_err(|error| format!("host worker gone: {error}"))?;
        respond_rx
            .recv()
            .map_err(|error| format!("host worker gone: {error}"))?
    }
}

impl Drop for NodeHost {
    fn drop(&mut self) {
        // Closing the request channel ends the worker loop, which shuts the
        // host down; join so no thread outlives the test.
        drop(self.tx.take());
        if let Some(worker) = self.worker.take() {
            worker.join().expect("host worker joins");
        }
    }
}

#[test]
fn hello_connector_runs_inside_the_node_host() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");

    let installer = ConnectorInstaller::new(&data_dir);
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hello");
    installer.install(&fixture).expect("install hello");
    let loaded = installer.load("hello").expect("load hello");

    let host = NodeHost::open(&data_dir.join("ark.db"));
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    vm.install_sdk(Arc::new(host), "hello", &loaded.manifest.permissions)
        .expect("install sdk");
    let result = vm.run_connector(&loaded.entry_source).expect("run hello");

    assert_eq!(result.get("hello").and_then(Value::as_str), Some("mundus"));
    assert!(
        result.get("running").is_some(),
        "the time.running SDK call must round-trip through the node host, got: {result}"
    );
}

#[test]
fn hello_connector_is_refused_without_its_permission() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = temp.path().join("data");
    std::fs::create_dir_all(&data_dir).expect("data dir");

    let installer = ConnectorInstaller::new(&data_dir);
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hello");
    installer.install(&fixture).expect("install hello");
    let loaded = installer.load("hello").expect("load hello");

    let host = NodeHost::open(&data_dir.join("ark.db"));
    let vm = ConnectorVm::new(VmLimits::default()).expect("vm");
    // No permissions declared: the SDK call inside main() must throw.
    vm.install_sdk(Arc::new(host), "hello", &[])
        .expect("install sdk");
    let error = vm
        .run_connector(&loaded.entry_source)
        .expect_err("undeclared permission must fail the run");
    assert!(
        error.to_string().contains("has not declared permission"),
        "got: {error}"
    );
}
