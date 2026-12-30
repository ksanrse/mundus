// Test assertions: a failed setup step should fail the test.
#![allow(clippy::unwrap_used)]

use rusqlite::Connection;

use super::*;
use crate::writer::SqliteWriter;

struct Fixture {
    files: ContentFiles,
    writer: SqliteWriter,
    objects: Connection,
    start: SystemTime,
    // Last, so that the databases are closed before the directory goes.
    dir: crate::test_support::TestTempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = crate::test_support::test_temp_dir().unwrap();
        let db = dir.path().join("ark.db");
        let writer = SqliteWriter::open(db.to_str().unwrap()).unwrap();
        let objects = Connection::open(&db).unwrap();
        crate::open::init_schema(&objects).unwrap();
        for type_id in ["core.note", "core.image", "core.game"] {
            objects
                .execute(
                    "INSERT OR IGNORE INTO object_types (id, name, schema_json, ui_schema_json, \
                     created_at, updated_at) VALUES (?1, ?1, '{}', '{}', '', '')",
                    [type_id],
                )
                .unwrap();
        }
        Self {
            files: ContentFiles::beside_database(&db).unwrap(),
            dir,
            writer,
            objects,
            start: SystemTime::now(),
        }
    }

    fn put(&self, bytes: &[u8]) -> ContentHash {
        let mut pending = self.files.begin().unwrap();
        pending.write(bytes).unwrap();
        pending.commit().unwrap().hash
    }

    fn object(&self, id: &str, type_id: &str, content: &str, props: &str) {
        self.objects
            .execute(
                "INSERT INTO objects (id, type_id, title, content_json, props_json, created_at, \
                 updated_at) VALUES (?1, ?2, '', ?3, ?4, '', '')",
                [id, type_id, content, props],
            )
            .unwrap();
    }

    fn note(&self, id: &str, hash: &ContentHash) {
        self.object(id, "core.note", &format!("\"mundus://image/{hash}\""), "{}");
    }

    fn pass(&mut self, day: i64) -> Result<CleanupReport, String> {
        self.pass_with(day, &mut |_| {})
    }

    fn pass_with(
        &mut self,
        day: i64,
        before_remove: &mut dyn FnMut(&ContentHash),
    ) -> Result<CleanupReport, String> {
        let offset = Duration::from_secs(day.unsigned_abs() * 24 * 60 * 60);
        let now = if day < 0 {
            self.start - offset
        } else {
            self.start + offset
        };
        self.writer
            .collect_content_files(&self.files, now, before_remove)
            .map_err(|error| format!("{error:?}"))
    }

    fn daily(&mut self, days: std::ops::Range<i64>) {
        for day in days {
            assert_eq!(self.pass(day).unwrap().removed, 0, "day {day}");
        }
    }

    fn has(&self, hash: &ContentHash) -> bool {
        self.files.path(hash).exists()
    }
}

#[test]
fn a_file_nothing_refers_to_is_removed_after_30_days_also_across_restarts() {
    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    let description = format!("image:{hash}");
    at.object(
        &description,
        "core.image",
        "null",
        &format!(r#"{{"extensions":{{"sha256":"{hash}"}}}}"#),
    );
    at.daily(0..15);
    let db = at.dir.path().join("ark.db");
    at.writer = SqliteWriter::open(db.to_str().unwrap()).unwrap();
    at.daily(15..30);
    assert_eq!(at.pass(30).unwrap().removed, 1);
    assert!(!at.has(&hash));
}

#[test]
fn a_clock_that_jumps_forwards_or_back_removes_nothing() {
    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    at.pass(0).unwrap();
    for day in [400, 900] {
        assert_eq!(at.pass(day).unwrap().removed, 0);
    }
    for day in 1..=40 {
        assert_eq!(at.pass(-day).unwrap().removed, 0);
    }
    assert!(at.has(&hash));
}

#[test]
fn a_reference_starts_the_30_days_over() {
    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    at.daily(0..30);
    at.note("n", &hash);
    at.daily(30..32);
    at.objects.execute("DELETE FROM objects", []).unwrap();
    at.daily(32..62);
    assert_eq!(at.pass(62).unwrap().removed, 1);
}

#[test]
fn writing_the_same_file_again_starts_the_30_days_over() {
    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    at.daily(0..30);
    std::thread::sleep(Duration::from_millis(20));
    at.put(b"abc");
    at.daily(30..60);
    assert_eq!(at.pass(60).unwrap().removed, 1);
    assert!(!at.has(&hash));
}

#[test]
fn a_trashed_note_a_link_and_a_cover_keep_their_files() {
    let mut at = Fixture::new();
    let trashed = at.put(b"trashed");
    let linked = at.put(b"linked");
    let cover = at.put(b"cover");
    at.note("n", &trashed);
    at.objects
        .execute("UPDATE objects SET deleted_at = 'yesterday'", [])
        .unwrap();
    let description = format!("image:{linked}");
    at.object(&description, "core.image", "null", "{}");
    at.object("game", "core.game", "null", "{}");
    at.objects
        .execute(
            "INSERT INTO object_links VALUES ('l', 'game', ?1, 'cover', '')",
            [&description],
        )
        .unwrap();
    at.object(
        "other",
        "core.game",
        "null",
        &format!(r#"{{"cover":"image:{cover}"}}"#),
    );
    at.daily(0..40);
    assert!(at.has(&trashed) && at.has(&linked) && at.has(&cover));
}

#[test]
fn a_task_value_that_can_still_be_chosen_keeps_its_file() {
    let mut at = Fixture::new();
    let replaced = at.put(b"replaced");
    let ours = at.put(b"ours");
    let theirs = at.put(b"theirs");
    at.object("t", "core.note", "null", "{}");
    for (id, parents, hash) in [
        ("first", "[]", &replaced),
        ("ours", r#"["first"]"#, &ours),
        ("theirs", r#"["first"]"#, &theirs),
    ] {
        let operation = format!(r#"{{"parents":{parents},"value":"mundus://image/{hash}"}}"#);
        at.objects
            .execute(
                "INSERT INTO task_merge_operations VALUES (?1, 't', 'content', ?2, '')",
                [id, operation.as_str()],
            )
            .unwrap();
    }
    at.daily(0..30);
    assert_eq!(at.pass(30).unwrap().removed, 1);
    assert!(at.has(&ours) && at.has(&theirs) && !at.has(&replaced));
}

#[test]
fn no_object_can_start_referring_between_the_check_and_the_removal() {
    let mut at = Fixture::new();
    at.put(b"abc");
    at.daily(0..30);
    let other = Connection::open(at.dir.path().join("ark.db")).unwrap();
    other.busy_timeout(Duration::ZERO).unwrap();
    let mut written = None;
    at.pass_with(30, &mut |hash| {
        written = Some(other.execute(
            "INSERT INTO objects (id, type_id, title, content_json, created_at, updated_at) \
             VALUES ('n', 'core.note', '', ?1, '', '')",
            [format!("\"mundus://image/{hash}\"")],
        ));
    })
    .unwrap();
    let refused = written.unwrap().unwrap_err().to_string();
    assert!(refused.contains("locked"), "{refused}");
}

#[test]
fn a_file_uploaded_again_while_it_is_being_removed_stays() {
    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    at.daily(0..30);
    let files = at.files.clone();
    std::thread::sleep(Duration::from_millis(20));
    let report = at
        .pass_with(30, &mut |_| {
            let mut pending = files.begin().unwrap();
            pending.write(b"abc").unwrap();
            pending.commit().unwrap();
        })
        .unwrap();
    assert_eq!(report.removed, 0);
    assert!(at.has(&hash));
}

#[test]
fn a_database_read_error_removes_nothing() {
    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    at.daily(0..30);
    at.object("n", "core.note", "null", "{}");
    at.objects
        .execute(
            "UPDATE objects SET content_json = CAST('mundus://image/' AS BLOB)",
            [],
        )
        .unwrap();
    at.pass(30).unwrap_err();
    at.objects
        .execute("UPDATE objects SET content_json = 'null'", [])
        .unwrap();
    at.objects
        .execute(
            "INSERT INTO crdt_docs (family, entity_type, entity_id, actor_hex, doc_bytes, \
             heads_json, type_version, schema_hash) \
             VALUES ('object', 'core.note', 'n', '', x'00', '[]', '', '')",
            [],
        )
        .unwrap();
    at.pass(30).unwrap_err();
    assert!(at.has(&hash));
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_removed_now_is_removed_by_a_later_pass() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let mut at = Fixture::new();
    let hash = at.put(b"abc");
    at.daily(0..30);
    let shard = at.files.path(&hash).parent().unwrap().to_path_buf();
    fs::set_permissions(&shard, fs::Permissions::from_mode(0o500)).unwrap();
    let refused = at.pass(30);
    fs::set_permissions(&shard, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(refused.unwrap().removed, 0);
    assert_eq!(at.pass(31).unwrap().removed, 1);
}
