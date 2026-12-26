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

    /// A node whose import sessions publish through an explicit batch
    /// publisher — the seam tests use to mock the kernel's
    /// `objects.upsert.batch` (PR #412) until the branches merge.
    pub async fn open_with_batch_publisher(
        device_id: &str,
        batch_publisher: Arc<dyn mundus_node::connector_import::BatchPublisher>,
    ) -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("ark.db");
        let host = Arc::new(
            MundusCoreHost::open(&db_path.to_string_lossy())
                .await
                .expect("open node host"),
        );
        let runtime =
            NodeConnectorsRuntime::with_batch_publisher(dir.path(), &host, batch_publisher);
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
        self.try_start_sync()
            .await
            .expect("start iroh sync with the mgmt secret");
    }

    /// Ephemeral-port race: free_port() releases the port before sync.start
    /// binds it, and under parallel test load another process can grab it
    /// first (os error 10048, "address already in use"). Retry with a fresh
    /// port a few times before giving up.
    async fn try_start_sync(&self) -> Result<(), String> {
        let mut last_error = String::new();
        for _ in 0..5 {
            let port = free_port();
            let result = self
                .call(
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
                .await;
            match result {
                Ok(_) => return Ok(()),
                Err(message) if message.contains("Failed to bind") || message.contains("10048") => {
                    last_error = message;
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                Err(message) => return Err(message),
            }
        }
        Err(format!("port bind retries exhausted: {last_error}"))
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

// ---------------------------------------------------------------------------
// Streaming-import (contract v3) helpers
// ---------------------------------------------------------------------------

/// A streaming entry that writes one `core.workout` per completed row
/// through the permission-gated SDK write op and answers the import
/// result on the done window. The parse carry lives in VM globals, so a
/// row split across two windows parses exactly once.
pub const IMPORTER_ENTRY: &str = r#"var carry = "";
var rows = 0;
function main(input) {
  var s = input.stream;
  carry += s.text;
  var lines = carry.split("\n");
  carry = lines.pop();
  for (var i = 0; i < lines.length; i++) {
    var line = lines[i];
    if (line.length === 0) { continue; }
    var cols = line.split(",");
    rows += 1;
    mundus.objects.upsert({
      id: "w-" + rows,
      typeId: "core.workout",
      props: {
        activity: cols[0],
        startedAt: cols[1],
        durationSec: Number(cols[2]),
        source: "stream-import",
        sourceId: "w-" + rows,
      },
    });
  }
  if (s.done) {
    carry = "";
    return { ok: true, counts: { rows: rows }, items: [] };
  }
  return { ok: true, seq: s.seq };
}
"#;

/// A measuring entry: counts rows and bytes in VM globals across windows
/// without SDK calls — keeps the multi-MiB e2e fast while proving the
/// windowed feed, the carry and the done result.
pub const MEASURE_ENTRY: &str = r#"var carry = "";
var rows = 0;
var bytes = 0;
function main(input) {
  var s = input.stream;
  bytes += s.text.length;
  carry += s.text;
  var lines = carry.split("\n");
  carry = lines.pop();
  for (var i = 0; i < lines.length; i++) {
    if (lines[i].length > 0) { rows += 1; }
  }
  if (s.done) {
    if (carry.length > 0) { rows += 1; carry = ""; }
    return { ok: true, counts: { rows: rows, bytes: bytes }, items: [] };
  }
  return { ok: true, seq: s.seq };
}
"#;

/// Slice `text` into windows of at most `size` bytes at UTF-8 character
/// boundaries — what the manager does with File.slice per chunk (never a
/// whole-file read). Windows may be smaller than the 256 KiB maximum.
pub fn windows(text: &str, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + size).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        out.push(text[start..end].to_string());
        start = end;
    }
    out
}

pub fn import_begin_params(id: &str, version: &str, file_name: &str, total_bytes: usize) -> Value {
    json!({
        "connector_id": id,
        "connector_version": version,
        "file_name": file_name,
        "total_bytes": total_bytes,
    })
}

pub fn import_chunk_params(import_id: &str, seq: usize, text: &str) -> Value {
    json!({
        "import_id": import_id,
        "seq": seq,
        "text": text,
    })
}

pub fn import_session_params(import_id: &str) -> Value {
    json!({ "import_id": import_id })
}

/// The target's temp spool file for one import session.
pub fn import_spool_file(node: &TestNode, import_id: &str) -> PathBuf {
    node.data_dir()
        .join("import-spool")
        .join(format!("{import_id}.part"))
}

/// The target's phase-1 stage spool for one import session.
pub fn import_stage_file(node: &TestNode, import_id: &str) -> PathBuf {
    node.data_dir()
        .join("import-spool")
        .join(format!("{import_id}.stage.jsonl"))
}

/// The target's phase-2 publish spool for one import session.
pub fn import_publish_file(node: &TestNode, import_id: &str) -> PathBuf {
    node.data_dir()
        .join("import-spool")
        .join(format!("{import_id}.publish.jsonl"))
}
