//! Shared helpers for the connector write tests (test-only).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::host::MundusCoreHost;

pub(crate) const ENTRY: &str = "connector.js";

pub(crate) fn valid_props() -> Value {
    json!({
        "activity": "run",
        "startedAt": "2026-01-01T10:00:00.000Z",
        "durationSec": 1800,
        "source": "e2e",
        "sourceId": "w1",
    })
}

pub(crate) fn data_dir(temp: &tempfile::TempDir) -> PathBuf {
    let dir = temp.path().join("data");
    std::fs::create_dir_all(&dir).expect("data dir");
    dir
}

pub(crate) async fn open_host(data_dir: &Path) -> Arc<MundusCoreHost> {
    let db_path = data_dir.join("ark.db");
    let db = db_path.to_str().expect("utf-8 db path");
    Arc::new(MundusCoreHost::open(db).await.expect("open host"))
}

pub(crate) async fn close_host(host: Arc<MundusCoreHost>) {
    let host = match Arc::try_unwrap(host) {
        Ok(host) => host,
        Err(_) => panic!("host still shared after the run"),
    };
    host.shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .expect("shutdown host");
}

/// Write a package directory whose manifest pins the entry's sha256.
pub(crate) fn write_package(dir: &Path, id: &str, entry_body: &str, permissions: &[&str]) {
    std::fs::create_dir_all(dir).expect("package dir");
    std::fs::write(dir.join(ENTRY), entry_body).expect("entry file");
    let manifest = json!({
        "id": id,
        "name": "Demo",
        "version": "1.0.0",
        "entry": ENTRY,
        "entrySha256": mundus_connectors::sha256_hex(entry_body.as_bytes()),
        "permissions": permissions,
    });
    std::fs::write(
        dir.join("connector.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest json"),
    )
    .expect("manifest file");
}

/// Assert that no object landed for `id`: the read-back either refuses or
/// returns a value that carries no object fields.
pub(crate) fn assert_no_object(read_back: Result<Value, String>, id: &str) {
    match read_back {
        Err(_) => {}
        Ok(value) => assert!(
            value.get("propsJson").is_none() && value.get("id").is_none(),
            "no object may land for {id}, got: {value}"
        ),
    }
}
