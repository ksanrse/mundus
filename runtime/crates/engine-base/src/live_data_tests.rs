//! Lock discovery and the singleton refuse a fenced folder. A temp folder
//! stands in for the live one.

#![allow(clippy::unwrap_used)]

use crate::lock_file::{self, LockFileError};
use crate::singleton::{SingletonError, SingletonGuard};

#[test]
fn a_fenced_lock_file_is_neither_read_written_nor_held() {
    let temp = tempfile::tempdir().unwrap();
    let lock = temp.path().join("engine.lock.json");
    std::fs::write(&lock, "{}").unwrap();
    let _live = data_guard::also_refuse(temp.path());
    assert!(matches!(
        lock_file::read_engine(&lock),
        Err(LockFileError::LiveData(_))
    ));
    assert!(matches!(
        lock_file::write_owner_only_json(&lock, &"replaced"),
        Err(LockFileError::LiveData(_))
    ));
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), "{}");
    let singleton = temp.path().join("mundus-singleton.lock.db");
    assert!(matches!(
        SingletonGuard::acquire(&singleton),
        Err(SingletonError::LiveData(_))
    ));
    assert!(!singleton.exists());
}

#[test]
fn an_unofficial_reader_rejects_a_lock_that_does_not_say_unofficial() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("engine.lock.json");
    let mut lock = serde_json::json!({
        "format_version": 1,
        "api_version": { "major": 1, "minor": 0, "patch": 0 },
        "pid": 1,
        "http_port": 1,
        "ws_port": 2,
        "auth_token": "t",
        "started_at": "",
        "correlation_id": "",
    });
    for official in [serde_json::Value::Null, true.into()] {
        lock["official_build"] = official;
        std::fs::write(&path, lock.to_string()).unwrap();
        assert!(matches!(
            lock_file::read_engine(&path),
            Err(LockFileError::ForeignLock(_) | LockFileError::LiveData(_))
        ));
    }
}

#[test]
fn a_folder_with_an_official_lock_gets_no_singleton() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("engine.lock.json"),
        r#"{"official_build":true}"#,
    )
    .unwrap();
    let singleton = temp.path().join("mundus-singleton.lock.db");
    assert!(matches!(
        SingletonGuard::acquire(&singleton),
        Err(SingletonError::LiveData(_))
    ));
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 1);
}
