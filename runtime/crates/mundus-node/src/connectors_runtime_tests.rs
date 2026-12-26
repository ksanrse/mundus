//! Runtime-level tests: the node's connector runtime directly — the local
//! install/list/run contract and the run-by-id-and-version seam the
//! kernel's management executor delegates remote `connectors.run` to. The
//! route-level tests live in `connectors_tests.rs`; the paired end-to-end
//! path (origin to target over iroh) lives in `tests/remote_connector_run.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::NodeConnectorsRuntime;
use crate::host::MundusCoreHost;
use kernel::service::ConnectorRuntimeHost;

/// The echo fixture: passes its input through and calls one declared SDK
/// op, so a successful run proves both the input plumbing and the SDK
/// round-trip through the node's own kernel host.
const ECHO_SOURCE: &str = r#"function main(input) {
  const running = mundus.time.running({});
  return { echo: input === undefined ? null : input, running: running };
}
"#;

/// The nosy fixture: calls an SDK op it did not declare in `permissions`.
const NOSY_SOURCE: &str = r#"function main(input) {
  return { secret: mundus.kv.get({ key: "alpha" }) };
}
"#;

/// A node host on a throwaway data dir with its connector runtime.
struct TestNode {
    dir: tempfile::TempDir,
    host: Arc<MundusCoreHost>,
    runtime: Arc<NodeConnectorsRuntime>,
}

impl TestNode {
    async fn open() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        let db_path = dir.path().join("ark.db");
        let host = Arc::new(
            MundusCoreHost::open(&db_path.to_string_lossy())
                .await
                .expect("open node host"),
        );
        let runtime = NodeConnectorsRuntime::new(dir.path(), &host);
        Self { dir, host, runtime }
    }

    fn data_dir(&self) -> &Path {
        self.dir.path()
    }

    async fn shutdown(self) {
        drop(self.runtime);
        let host = Arc::try_unwrap(self.host)
            .map_err(|_| "unique host arc")
            .expect("unique host arc");
        host.shutdown(Instant::now() + Duration::from_secs(5))
            .await
            .expect("shutdown node host");
    }
}

/// Write a self-consistent fixture package (manifest + entry whose sha256
/// the manifest pins) into a temp dir and return the package dir. The
/// package is valid by construction — installing it is the approval act.
fn write_fixture_package(
    root: &Path,
    id: &str,
    version: &str,
    entry_source: &str,
    permissions: &[&str],
) -> PathBuf {
    let package = root.join(format!("pkg-{id}"));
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_install_list_and_run_round_trip() {
    let node = TestNode::open().await;
    let package = write_fixture_package(
        node.data_dir(),
        "echo",
        "0.1.0",
        ECHO_SOURCE,
        &["time.running"],
    );

    let installed = node.runtime.install(&package).expect("install echo");
    assert_eq!(installed["id"], json!("echo"));
    assert_eq!(installed["version"], json!("0.1.0"));

    let list = node.runtime.list();
    let connectors = list["connectors"].as_array().expect("connectors array");
    assert_eq!(connectors.len(), 1, "{list}");
    assert_eq!(connectors[0]["id"], json!("echo"));
    assert_eq!(connectors[0]["version"], json!("0.1.0"));
    assert_eq!(connectors[0]["name"], json!("echo"));

    // The run passes the input to main() and the SDK call round-trips
    // through the node's own kernel host.
    let result = node
        .runtime
        .run_local("echo", json!({ "a": 1 }))
        .await
        .expect("run echo");
    assert_eq!(result["echo"], json!({ "a": 1 }), "{result}");
    assert!(
        result.get("running").is_some(),
        "the SDK call must round-trip through the host: {result}"
    );

    // A repeat run works (fresh VM per run, no shared state).
    let again = node
        .runtime
        .run_local("echo", json!("second"))
        .await
        .expect("repeat run");
    assert_eq!(again["echo"], json!("second"), "{again}");

    node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_run_requires_the_exact_installed_version() {
    let node = TestNode::open().await;
    let package = write_fixture_package(
        node.data_dir(),
        "echo",
        "0.1.0",
        ECHO_SOURCE,
        &["time.running"],
    );
    node.runtime.install(&package).expect("install echo");

    // A version the target did not install is refused, not silently
    // substituted with what happens to be installed.
    let mismatch = node
        .runtime
        .run("echo".to_string(), "0.2.0".to_string(), None)
        .await
        .expect_err("version mismatch must refuse");
    assert!(
        mismatch.contains("version mismatch"),
        "unexpected refusal: {mismatch}"
    );
    let not_semver = node
        .runtime
        .run("echo".to_string(), "latest".to_string(), None)
        .await
        .expect_err("a non-semver request must refuse");
    assert!(not_semver.contains("not semver"), "{not_semver}");

    // The exact installed version runs.
    let ok = node
        .runtime
        .run("echo".to_string(), "0.1.0".to_string(), None)
        .await
        .expect("exact version runs");
    assert!(
        ok.get("running").is_some(),
        "the SDK call must round-trip through the host: {ok}"
    );

    node.shutdown().await;
}

/// The security negative test: a package carrying a CORRECT self-consistent
/// hash (valid manifest, matching entrySha256) that the target never
/// installed must be refused — a self-declared hash is integrity, not
/// authorization — and the target's install dir stays untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_run_of_package_unknown_to_the_target_is_refused_and_installs_untouched() {
    let node = TestNode::open().await;
    // The package exists on disk with a valid self-consistent hash — the
    // way it would on the ORIGIN node — but this node never installed it.
    let package = write_fixture_package(
        node.data_dir(),
        "ghost",
        "0.1.0",
        ECHO_SOURCE,
        &["time.running"],
    );
    let package_bytes_before = std::fs::read(package.join("entry.js")).expect("entry bytes");

    let refusal = node
        .runtime
        .run("ghost".to_string(), "0.1.0".to_string(), None)
        .await
        .expect_err("an uninstalled package must be refused");
    assert!(
        refusal.contains("not installed"),
        "unexpected refusal: {refusal}"
    );

    // No execution, no install side effect: the connectors dir was never
    // created and the package on disk is byte-identical.
    assert!(
        !node.data_dir().join("connectors").exists(),
        "a refused run must not create the install dir"
    );
    assert_eq!(
        std::fs::read(package.join("entry.js")).expect("entry bytes"),
        package_bytes_before
    );
    assert_eq!(
        node.runtime.list()["connectors"],
        json!([]),
        "nothing may appear installed"
    );

    node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tampered_installed_package_is_refused_at_run_time() {
    let node = TestNode::open().await;
    let package = write_fixture_package(
        node.data_dir(),
        "echo",
        "0.1.0",
        ECHO_SOURCE,
        &["time.running"],
    );
    node.runtime.install(&package).expect("install echo");

    // Tamper with the INSTALLED entry after install; the loader re-verifies
    // the sha256 before every run, so both the local and the remote seam
    // refuse.
    let installed_entry = node
        .data_dir()
        .join("connectors")
        .join("echo")
        .join("entry.js");
    let mut bytes = std::fs::read(&installed_entry).expect("installed entry");
    bytes.extend_from_slice(b"// tampered\n");
    std::fs::write(&installed_entry, bytes).expect("tamper entry");

    let local = node
        .runtime
        .run_local("echo", Value::Null)
        .await
        .expect_err("tampered package must refuse");
    assert!(
        local.contains("integrity mismatch"),
        "unexpected refusal: {local}"
    );
    let remote = node
        .runtime
        .run("echo".to_string(), "0.1.0".to_string(), None)
        .await
        .expect_err("tampered package must refuse remotely too");
    assert!(
        remote.contains("integrity mismatch"),
        "unexpected refusal: {remote}"
    );

    node.shutdown().await;
}

/// Renamed from `undeclared_permission_is_refused_before_the_host` (the
/// route-level test in `connectors_tests.rs` keeps that name): this one
/// drives the runtime directly instead of the route.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_run_refuses_undeclared_permission_before_the_host() {
    let node = TestNode::open().await;
    let package = write_fixture_package(node.data_dir(), "nosy", "0.1.0", NOSY_SOURCE, &[]);
    node.runtime.install(&package).expect("install nosy");

    // The SDK dispatch checks the manifest's declared permissions before
    // any host call, so the run fails with the permission refusal.
    let refusal = node
        .runtime
        .run_local("nosy", Value::Null)
        .await
        .expect_err("undeclared permission must refuse");
    assert!(
        refusal.contains("has not declared permission"),
        "unexpected refusal: {refusal}"
    );

    node.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_connector_ids_are_refused_before_any_path_work() {
    let node = TestNode::open().await;
    for bad_id in ["../etc", "..", ".", "Hello", "a/b", ""] {
        let refusal = node
            .runtime
            .run_local(bad_id, Value::Null)
            .await
            .expect_err("invalid id must refuse");
        assert!(
            refusal.contains("invalid connector id"),
            "id {bad_id:?}: unexpected refusal: {refusal}"
        );
    }
    assert!(!node.data_dir().join("connectors").exists());
    node.shutdown().await;
}
