#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use domain::types::MundusCoreObject;
use rusqlite::Connection;

use super::prune_backup_files;
use crate::content_files::{collect_unneeded, hold_for_backup, ContentFiles, ContentHash};
use crate::snapshot::manifest::publish_snapshot;
use crate::snapshot::{
    backup_to_file_chunked_verified, backups_dir, list_snapshots, restore_snapshot,
    validate_snapshot,
};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const FIRST: &str = "ark.db.backup-v1-2026-01-01-000000";
const SECOND: &str = "ark.db.backup-v1-2026-01-02-000000";

struct Data {
    db: String,
    conn: Connection,
    files: ContentFiles,
    /// Days of cleanup already run.
    day: u32,
    // Last, so that the connection is closed before the directory goes.
    _dir: crate::test_support::TestTempDir,
}

impl Data {
    fn new() -> Self {
        let dir = crate::test_support::test_temp_dir().unwrap();
        let db = dir.path().join("ark.db").to_str().unwrap().to_owned();
        let conn = crate::open::open_db(&db).unwrap();
        crate::open::init_schema(&conn).unwrap();
        crate::type_registry::upsert_object_type(
            &conn,
            &domain::types::ObjectType {
                id: "picture_note".to_owned(),
                name: "Note".to_owned(),
                schema_json: "{}".to_owned(),
                ui_schema_json: "{}".to_owned(),
                created_at: "2026-01-01T00:00:00.000Z".to_owned(),
                updated_at: "2026-01-01T00:00:00.000Z".to_owned(),
                system_locked: false,
            },
        )
        .unwrap();
        let files = ContentFiles::beside_database(&db).unwrap();
        fs::create_dir_all(backups_dir(&db)).unwrap();
        Self {
            _dir: dir,
            db,
            conn,
            files,
            day: 0,
        }
    }

    fn store(&self, bytes: &[u8]) -> ContentHash {
        let mut pending = self.files.begin().unwrap();
        pending.write(bytes).unwrap();
        pending.commit().unwrap().hash
    }

    fn note(&self, id: &str, pictures: &[&ContentHash]) {
        write_note(&self.conn, id, pictures);
    }

    fn cleanup(&mut self, days: u32) {
        cleanup(&self.conn, &self.files, &mut self.day, days);
    }

    fn backup(&self, id: &str) -> Vec<String> {
        let destination = backups_dir(&self.db).join(id);
        backup_to_file_chunked_verified(&self.db, destination.to_str().unwrap(), 64, Duration::ZERO)
            .unwrap()
    }

    fn restore(&mut self, id: &str) -> Vec<String> {
        restore_snapshot(&mut self.conn, &self.db, id)
            .unwrap()
            .missing_files
    }

    fn pooled(&self, hash: &ContentHash) -> PathBuf {
        ContentFiles::at(backups_dir(&self.db).join("files"))
            .unwrap()
            .path(hash)
    }

    fn read(&self, hash: &ContentHash) -> Option<Vec<u8>> {
        fs::read(self.files.path(hash)).ok()
    }
}

fn write_note(conn: &Connection, id: &str, pictures: &[&ContentHash]) {
    let sources: Vec<String> = pictures
        .iter()
        .map(|hash| format!("mundus://image/{hash}"))
        .collect();
    let object = MundusCoreObject {
        id: id.to_owned(),
        type_id: "picture_note".to_owned(),
        type_version: "0.0.0-legacy".to_owned(),
        title: id.to_owned(),
        content_json: serde_json::json!({ "pictures": sources }),
        props_json: serde_json::json!({}),
        created_at: "2026-01-01T00:00:00.000Z".to_owned(),
        updated_at: "2026-01-01T00:00:00.000Z".to_owned(),
        deleted_at: None,
    };
    crate::objects::upsert_object_compat(conn, &object).unwrap();
}

/// One cleanup pass a day.
fn cleanup(conn: &Connection, files: &ContentFiles, day: &mut u32, days: u32) {
    let start = SystemTime::now();
    for _ in 0..days {
        *day += 1;
        collect_unneeded(conn, files, start + DAY * *day, &mut |_| {}).unwrap();
    }
}

#[test]
fn a_restored_backup_brings_back_a_picture_the_cleanup_removed() {
    let mut data = Data::new();
    let picture = data.store(b"\x89PNG picture bytes\x00\xff");
    data.note("note", &[&picture]);
    assert!(data.backup(FIRST).is_empty());

    crate::objects::delete_object(&data.conn, "note").unwrap();
    data.cleanup(32);
    assert_eq!(data.read(&picture), None);

    assert!(data.restore(FIRST).is_empty());
    assert_eq!(
        data.read(&picture).unwrap(),
        b"\x89PNG picture bytes\x00\xff"
    );
}

#[test]
fn a_cleanup_during_a_backup_cannot_take_a_picture_from_it() {
    let data = Data::new();
    let picture = data.store(b"picture");
    data.note("note", &[&picture]);

    let destination = backups_dir(&data.db).join(FIRST);
    let mut day = 0;
    let missing = publish_snapshot(
        &data.db,
        destination.to_str().unwrap(),
        64,
        Duration::ZERO,
        &mut || {
            crate::objects::delete_object(&data.conn, "note").unwrap();
            cleanup(&data.conn, &data.files, &mut day, 32);
        },
    )
    .unwrap();

    assert!(missing.is_empty());
    assert_eq!(fs::read(data.pooled(&picture)).unwrap(), b"picture");
}

#[test]
fn pruning_waits_for_a_running_backup() {
    let data = Data::new();
    let dir = backups_dir(&data.db);
    let destination = dir.join(FIRST);
    let mut pruning = None;
    publish_snapshot(
        &data.db,
        destination.to_str().unwrap(),
        64,
        Duration::ZERO,
        &mut || {
            let dir = dir.clone();
            let thread = std::thread::spawn(move || prune_backup_files(&dir));
            std::thread::sleep(Duration::from_millis(200));
            assert!(!thread.is_finished());
            pruning = Some(thread);
        },
    )
    .unwrap();

    assert_eq!(pruning.unwrap().join().unwrap(), Ok(0));
}

#[test]
fn a_restore_and_pruning_do_not_overlap() {
    let mut data = Data::new();
    data.backup(FIRST);
    let held = hold_for_backup();
    let thread = std::thread::spawn(move || data.restore(FIRST));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!thread.is_finished());
    drop(held);
    thread.join().unwrap();
}

#[test]
fn a_backup_of_a_database_that_cannot_say_what_it_needs_keeps_every_file() {
    let data = Data::new();
    let picture = data.store(b"picture");
    data.conn.execute_batch("DROP TABLE object_links").unwrap();

    data.backup(FIRST);

    assert_eq!(fs::read(data.pooled(&picture)).unwrap(), b"picture");
}

#[test]
fn a_restore_that_cannot_return_the_files_leaves_the_database_alone() {
    let mut data = Data::new();
    let picture = data.store(b"picture");
    data.note("note", &[&picture]);
    data.backup(FIRST);
    crate::objects::delete_object(&data.conn, "note").unwrap();
    // A plain file where the directory of the content files belongs.
    let root = data.files.path(&picture);
    let root = root.parent().unwrap().parent().unwrap();
    fs::remove_dir_all(root).unwrap();
    fs::write(root, b"").unwrap();

    assert!(restore_snapshot(&mut data.conn, &data.db, FIRST).is_err());
    assert!(crate::objects::list_objects(&data.conn).unwrap().is_empty());
}

#[test]
fn backups_share_one_copy_and_pruning_keeps_what_a_remaining_one_needs() {
    let data = Data::new();
    let shared = data.store(b"shared");
    let early = data.store(b"early");
    data.note("kept", &[&shared]);
    data.note("removed", &[&early]);
    data.backup(FIRST);
    // A second copy would carry the live file's time.
    let written = SystemTime::UNIX_EPOCH + DAY;
    fs::File::options()
        .write(true)
        .open(data.pooled(&shared))
        .unwrap()
        .set_modified(written)
        .unwrap();

    crate::objects::delete_object(&data.conn, "removed").unwrap();
    data.backup(SECOND);
    assert_eq!(
        fs::metadata(data.pooled(&shared))
            .unwrap()
            .modified()
            .unwrap(),
        written
    );
    let ids: Vec<String> = list_snapshots(&data.db)
        .unwrap()
        .into_iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(ids, [FIRST, SECOND]);

    let dir = backups_dir(&data.db);
    assert_eq!(prune_backup_files(&dir).unwrap(), 0);
    fs::remove_file(dir.join(FIRST)).unwrap();
    assert_eq!(prune_backup_files(&dir).unwrap(), 1);
    assert!(!data.pooled(&early).exists());
    assert!(data.pooled(&shared).exists());
    assert_eq!(prune_backup_files(&dir).unwrap(), 0);
}

#[test]
fn pruning_removes_nothing_when_a_list_cannot_be_read() {
    let data = Data::new();
    let early = data.store(b"early");
    data.note("note", &[&early]);
    data.backup(FIRST);
    data.backup(SECOND);
    let dir = backups_dir(&data.db);
    fs::remove_file(dir.join(FIRST)).unwrap();
    fs::write(dir.join(format!("{SECOND}.files.json")), b"{").unwrap();

    assert!(prune_backup_files(&dir).is_err());
    assert!(data.pooled(&early).exists());
    assert!(dir.join(format!("{FIRST}.files.json")).exists());
}

#[test]
fn what_an_interrupted_backup_left_in_the_pool_is_pruned() {
    let data = Data::new();
    let picture = data.store(b"picture");
    data.note("note", &[&picture]);
    data.backup(FIRST);
    let dir = backups_dir(&data.db);
    // The list and the files are in place, the database was never published.
    fs::remove_file(dir.join(FIRST)).unwrap();
    let half_copied = dir.join("files").join(".tmp-1-1");
    fs::write(&half_copied, b"pic").unwrap();

    assert_eq!(prune_backup_files(&dir).unwrap(), 1);
    assert!(!data.pooled(&picture).exists());
    assert!(!half_copied.exists());
    assert!(!dir.join(format!("{FIRST}.files.json")).exists());
}

#[test]
fn a_picture_not_here_yet_is_reported_and_does_not_stop_the_backup() {
    let mut data = Data::new();
    let absent = ContentHash::parse(&"c".repeat(64)).unwrap();
    data.note("note", &[&absent]);

    assert_eq!(data.backup(FIRST), [absent.to_string()]);
    assert_eq!(data.restore(FIRST), [absent.to_string()]);
}

#[test]
fn a_damaged_pooled_file_is_not_returned_and_the_next_backup_repairs_it() {
    let mut data = Data::new();
    let picture = data.store(b"picture");
    data.note("note", &[&picture]);
    data.backup(FIRST);
    fs::write(data.pooled(&picture), b"pictur?").unwrap();
    fs::remove_file(data.files.path(&picture)).unwrap();

    assert_eq!(data.restore(FIRST), [picture.to_string()]);
    assert_eq!(data.read(&picture), None);

    data.store(b"picture");
    data.backup(SECOND);
    assert_eq!(fs::read(data.pooled(&picture)).unwrap(), b"picture");
}

#[test]
fn a_backup_made_without_files_restores_as_before() {
    let mut data = Data::new();
    let picture = data.store(b"picture");
    data.note("note", &[&picture]);
    let destination = backups_dir(&data.db).join("ark.db.backup-old");
    crate::snapshot::backup_connection_to_file(&data.conn, destination.to_str().unwrap()).unwrap();
    crate::objects::delete_object(&data.conn, "note").unwrap();

    assert!(data.restore("ark.db.backup-old").is_empty());
    assert_eq!(crate::objects::list_objects(&data.conn).unwrap().len(), 1);
}

#[test]
fn a_backup_from_before_a_table_that_starts_empty_restores() {
    let mut data = Data::new();
    data.note("note", &[]);
    // The schema an Engine had before it counted unneeded files.
    data.conn
        .execute_batch("DROP TABLE content_file_unneeded")
        .unwrap();
    data.backup(FIRST);
    crate::open::init_schema(&data.conn).unwrap();
    crate::objects::delete_object(&data.conn, "note").unwrap();

    assert!(
        validate_snapshot(&data.conn, &data.db, FIRST)
            .unwrap()
            .valid
    );
    data.restore(FIRST);
    assert_eq!(crate::objects::list_objects(&data.conn).unwrap().len(), 1);
}

#[test]
fn a_backup_missing_any_other_table_is_still_refused() {
    let mut data = Data::new();
    data.conn
        .execute_batch("DROP TABLE content_file_unneeded; DROP TABLE sync_tombstones")
        .unwrap();
    data.backup(FIRST);
    crate::open::init_schema(&data.conn).unwrap();

    let error = restore_snapshot(&mut data.conn, &data.db, FIRST).unwrap_err();
    assert!(error.contains("schema mismatch"), "{error}");
}

#[test]
fn a_restore_starts_the_cleanup_wait_again() {
    let mut data = Data::new();
    let picture = data.store(b"picture");
    data.note("note", &[]);
    // Almost due, then used again just before the backup.
    data.cleanup(29);
    data.note("note", &[&picture]);
    data.backup(FIRST);
    data.restore(FIRST);

    data.note("note", &[]);
    data.cleanup(3);
    assert!(data.read(&picture).is_some());
}
