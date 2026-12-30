use kernel::service::MundusCoreService;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

fn copy_fixture() -> (tempfile::TempDir, String) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/old-db/ark.db");
    let directory = tempfile::tempdir().expect("old-db fixture temp dir");
    let path = directory.path().join("ark.db");
    std::fs::copy(&fixture, &path).expect("copy old-db fixture");
    let path = path.to_string_lossy().into_owned();
    (directory, path)
}

#[tokio::test]
async fn old_database_with_pomodoro_and_integration_rows_still_opens_and_reads() {
    let (_directory, path) = copy_fixture();

    let connection = store::open::open_db(&path).expect("old-db opens with sqlite");
    for table in [
        "integration_configurations",
        "authorized_nodes",
        "integration_node_grants",
        "integration_credential_envelopes",
        "integration_refresh_leases",
    ] {
        let count: i64 = connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("integration table remains readable");
        assert_eq!(count, 1, "{table} row must survive the upgrade");
    }
    drop(connection);

    let service = MundusCoreService::open(path)
        .await
        .expect("old database opens with the current service");
    let entries = service
        .call("objects.list", json!({"typeId": "core.time-entry"}))
        .await
        .expect("old time entries list");
    assert_eq!(entries.as_array().map(Vec::len), Some(3));

    for id in ["old-pomodoro-1", "old-pomodoro-2"] {
        let object = service
            .call("objects.get", json!({"id": id}))
            .await
            .expect("old pomodoro entry reads");
        assert_eq!(object["propsJson"]["source"], "pomodoro");
    }
    let manual = service
        .call("objects.get", json!({"id": "old-manual-1"}))
        .await
        .expect("old manual entry reads");
    assert_eq!(manual["propsJson"]["source"], "manual");

    service
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .expect("service shuts down");
}

/// The rename must not orphan old-format databases: a fixture created by the
/// previous brand still accepts writes through the current op surface, and
/// every syncable write advances the sync version vector in the same
/// transaction (docs/write-boundary.md).
#[tokio::test]
async fn old_database_accepts_writes_and_advances_the_sync_version() {
    let (_directory, path) = copy_fixture();

    let service = MundusCoreService::open(path)
        .await
        .expect("old database opens with the current service");

    let version_key = "lan_sync.version_vector";
    let before = service
        .call("kv.get", json!({ "key": version_key }))
        .await
        .expect("sync version vector reads on the old database");
    let before_text = before.to_string();
    assert!(
        before_text.contains("old-pomodoro-1"),
        "old revisions are present before the write: {before_text}"
    );
    assert!(!before_text.contains("post-rename-write-1"));

    service
        .call(
            "objects.upsert",
            json!({
                "object": {
                    "id": "post-rename-write-1",
                    "typeId": "core.time-entry",
                    "typeVersion": "0.1.0",
                    "title": "Post-rename write",
                    "contentJson": {"type": "doc", "content": []},
                    "propsJson": {
                        "startedAt": "2026-11-06T10:00:00.000Z",
                        "endedAt": "2026-11-06T10:25:00.000Z",
                        "billable": false,
                        "source": "manual",
                        "taskTitle": "Post-rename write",
                        "extensions": {}
                    },
                    "createdAt": "2026-11-06T10:00:00.000Z",
                    "updatedAt": "2026-11-06T10:00:00.000Z",
                    "deletedAt": null
                }
            }),
        )
        .await
        .expect("a write lands on the old-format database");

    let written = service
        .call("objects.get", json!({ "id": "post-rename-write-1" }))
        .await
        .expect("the new object reads back");
    assert_eq!(written["propsJson"]["source"], "manual");
    assert_eq!(written["title"], "Post-rename write");

    let after = service
        .call("kv.get", json!({ "key": version_key }))
        .await
        .expect("sync version vector reads after the write");
    let after_text = after.to_string();
    assert!(
        after_text.contains("post-rename-write-1"),
        "the write advanced the sync version vector in the same transaction: {after_text}"
    );
    assert!(
        after_text.contains("old-pomodoro-1"),
        "old revisions survive the write: {after_text}"
    );
    assert_ne!(before_text, after_text, "the version vector changed");

    service
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .expect("service shuts down");
}

/// A host killed mid-upload leaves a temporary file; the next start removes it.
#[tokio::test]
async fn opening_the_service_removes_leftover_temporary_files() {
    let dir = tempfile::tempdir().expect("data dir");
    std::fs::create_dir(dir.path().join("files")).expect("files dir");
    let leftover = dir.path().join("files/.tmp-1-1");
    std::fs::write(&leftover, b"half").expect("leftover");
    let service = MundusCoreService::open(dir.path().join("ark.db").to_string_lossy().into_owned())
        .await
        .expect("service opens");
    assert!(!leftover.exists());
    // The directory can be removed on Windows only after the database is closed.
    service
        .shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .expect("service shuts down");
}
