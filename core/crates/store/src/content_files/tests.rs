// Test assertions: a failed setup step should fail the test.
#![allow(clippy::unwrap_used)]

use super::*;

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn store() -> (tempfile::TempDir, ContentFiles) {
    let dir = tempfile::tempdir().unwrap();
    let files = ContentFiles::beside_database(dir.path().join("ark.db")).unwrap();
    (dir, files)
}

fn put(files: &ContentFiles, bytes: &[u8]) -> Result<StoredFile, ContentFileError> {
    let mut pending = files.begin()?;
    pending.write(bytes)?;
    pending.commit()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_file_lands_under_the_sha256_of_its_bytes() {
    let (dir, files) = store();
    let stored = put(&files, b"abc").unwrap();
    assert_eq!(stored.hash.as_str(), ABC);
    assert_eq!(stored.size_bytes, 3);
    let path = dir.path().join("files/ba").join(ABC);
    assert_eq!(fs::read(path).unwrap(), b"abc");
    assert_eq!(names(&dir.path().join("files")), ["ba"]);
}

#[test]
fn the_same_bytes_again_keep_the_file_and_mark_it_written_now() {
    let (dir, files) = store();
    let first = put(&files, b"abc").unwrap();
    let path = files.path(&first.hash);
    let written = fs::metadata(&path).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(put(&files, b"abc").unwrap(), first);
    assert!(fs::metadata(&path).unwrap().modified().unwrap() > written);
    assert_eq!(names(&dir.path().join("files")), ["ba"]);
}

#[test]
fn a_truncated_file_under_the_final_name_is_replaced() {
    let (_dir, files) = store();
    let stored = put(&files, b"abc").unwrap();
    fs::write(files.path(&stored.hash), b"a").unwrap();
    put(&files, b"abc").unwrap();
    assert_eq!(fs::read(files.path(&stored.hash)).unwrap(), b"abc");
}

#[test]
fn an_abandoned_or_refused_write_leaves_nothing() {
    let (dir, files) = store();
    let mut pending = files.begin().unwrap();
    pending.write(b"half").unwrap();
    drop(pending);
    assert!(matches!(put(&files, b""), Err(ContentFileError::Empty)));
    let mut pending = files.begin().unwrap();
    let chunk = vec![0_u8; 1024 * 1024];
    for _ in 0..64 {
        pending.write(&chunk).unwrap();
    }
    assert!(matches!(
        pending.write(&[0]),
        Err(ContentFileError::TooLarge)
    ));
    drop(pending);
    assert!(names(&dir.path().join("files")).is_empty());
}

#[test]
fn leftovers_of_a_killed_host_are_removed_and_files_stay() {
    let (dir, files) = store();
    files.remove_leftovers().unwrap();
    put(&files, b"abc").unwrap();
    fs::write(dir.path().join("files/.tmp-1-1"), b"half").unwrap();
    files.remove_leftovers().unwrap();
    assert_eq!(names(&dir.path().join("files")), ["ba"]);
}

#[test]
fn only_64_lowercase_hex_characters_name_a_file() {
    assert!(ContentHash::parse(ABC).is_some());
    for bad in [
        String::new(),
        ABC[1..].to_owned(),
        format!("{ABC}0"),
        ABC.to_uppercase(),
        format!("../{}", &ABC[3..]),
        format!("g{}", &ABC[1..]),
        format!("é{}", &ABC[2..]),
    ] {
        assert!(ContentHash::parse(&bad).is_none(), "{bad}");
    }
}

// The gap between the last check and the removal is too narrow to hit, so this
// holds the lock a removal holds and watches both sides wait for it.
#[test]
fn a_repeated_write_and_a_removal_of_one_file_take_turns() {
    let (_dir, files) = store();
    let hash = put(&files, b"abc").unwrap().hash;
    let mark = mark_of(&files.path(&hash)).unwrap();
    std::thread::scope(|scope| {
        let held = reuse_or_remove();
        let write = scope.spawn(|| put(&files, b"abc").unwrap());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!write.is_finished(), "the write did not wait");
        drop(held);
        write.join().unwrap();

        let held = reuse_or_remove();
        let removal = scope.spawn(|| files.remove_unwritten(&hash, mark).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!removal.is_finished(), "the removal did not wait");
        drop(held);
        assert!(!removal.join().unwrap(), "it was written again");
    });
}

#[test]
fn a_refused_data_dir_gives_no_file_store() {
    let dir = tempfile::tempdir().unwrap();
    let _live = data_guard::also_refuse(dir.path());
    assert!(ContentFiles::beside_database(dir.path().join("ark.db")).is_err());
    let backups = dir.path().join("backups");
    assert!(crate::snapshot::prune_backup_files(&backups).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
