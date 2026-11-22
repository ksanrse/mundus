use std::io::Write;
use std::sync::LazyLock;

use httpmock::prelude::*;
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::Mutex;
use zip::write::FileOptions;

use super::*;
use crate::config::{DictationConfig, InjectMode, TriggerMode};
use crate::host::{handle_dictation_op, DictationHost};

static ENV_MUTEX: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn test_cfg() -> DictationConfig {
    DictationConfig {
        hotkey: "Ctrl+Shift+;".into(),
        trigger_mode: TriggerMode::Toggle,
        inject_mode: InjectMode::ClipboardOnly,
        microphone_device_id: None,
        duck_audio_during_recording: false,
        launch_on_login: true,
        show_dock_icon: false,
        show_menu_bar_icon: false,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("blob");
    std::fs::write(&p, bytes).unwrap();
    engine_base::file_hash::file_sha256(&p).unwrap()
}

fn build_hex_zip_bytes(exe_rel: &str, payload: &[u8]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = FileOptions::default().unix_permissions(0o755);
        zip.start_file(exe_rel, opts).unwrap();
        zip.write_all(payload).unwrap();
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

#[tokio::test]
async fn download_and_stage_hex_verifies_sha256_and_stages_target() {
    let _guard = ENV_MUTEX.lock().await;
    let server = MockServer::start_async().await;
    let target = hex_release_target();
    let exe_rel = hex_executable_rel(target);
    let (artifact_path, artifact_bytes) = if cfg!(target_os = "macos") {
        (
            "/release/hex/desktop/v0.9.5/Hex.zip",
            build_hex_zip_bytes(exe_rel, b"hex-bin"),
        )
    } else {
        ("/release/hex/desktop/v0.9.5/hex-bin", b"MZhex-bin".to_vec())
    };
    let digest = sha256_hex(&artifact_bytes);
    let size = artifact_bytes.len() as u64;

    let _manifest = server
        .mock_async(|when, then| {
            when.method(GET).path("/release/hex/desktop/stable.json");
            then.status(200).json_body(json!({
                "release": {
                    "version": "0.9.5",
                    "targets": {
                        target: {
                            "url": artifact_path,
                            "size": size,
                            "sha256": digest,
                        }
                    }
                }
            }));
        })
        .await;
    let _blob = server
        .mock_async(|when, then| {
            when.method(GET).path(artifact_path);
            then.status(200).body(artifact_bytes.clone());
        })
        .await;

    let prev = std::env::var("HEX_RELEASE_BASE_URL").ok();
    std::env::set_var("HEX_RELEASE_BASE_URL", server.base_url());
    let tmp = TempDir::new().unwrap();
    let app_dir = tmp.path().join("computer.mundus.dictation");
    let res = download_and_stage_hex(&app_dir).await;
    match prev {
        Some(v) => std::env::set_var("HEX_RELEASE_BASE_URL", v),
        None => std::env::remove_var("HEX_RELEASE_BASE_URL"),
    }

    let installed = res.expect("staged hex");
    assert_eq!(installed.version, "0.9.5");
    assert_eq!(installed.executable, exe_rel);
    assert!(app_dir.join("0.9.5").join(exe_rel).is_file());
}

#[tokio::test]
async fn download_and_stage_hex_rejects_bad_checksum() {
    let _guard = ENV_MUTEX.lock().await;
    let server = MockServer::start_async().await;
    let target = hex_release_target();
    let payload = b"corrupted".to_vec();

    let _manifest = server
        .mock_async(|when, then| {
            when.method(GET).path("/release/hex/desktop/stable.json");
            then.status(200).json_body(json!({
                "release": {
                    "version": "0.9.5",
                    "targets": {
                        target: {
                            "url": "/release/hex/desktop/bad.bin",
                            "size": payload.len(),
                            "sha256": "0".repeat(64),
                        }
                    }
                }
            }));
        })
        .await;
    let _blob = server
        .mock_async(|when, then| {
            when.method(GET).path("/release/hex/desktop/bad.bin");
            then.status(200).body(payload);
        })
        .await;

    let prev = std::env::var("HEX_RELEASE_BASE_URL").ok();
    std::env::set_var("HEX_RELEASE_BASE_URL", server.base_url());
    let tmp = TempDir::new().unwrap();
    let err = download_and_stage_hex(tmp.path()).await.unwrap_err();
    match prev {
        Some(v) => std::env::set_var("HEX_RELEASE_BASE_URL", v),
        None => std::env::remove_var("HEX_RELEASE_BASE_URL"),
    }
    assert!(err.contains("verification failed"), "{err}");
}

#[test]
fn parakeet_ultra_written_atomically_and_models_synced_bidirectionally() {
    let tmp = TempDir::new().unwrap();
    let support = tmp.path().join("hex");
    let mundus_data = tmp.path().join("mundus");
    std::fs::create_dir_all(&support).unwrap();
    std::fs::write(
        support.join(SETTINGS_FILENAME),
        r#"{"dictation_hotkey":"option"}"#,
    )
    .unwrap();

    assert!(ensure_parakeet_ultra_on_disk(&support).unwrap());
    assert!(!ensure_parakeet_ultra_on_disk(&support).unwrap());
    let settings: Value =
        serde_json::from_str(&std::fs::read_to_string(support.join(SETTINGS_FILENAME)).unwrap())
            .unwrap();
    assert_eq!(settings["labs"]["parakeet_ultra"], json!(true));
    assert_eq!(settings["dictation_hotkey"], json!("option"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(support.join(SETTINGS_FILENAME))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let legacy_models = mundus_data.join("models/dictation");
    let mundus_gguf = resolve_mundus_models_dir(&mundus_data);
    let hex_models = support.join("models");
    std::fs::create_dir_all(&legacy_models).unwrap();
    std::fs::create_dir_all(&hex_models).unwrap();
    std::fs::write(legacy_models.join("parakeet-ultra.gguf"), b"GGUF123").unwrap();
    std::fs::write(hex_models.join("whisper-turbo.gguf"), b"GGUF456").unwrap();
    std::fs::write(
        hex_models.join("whisper-turbo.gguf.verified.json"),
        r#"{"bytes":7,"sha256":"abc","modified_ns":1}"#,
    )
    .unwrap();

    sync_shared_models_in(&mundus_data, &support);

    assert!(hex_models.join("parakeet-ultra.gguf").exists());
    let receipt: Value = serde_json::from_str(
        &std::fs::read_to_string(hex_models.join("parakeet-ultra.gguf.verified.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["bytes"], 7);
    assert!(mundus_gguf.join("parakeet-ultra.gguf").exists());
    assert!(mundus_gguf.join("whisper-turbo.gguf").exists());
    assert!(mundus_gguf
        .join("whisper-turbo.gguf.verified.json")
        .is_file());
    assert!(!legacy_models.exists());
    #[cfg(unix)]
    assert!(hex_models
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
}

#[tokio::test]
async fn hex_select_model_prepares_missing_and_activates_installed() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200)
                .json_body(json!({"apiVersion": "2", "version": "0.9.5"}));
        })
        .await;

    let installed_state = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag_not_inst = installed_state.clone();
    let flag_inst = installed_state.clone();
    let flag_prep = installed_state.clone();

    let _models_before = server
        .mock_async(move |when, then| {
            when.method(GET)
                .path("/models")
                .is_true(move |_| !flag_not_inst.load(std::sync::atomic::Ordering::Acquire));
            then.status(200).json_body(json!({
                "models": [
                    {
                        "id": "whisper-small",
                        "name": "Whisper Small",
                        "installed": true,
                        "verified": true,
                        "downloadBytes": 200
                    },
                    {
                        "id": "parakeet_ultra",
                        "name": "Parakeet Ultra",
                        "installed": false,
                        "verified": false,
                        "downloadBytes": 600
                    }
                ]
            }));
        })
        .await;

    let _models_after = server
        .mock_async(move |when, then| {
            when.method(GET)
                .path("/models")
                .is_true(move |_| flag_inst.load(std::sync::atomic::Ordering::Acquire));
            then.status(200).json_body(json!({
                "models": [
                    {
                        "id": "whisper-small",
                        "name": "Whisper Small",
                        "installed": true,
                        "verified": true,
                        "downloadBytes": 200
                    },
                    {
                        "id": "parakeet_ultra",
                        "name": "Parakeet Ultra",
                        "installed": true,
                        "verified": true,
                        "downloadBytes": 600
                    }
                ]
            }));
        })
        .await;

    let _prepare = server
        .mock_async(move |when, then| {
            when.method(POST)
                .path("/models/parakeet_ultra/prepare")
                .is_true(move |_| {
                    flag_prep.store(true, std::sync::atomic::Ordering::Release);
                    true
                });
            then.status(200).json_body(json!({"ok": true}));
        })
        .await;

    let model_use = server
        .mock_async(|when, then| {
            when.method(POST).path("/control").json_body(
                json!({"version": 4, "command": "model-use", "model": "parakeet_ultra"}),
            );
            then.status(200).json_body(json!({"ok": true}));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());
    let resp = handle_dictation_op(
        "hex_select_model",
        json!({"model": "parakeet_ultra"}),
        &host,
    )
    .await;
    assert!(resp.ok, "select model failed: {:?}", resp.error);
    assert_eq!(resp.data["model"], "parakeet_ultra");
    assert_eq!(resp.data["models"][0]["id"], "parakeet_ultra");
    assert_eq!(resp.data["models"][0]["selected"], true);
    model_use.assert_calls_async(1).await;

    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(host.hex_support_dir().join(SETTINGS_FILENAME)).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["labs"]["parakeet_ultra"], json!(true));
    assert_eq!(settings["transcription"]["model"], json!("parakeet_ultra"));
}

#[tokio::test]
async fn hex_open_settings_sends_window_show_when_running() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200).json_body(json!({"apiVersion": "2"}));
        })
        .await;
    let show = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/control")
                .json_body(json!({"version": 4, "command": "window-show", "pane": "settings"}));
            then.status(200).json_body(json!({"ok": true}));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());
    let resp = handle_dictation_op("hex_open_settings", json!({"pane": "settings"}), &host).await;
    assert!(resp.ok, "open settings failed: {:?}", resp.error);
    assert_eq!(resp.data["opened"], true);
    show.assert_calls_async(1).await;
}
