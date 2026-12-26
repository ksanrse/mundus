use super::*;

fn put(dir: &Path, rel: &str, bytes: usize) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![0_u8; bytes]).unwrap();
}

fn bytes_of(value: &Value, id: &str) -> u64 {
    value["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .map(|c| c["bytes"].as_u64().unwrap())
        .unwrap_or(0)
}

/// The layout mirrors the real data dir: ark.db sidecars, backups, the package
/// store, updates, indexes and stray files.
#[test]
fn storage_breakdown_splits_known_dirs_and_buckets_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "ark.db", 4096);
    put(root, "ark.db-wal", 10);
    put(root, "backups/mundus-core-backup.db", 100);
    put(root, "backups/ark.db-shm", 5);
    put(root, "models/other.bin", 30);
    put(root, "packages/blobs/deadbeef.bin", 400);
    put(root, "updates/Mundus-Setup-0.9.37.exe", 317);
    put(root, "file-index.db", 120);
    put(root, "app-index.db-wal", 18);
    put(root, "legacy-quarantine/old.zip", 124);
    put(root, "stray.tmp.1", 7);

    // The page-level parts arrive from the store-owned kernel read
    // (`storage.breakdown`); the inventory threads them into the database
    // category. The dbstat attribution itself is tested in the store crate.
    let parts = json!([
        {"id":"usage_tracker", "label":"История активности", "bytes":64},
        {"id":"objects", "label":"Задачи, проекты и другие записи", "bytes":32}
    ]);
    let breakdown = storage_breakdown(root, &root.join("packages"), Some(&parts));
    let categories = breakdown["categories"].as_array().unwrap();
    let db_bytes = bytes_of(&breakdown, "database");
    assert!(db_bytes > 10, "ark.db pages + wal");
    assert_eq!(bytes_of(&breakdown, "backups"), 105);
    assert_eq!(bytes_of(&breakdown, "packages"), 400);
    assert_eq!(bytes_of(&breakdown, "updates"), 317);
    assert_eq!(bytes_of(&breakdown, "file_index"), 120);
    assert_eq!(bytes_of(&breakdown, "app_index"), 18);
    // legacy-quarantine is its own row, not «Прочее» — the page offers
    // «Очистить» for it.
    assert_eq!(bytes_of(&breakdown, "legacy_quarantine"), 124);
    assert_eq!(bytes_of(&breakdown, "other"), 7 + 30);
    assert_eq!(
        breakdown["total_bytes"].as_u64().unwrap(),
        categories
            .iter()
            .map(|c| c["bytes"].as_u64().unwrap())
            .sum::<u64>(),
        "total is the sum of categories, no hidden bytes"
    );

    let detail = categories.iter().find(|c| c["id"] == "database").unwrap()["detail"]
        .as_array()
        .unwrap()
        .clone();
    let usage = detail.iter().find(|d| d["id"] == "usage_tracker").unwrap()["bytes"]
        .as_u64()
        .unwrap();
    let objects = detail.iter().find(|d| d["id"] == "objects").unwrap()["bytes"]
        .as_u64()
        .unwrap();
    assert_eq!(usage, 64, "kernel parts land in the database detail");
    assert_eq!(objects, 32, "kernel parts land in the database detail");
}

#[test]
fn storage_breakdown_on_empty_dir_reports_zero() {
    let dir = tempfile::tempdir().unwrap();
    let breakdown = storage_breakdown(dir.path(), &dir.path().join("packages"), None);
    assert_eq!(breakdown["total_bytes"], 0);
    // Database is always listed so the UI has a stable anchor.
    assert!(breakdown["categories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == "database"));
}

/// A corrupt or non-sqlite ark.db must not kill the breakdown: categories
/// still carry their byte counts and the database entry just has no detail.
#[test]
fn storage_breakdown_survives_a_non_sqlite_mundus_core_db() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "ark.db", 4096); // zeroed pages — not a sqlite header
    put(root, "updates/x.bin", 5);
    let breakdown = storage_breakdown(root, &root.join("packages"), None);
    let database = breakdown["categories"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "database")
        .unwrap();
    assert_eq!(database["bytes"].as_u64().unwrap(), 4096);
    assert!(
        database.get("detail").is_none(),
        "corrupt db must omit detail, got {database}"
    );
    assert_eq!(bytes_of(&breakdown, "updates"), 5);
}

/// A directory symlink pointing back at its parent must be counted once as
/// a link and never descended into — no infinite recursion, no double count.
#[test]
fn storage_breakdown_does_not_descend_into_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    put(root, "real/payload.bin", 64);
    crate::test_links::link_dir(&root.join("real"), &root.join("link")).expect("junction");
    let breakdown = storage_breakdown(root, &root.join("packages"), None);
    let other = bytes_of(&breakdown, "other");
    // The link contributes only its own record: on unix a symlink's
    // metadata length is the target path's length, on Windows a junction
    // reports 0 — never the target's payload again.
    let link_len = std::fs::symlink_metadata(root.join("link")).unwrap().len();
    assert_eq!(
        other,
        64 + link_len,
        "link counted once, target payload not doubled: {breakdown}"
    );
    // The walk completing at all is the point — a descent into `link` would
    // have made it 128+ or hung.
}

#[tokio::test]
async fn data_storage_runs_off_the_request_loop() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "updates/x.bin", 5);
    let value = installed_storage(dir.path().to_path_buf(), dir.path().join("packages"), None)
        .await
        .unwrap();
    assert_eq!(bytes_of(&value, "updates"), 5);
}

#[tokio::test]
async fn dev_engine_inventory_uses_installed_data_and_packages() {
    let dev = tempfile::tempdir().unwrap();
    let state = ManagerState::new(dev.path().to_path_buf());
    put(dev.path(), "dev-only-storage-fixture/payload", 123);
    put(dev.path(), "packages/dev-only-package-fixture/payload", 456);
    // The page breakdown is fetched from the kernel, so the test engine
    // hosts a real (fixture) Mundus Core like the data tests do.
    let mundus_core = std::sync::Arc::new(
        crate::mundus_core_host::MundusCoreHost::open(dev.path().join("ark.db").to_str().unwrap())
            .await
            .unwrap(),
    );
    let value = state
        .data_storage(&dev.path().join("packages"), &mundus_core)
        .await
        .unwrap();
    assert_eq!(
        value["data_dir"],
        json!(crate::data_dir::mundus_config_dir().unwrap())
    );
    let response = value.to_string();
    assert!(!response.contains("dev-only-storage-fixture"));
    assert!(!response.contains("dev-only-package-fixture"));
    assert!(!response.contains(&dev.path().to_string_lossy().into_owned()));
    let mundus_core = std::sync::Arc::try_unwrap(mundus_core);
    let mundus_core = mundus_core.unwrap_or_else(|_| panic!("test released Mundus Core handles"));
    mundus_core
        .shutdown(std::time::Instant::now() + std::time::Duration::from_secs(30))
        .await
        .unwrap();
}
