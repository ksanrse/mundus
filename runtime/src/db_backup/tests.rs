use super::*;

#[test]
fn parses_backup_timestamp_round_trip() {
    let ts = DateTime::parse_from_rfc3339("2026-05-18T15:30:45Z")
        .unwrap()
        .with_timezone(&Utc);
    let name = backup_filename(ts);
    let parsed = parse_backup_timestamp(&name).expect("должен распарситься");
    assert_eq!(parsed, ts);
}

#[test]
fn parses_legacy_and_manifest_backup_filenames() {
    let timestamp = "2026-05-18-153045";
    assert!(parse_backup_timestamp(&format!("ark.db.backup-v1-{timestamp}")).is_some());
    assert!(parse_backup_timestamp(&format!("ark.db.backup-{timestamp}")).is_some());
}

#[test]
fn rejects_non_backup_filename() {
    assert!(parse_backup_timestamp("ark.db").is_none());
    assert!(parse_backup_timestamp("ark.db.backup-not-a-date").is_none());
    assert!(parse_backup_timestamp("random.txt").is_none());
}

#[test]
fn snapshot_id_accepts_only_backup_basenames() {
    let params = serde_json::json!({ "backup_id": "ark.db.backup-2026-09-16-153045" });
    assert_eq!(
        snapshot_id(&params).unwrap(),
        "ark.db.backup-2026-09-16-153045"
    );
    let manifest_id = serde_json::json!({ "backup_id": "ark.db.backup-v1-2026-09-16-153045" });
    assert_eq!(
        snapshot_id(&manifest_id).unwrap(),
        "ark.db.backup-v1-2026-09-16-153045"
    );
    for bad in [
        "",
        "ark.db",
        "ark.db.backup-2026-09-16",
        "ark.db.backup-not-a-date",
        ".restore-rollback-1.db",
        "../ark.db.backup-2026-09-16-153045",
        "sub/ark.db.backup-2026-09-16-153045",
        "ark.db.backup-2026-09-16-153045.db",
    ] {
        let params = serde_json::json!({ "backup_id": bad });
        assert!(snapshot_id(&params).is_err(), "{bad} must be rejected");
    }
    assert!(snapshot_id(&serde_json::json!({})).is_err());
    assert!(snapshot_id(&serde_json::json!({ "backup_id": 42 })).is_err());
}

#[test]
fn rejects_linked_backups_directory() {
    let root = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let backups = root.path().join(BACKUPS_SUBDIR);
    crate::test_links::link_dir(target.path(), &backups).expect("junction");

    assert!(ensure_backups_dir(root.path()).is_err());
}

#[test]
fn allocates_a_unique_name_when_second_resolution_collides() {
    let dir = tempfile::tempdir().unwrap();
    let now = Utc::now();
    std::fs::write(dir.path().join(backup_filename(now)), b"existing").unwrap();

    let (allocated, path) = next_backup_destination(dir.path(), now).unwrap();
    assert_eq!(allocated, now + chrono::Duration::seconds(1));
    assert_eq!(path, dir.path().join(backup_filename(allocated)));
}

#[test]
fn diagnostics_exposes_db_backup_background_worker() {
    // Regression: 2026-06-09. diagnostics.snapshot must expose DB backup
    // background worker state and chunking config in background_workers.
    let snapshot = diagnostics_snapshot();

    assert!(!snapshot.active);
    assert!(snapshot.pages_per_step > 0);
    assert!(snapshot.background_mode);
}

#[tokio::test]
async fn backup_compression_roundtrips_and_removes_plain() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("ark.db.backup-v1-2026-12-13-120000");
    // Текстовая «база» сжимается хорошо.
    std::fs::write(&dest, vec![b'a'; 100_000]).unwrap();
    let gz = compress::compress_backup_file(&dest).await.unwrap();
    assert!(gz.to_string_lossy().ends_with(".gz"));
    assert!(!dest.exists());
    let mut decoder = flate2::read::GzDecoder::new(std::fs::File::open(&gz).unwrap());
    let mut restored = Vec::new();
    std::io::Read::read_to_end(&mut decoder, &mut restored).unwrap();
    assert_eq!(restored.len(), 100_000);
}

#[tokio::test]
async fn prepare_plain_for_core_gunzips_next_to_the_archive() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("roaming");
    let backups = data.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let id = "ark.db.backup-v1-2026-12-13-120000.gz";
    let plain_id = "ark.db.backup-v1-2026-12-13-120000";
    let mut encoder = flate2::write::GzEncoder::new(
        std::fs::File::create(backups.join(id)).unwrap(),
        flate2::Compression::new(6),
    );
    std::io::Write::write_all(&mut encoder, b"db-bytes").unwrap();
    encoder.finish().unwrap();

    // validated_backups_dir ждёт канонический data dir; подаём как есть.
    let (core_id, prepared) = compress::prepare_plain_for_core(&data, id).await.unwrap();
    assert_eq!(core_id, plain_id);
    let plain = prepared.unwrap();
    assert_eq!(std::fs::read(&plain).unwrap(), b"db-bytes");

    // Повторный вызов не перезаписывает существующий plain.
    let (core_id2, prepared2) = compress::prepare_plain_for_core(&data, id).await.unwrap();
    assert_eq!(core_id2, plain_id);
    assert!(prepared2.is_none());
}
