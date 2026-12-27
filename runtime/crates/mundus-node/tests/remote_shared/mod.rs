//! Shared harness for the remote connector run integration tests: two fully
//! paired node hosts over iroh loopback, driven entirely through the public
//! host API (`MundusCoreHost::call`) — the same operations the node's
//! control routes use.
//!
//! Included via `mod remote_shared;` from each test crate in this directory;
//! not every crate uses every helper.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mundus_node::connectors::NodeConnectorsRuntime;
use mundus_node::host::MundusCoreHost;
use serde_json::{json, Value};

/// The mgmt_v1 capability is only negotiated on HMAC-authenticated offers,
/// so both endpoints run with a shared auth secret.
pub const MGMT_SECRET: &str = "remote-connector-run-test-secret";

pub const ECHO_SOURCE: &str = r#"function main(input) {
  const running = mundus.time.running({});
  return { echo: input === undefined ? null : input, running: running };
}
"#;

pub const NOSY_SOURCE: &str = r#"function main(input) {
  return { secret: mundus.kv.get({ key: "alpha" }) };
}
"#;

pub struct TestNode {
    dir: tempfile::TempDir,
    pub host: Arc<MundusCoreHost>,
    pub runtime: Arc<NodeConnectorsRuntime>,
    pub device_id: String,
}

impl TestNode {
    pub async fn open(device_id: &str) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("ark.db");
        let host = Arc::new(
            MundusCoreHost::open(&db_path.to_string_lossy())
                .await
                .expect("open node host"),
        );
        let runtime = NodeConnectorsRuntime::new(dir.path(), &host);
        host.set_connector_runtime(runtime.clone());
        Self {
            dir,
            host,
            runtime,
            device_id: device_id.to_string(),
        }
    }

    pub fn data_dir(&self) -> &std::path::Path {
        self.dir.path()
    }

    pub async fn call(&self, operation: &str, params: Value) -> Result<Value, String> {
        self.host.call(operation, params).await
    }

    pub async fn start_sync(&self) {
        let port = free_port();
        self.call(
            "sync.start",
            json!({
                "space_id": "conn-relay-test",
                "device_id": self.device_id,
                "device_name": self.device_id,
                "port": port,
                "use_iroh": true,
                "bind": "loopback",
                "discovery_enabled": false,
                "pairing_connect": false,
                "auth_secret": MGMT_SECRET,
            }),
        )
        .await
        .expect("start iroh sync with the mgmt secret");
    }

    pub async fn ticket(&self) -> String {
        wait_until("own iroh ticket", || async {
            self.call("sync.ticket", json!({}))
                .await
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .is_some_and(|ticket| !ticket.is_empty())
        })
        .await;
        self.call("sync.ticket", json!({}))
            .await
            .expect("ticket")
            .as_str()
            .expect("ticket string")
            .to_string()
    }

    pub async fn snapshot(&self) -> Value {
        self.call("sync.snapshot", json!({}))
            .await
            .expect("snapshot")
    }

    /// Run one management operation against `target` through the kernel's
    /// generic relay, returning the value envelope.
    pub async fn node_op(&self, target: &TestNode, op: &str, params: Value) -> Value {
        self.call(
            "sync.node.op",
            json!({
                "node": target.device_id,
                "op": op,
                "params": params,
            }),
        )
        .await
        .expect("node op envelope")
    }

    pub async fn shutdown(self) {
        drop(self.runtime);
        // Every run has completed and the runtime holds only a Weak host
        // reference, so the host arc is unique here.
        let host = Arc::try_unwrap(self.host)
            .map_err(|_| "unique host arc")
            .expect("unique host arc");
        host.shutdown(Instant::now() + Duration::from_secs(5))
            .await
            .expect("shutdown node host");
    }
}

pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

pub async fn wait_until(label: &str, mut condition: impl AsyncFnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition().await {
        assert!(Instant::now() < deadline, "timed out: {label}");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

pub fn peer_online(snapshot: &Value, device_id: &str) -> bool {
    snapshot["peers"].as_array().is_some_and(|peers| {
        peers.iter().any(|peer| {
            peer["device_id"].as_str() == Some(device_id)
                && peer["status"].as_str() == Some("online")
        })
    })
}

pub fn pending_request(snapshot: &Value, device_id: &str) -> bool {
    snapshot["incoming_pairing_requests"]
        .as_array()
        .is_some_and(|requests| {
            requests
                .iter()
                .any(|request| request["device_id"].as_str() == Some(device_id))
        })
}

/// Write a self-consistent fixture package (manifest + entry whose sha256
/// the manifest pins) into the node's data dir and return the package dir.
pub fn write_fixture_package(
    node: &TestNode,
    id: &str,
    version: &str,
    entry_source: &str,
    permissions: &[&str],
) -> std::path::PathBuf {
    let package = node.data_dir().join(format!("pkg-{id}"));
    std::fs::create_dir_all(&package).expect("package dir");
    std::fs::write(package.join("entry.js"), entry_source).expect("entry file");
    let manifest = json!({
        "id": id,
        "name": id,
        "version": version,
        "entry": "entry.js",
        "entrySha256": mundus_connectors::sha256_hex(entry_source.as_bytes()),
        "permissions": permissions,
    });
    std::fs::write(
        package.join(mundus_connectors::MANIFEST_FILE_NAME),
        serde_json::to_string_pretty(&manifest).expect("manifest json"),
    )
    .expect("manifest file");
    package
}

/// Pair `a` and `b` through the public pairing operations and wait until
/// the management channel answers in both directions.
pub async fn pair(a: &TestNode, b: &TestNode) {
    a.start_sync().await;
    b.start_sync().await;
    let ticket = a.ticket().await;
    let reply = b
        .call(
            "sync.pair.connect",
            json!({ "pairing_code": ticket, "bind": "loopback" }),
        )
        .await
        .expect("connect_with_pairing_code must not fail while consent is pending");
    assert_eq!(reply["status"], json!("pending"), "{reply}");
    wait_until("A sees B's consent request", || async {
        pending_request(&a.snapshot().await, &b.device_id)
    })
    .await;
    a.call("sync.pair.accept", json!({ "device_id": b.device_id }))
        .await
        .expect("accept existing iroh peer");
    wait_until("both devices online", || async {
        peer_online(&a.snapshot().await, &b.device_id)
            && peer_online(&b.snapshot().await, &a.device_id)
    })
    .await;
    // The management channel is ready when the status op answers; registry
    // admission (data-ready) lags the hello, so poll the op itself.
    wait_until("mgmt channel answers both ways", || async {
        let ab = a.node_op(b, "status", json!({})).await;
        let ba = b.node_op(a, "status", json!({})).await;
        ab["ok"] == json!(true) && ba["ok"] == json!(true)
    })
    .await;
}

/// Pre-install the bundled-official package on a node at bring-up, before
/// sync ever starts. Today this is the node's own local install path over
/// the committed official package directory (manifest + pinned entry
/// sha256); when the bundled-catalog pre-install lands, this helper is the
/// single seam it plugs into — the remote activation path below does not
/// change.
pub fn preinstall_official_package(node: &TestNode) -> Result<Value, String> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hello");
    node.runtime.install(&fixture)
}
