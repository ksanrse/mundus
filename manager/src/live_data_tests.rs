//! The Manager's Engine and node clients do not read a lock file in a fenced
//! folder. A temp folder stands in for the live one.

use crate::engine::Engine;
use crate::node::NodeClient;

#[test]
fn neither_client_reads_a_fenced_lock_file() {
    let temp = tempfile::tempdir().unwrap();
    let _live = data_guard::also_refuse(temp.path());
    let directory = Some(temp.path().to_path_buf());
    for error in [
        Engine::new(directory.clone()).lock().map(drop).unwrap_err(),
        NodeClient::new(directory).lock().map(drop).unwrap_err(),
    ] {
        assert!(error.contains("Неофициальная сборка"), "{error}");
    }
}

#[test]
fn neither_client_talks_to_a_lock_that_does_not_say_unofficial() {
    let temp = tempfile::tempdir().unwrap();
    let directory = Some(temp.path().to_path_buf());
    let mut lock = serde_json::json!({
        "format_version": 1,
        "api_version": { "major": 1, "minor": 0, "patch": 0 },
        "http_port": 1,
        "auth_token": "0123456789abcdef".repeat(4),
        "device_id": "device",
    });
    let read = |lock: &serde_json::Value| {
        for name in ["engine.lock.json", "mundus-server.lock.json"] {
            std::fs::write(temp.path().join(name), lock.to_string()).unwrap();
        }
        [
            Engine::new(directory.clone()).lock().map(drop),
            NodeClient::new(directory.clone()).lock().map(drop),
        ]
    };
    for field in [None, Some(true)] {
        if let Some(value) = field {
            lock["official_build"] = value.into();
        }
        for result in read(&lock) {
            assert!(result.unwrap_err().contains("official_build"));
        }
    }
    lock["official_build"] = false.into();
    assert!(read(&lock).iter().all(Result::is_ok));
}
