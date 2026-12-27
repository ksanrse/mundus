//! Route-level wiring tests: the connector control routes against the real
//! in-process host (a throwaway data dir per test), the committed hello
//! fixture, and programmatic packages for the tamper / permission / update
//! cases. The runtime-level tests (local contract + the remote-run seam)
//! live in `connectors_runtime_tests.rs`; the paired end-to-end path
//! (origin to target over iroh) lives in `tests/remote_connector_run.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{execute, install, list, ConnectorsOp};
use crate::host::MundusCoreHost;

const ENTRY: &str = "connector.js";

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hello")
}

/// Write a package directory whose manifest pins the entry's sha256.
fn write_package(dir: &Path, id: &str, version: &str, entry_body: &str, permissions: &[&str]) {
    std::fs::create_dir_all(dir).expect("package dir");
    std::fs::write(dir.join(ENTRY), entry_body).expect("entry file");
    let sha = mundus_connectors::sha256_hex(entry_body.as_bytes());
    let manifest = json!({
        "id": id,
        "name": "Demo",
        "version": version,
        "entry": ENTRY,
        "entrySha256": sha,
        "permissions": permissions,
    });
    std::fs::write(
        dir.join("connector.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest json"),
    )
    .expect("manifest file");
}

async fn open_host(data_dir: &Path) -> Arc<MundusCoreHost> {
    let db_path = data_dir.join("ark.db");
    let db = db_path.to_str().expect("utf-8 db path");
    Arc::new(MundusCoreHost::open(db).await.expect("open host"))
}

async fn close_host(host: Arc<MundusCoreHost>) {
    let host = match Arc::try_unwrap(host) {
        Ok(host) => host,
        Err(_) => panic!("host still shared after the run"),
    };
    host.shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .expect("shutdown host");
}

fn data_dir(temp: &tempfile::TempDir) -> PathBuf {
    let dir = temp.path().join("data");
    std::fs::create_dir_all(&dir).expect("data dir");
    dir
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_list_and_run_fixture_through_the_routes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;

    // Install from the server-local dist dir.
    let installed = execute(
        ConnectorsOp::Install,
        &host,
        &data_dir,
        &json!({ "path": fixture_dir().to_string_lossy() }),
    )
    .await
    .expect("install fixture");
    assert_eq!(installed, json!({ "id": "hello", "version": "0.1.0" }));

    // List shows the installed connector.
    let listed = execute(ConnectorsOp::List, &host, &data_dir, &json!({}))
        .await
        .expect("list");
    assert_eq!(
        listed,
        json!({ "connectors": [{ "id": "hello", "version": "0.1.0", "name": "Hello" }] })
    );

    // Run passes the input through and round-trips the SDK call against the
    // real kernel; a second run (re-run) works the same.
    for _ in 0..2 {
        let ran = execute(
            ConnectorsOp::Run,
            &host,
            &data_dir,
            &json!({ "id": "hello", "input": { "sample": 42 } }),
        )
        .await
        .expect("run fixture");
        let result = &ran["result"];
        assert_eq!(result["hello"], json!("mundus"));
        assert_eq!(result["echo"], json!({ "sample": 42 }));
        assert!(result.get("running").is_some(), "SDK call must round-trip");
    }

    close_host(host).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repeat_import_and_update_work_through_the_install_route() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");

    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &[],
    );
    let body = json!({ "path": source.to_string_lossy() });
    let first = execute(ConnectorsOp::Install, &host, &data_dir, &body)
        .await
        .expect("install 1.0.0");
    assert_eq!(first, json!({ "id": "demo", "version": "1.0.0" }));

    // Repeat import of the same version is a no-op, not an error.
    let again = execute(ConnectorsOp::Install, &host, &data_dir, &body)
        .await
        .expect("repeat import");
    assert_eq!(again, json!({ "id": "demo", "version": "1.0.0" }));

    // A newer version updates in place, no rebuild step.
    write_package(
        &source,
        "demo",
        "1.1.0",
        "function main() { return 11; }",
        &[],
    );
    let updated = execute(ConnectorsOp::Install, &host, &data_dir, &body)
        .await
        .expect("update to 1.1.0");
    assert_eq!(updated, json!({ "id": "demo", "version": "1.1.0" }));
    let listed = list(&data_dir).expect("list");
    assert_eq!(listed["connectors"][0]["version"], json!("1.1.0"));

    // A strictly older candidate is refused.
    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &[],
    );
    let error = execute(ConnectorsOp::Install, &host, &data_dir, &body)
        .await
        .expect_err("older version must be refused");
    assert_eq!(error.0, hyper::StatusCode::BAD_REQUEST);

    close_host(host).await;
}

#[test]
fn tampered_package_is_refused_by_the_install_route() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &[],
    );
    std::fs::write(source.join(ENTRY), "function main() { return 2; }").expect("tamper");

    let error = install(&data_dir, &json!({ "path": source.to_string_lossy() }))
        .expect_err("tampered package must be refused");
    assert_eq!(error.0, hyper::StatusCode::BAD_REQUEST);
    assert!(error.1.contains("integrity"), "got: {}", error.1);
    assert!(list(&data_dir).expect("list")["connectors"]
        .as_array()
        .expect("array")
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undeclared_permission_is_refused_before_the_host() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main(input) { return mundus.time.running({}); }",
        &[],
    );
    execute(
        ConnectorsOp::Install,
        &host,
        &data_dir,
        &json!({ "path": source.to_string_lossy() }),
    )
    .await
    .expect("install");

    let error = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({ "id": "demo" }),
    )
    .await
    .expect_err("undeclared permission must be refused");
    assert_eq!(error.0, hyper::StatusCode::FORBIDDEN);
    assert!(
        error.1.contains("has not declared permission"),
        "got: {}",
        error.1
    );

    close_host(host).await;
}

#[test]
fn committed_fixture_hash_pin_is_not_stale() {
    // Guards the fixture's entrySha256 against accidental edits (line
    // endings included); the wiring tests above install this fixture.
    let fixture = fixture_dir();
    let manifest = mundus_connectors::ConnectorManifest::parse(
        &std::fs::read_to_string(fixture.join("connector.json")).expect("fixture manifest"),
    )
    .expect("fixture manifest parses");
    let actual =
        mundus_connectors::file_sha256(&fixture.join(&manifest.entry)).expect("fixture entry");
    assert_eq!(
        actual, manifest.entry_sha256,
        "fixture entrySha256 is stale"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_requires_an_installed_connector_id() {
    let temp = tempfile::tempdir().expect("tempdir");
    let data_dir = data_dir(&temp);
    let host = open_host(&data_dir).await;

    let error = install(&data_dir, &json!({})).expect_err("path is required");
    assert_eq!(error.0, hyper::StatusCode::BAD_REQUEST);

    // A run for an id that was never installed is refused before any VM.
    let error = execute(
        ConnectorsOp::Run,
        &host,
        &data_dir,
        &json!({ "id": "nope" }),
    )
    .await
    .expect_err("uninstalled id must be refused");
    assert_eq!(error.0, hyper::StatusCode::BAD_REQUEST);

    close_host(host).await;
}
