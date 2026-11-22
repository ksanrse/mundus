use std::fs;

use httpmock::prelude::*;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::*;
use crate::config::{self, DictationConfig, InjectMode, TriggerMode};
use crate::host::{handle_dictation_op, DictationHost};

fn test_cfg() -> DictationConfig {
    DictationConfig {
        hotkey: "Ctrl+Shift+;".into(),
        trigger_mode: TriggerMode::Toggle,
        inject_mode: InjectMode::ClipboardOnly,
        microphone_device_id: None,
        duck_audio_during_recording: false,
        launch_on_login: true,
    }
}

#[test]
fn migrates_legacy_dictation_folder_and_skips_symlink_while_downloading() {
    let tmp = TempDir::new().unwrap();
    let mundus_data = tmp.path().join("mundus");
    let support = tmp.path().join("hex");
    let legacy = mundus_data.join("models/dictation");
    let onnx_sub = legacy.join("parakeet-onnx");
    fs::create_dir_all(&onnx_sub).unwrap();
    fs::create_dir_all(support.join("models")).unwrap();
    fs::write(legacy.join("old-model.gguf"), b"12345").unwrap();
    fs::write(onnx_sub.join("model.onnx"), b"onnx-bytes").unwrap();
    fs::write(support.join("models/active.gguf.part"), b"partial").unwrap();

    sync_shared_models_in(&mundus_data, &support);

    let gguf_dir = resolve_mundus_format_dir(&mundus_data, "gguf");
    let onnx_dir = resolve_mundus_format_dir(&mundus_data, "onnx");
    assert!(gguf_dir.join("old-model.gguf").is_file());
    assert!(gguf_dir.join("old-model.gguf.verified.json").is_file());
    assert!(onnx_dir.join("parakeet-onnx/model.onnx").is_file());
    assert!(!legacy.exists());
    // Active download prevents replacing hex/models with a symlink.
    assert!(!support
        .join("models")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());

    // Once active .part finishes, a persistent 0-byte .download.lock must not block symlinking.
    fs::remove_file(support.join("models/active.gguf.part")).unwrap();
    fs::write(support.join("models/.download.lock"), b"").unwrap();
    sync_shared_models_in(&mundus_data, &support);
    #[cfg(unix)]
    assert!(support
        .join("models")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn list_and_delete_local_models_handles_formats_system_active_and_traversal() {
    let tmp = TempDir::new().unwrap();
    let mundus_data = tmp.path().join("mundus");
    let support = tmp.path().join("hex");
    let gguf = resolve_mundus_format_dir(&mundus_data, "gguf");
    let coreml = resolve_mundus_format_dir(&mundus_data, "coreml");
    let mlx = resolve_mundus_format_dir(&mundus_data, "mlx");
    let onnx = resolve_mundus_format_dir(&mundus_data, "onnx");
    fs::create_dir_all(&gguf).unwrap();
    fs::create_dir_all(coreml.join("encoder.mlmodelc")).unwrap();
    fs::create_dir_all(&mlx).unwrap();
    fs::create_dir_all(&onnx).unwrap();
    fs::create_dir_all(&support).unwrap();

    fs::write(
        support.join(SETTINGS_FILENAME),
        r#"{"transcription":{"model":"parakeet_ultra"}}"#,
    )
    .unwrap();
    fs::write(gguf.join("parakeet-ultra-Q8_0.gguf"), vec![1u8; 400]).unwrap();
    fs::write(
        gguf.join("parakeet-ultra-Q8_0.gguf.verified.json"),
        r#"{"bytes":400,"sha256":"a","modified_ns":1}"#,
    )
    .unwrap();
    fs::write(gguf.join("silero-vad-v6.2-F32.gguf"), vec![2u8; 50]).unwrap();
    fs::write(coreml.join("encoder.mlmodelc/weights.bin"), vec![3u8; 120]).unwrap();
    fs::write(mlx.join("whisper-mlx.safetensors"), vec![4u8; 200]).unwrap();
    fs::write(onnx.join("nemotron.onnx"), vec![5u8; 80]).unwrap();

    let inv = list_local_models(&mundus_data, &support);
    assert_eq!(inv.formats, vec!["gguf", "coreml", "mlx", "onnx"]);
    assert_eq!(inv.models.len(), 5);
    assert_eq!(inv.total_bytes, 850);

    let first = &inv.models[0];
    assert_eq!(first.id, "gguf/parakeet-ultra-Q8_0.gguf");
    assert_eq!(first.name, "Parakeet Ultra");
    assert!(first.active);
    assert!(!first.system);
    assert!(first.deletable);

    let vad = inv.models.last().unwrap();
    assert_eq!(vad.id, "gguf/silero-vad-v6.2-F32.gguf");
    assert!(vad.system);
    assert!(!vad.deletable);

    let err_vad =
        delete_local_model(&mundus_data, &support, "gguf/silero-vad-v6.2-F32.gguf").unwrap_err();
    assert!(err_vad.contains("VAD"), "{err_vad}");

    for bad_id in [
        "../secrets",
        "gguf/../x",
        "gguf/.hidden",
        "gguf",
        "gguf/a/b",
    ] {
        assert!(
            delete_local_model(&mundus_data, &support, bad_id).is_err(),
            "{bad_id} must be rejected"
        );
    }

    let after = delete_local_model(&mundus_data, &support, "gguf/parakeet-ultra-Q8_0.gguf")
        .expect("delete model");
    assert!(!gguf.join("parakeet-ultra-Q8_0.gguf").exists());
    assert!(!gguf.join("parakeet-ultra-Q8_0.gguf.verified.json").exists());
    assert_eq!(after.models.len(), 4);
    assert_eq!(after.total_bytes, 450);
}

#[tokio::test]
async fn hex_set_launch_on_login_persists_disk_config_and_sends_live_control() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200).json_body(json!({"apiVersion": "2"}));
        })
        .await;
    let _models = server
        .mock_async(|when, then| {
            when.method(GET).path("/models");
            then.status(200).json_body(json!({"models": []}));
        })
        .await;
    let live_set = server
        .mock_async(|when, then| {
            when.method(POST).path("/control").json_body(json!({
                "version": 4,
                "command": "settings-set",
                "key": "enable_on_launch",
                "value": "false",
            }));
            then.status(200).json_body(json!({"ok": true}));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());
    let resp =
        handle_dictation_op("hex_set_launch_on_login", json!({"enabled": false}), &host).await;
    assert!(resp.ok, "unexpected error: {:?}", resp.error);
    assert_eq!(resp.data["launchOnLogin"], false);
    live_set.assert_calls_async(1).await;

    let hex_settings: Value = serde_json::from_str(
        &fs::read_to_string(host.hex_support_dir().join(SETTINGS_FILENAME)).unwrap(),
    )
    .unwrap();
    assert_eq!(hex_settings["enable_on_launch"], json!(false));

    let disk_cfg = config::load_from(&tmp.path().join(config::CONFIG_FILENAME));
    assert!(!disk_cfg.launch_on_login);
}

#[tokio::test]
async fn hotkey_status_reports_not_running_on_non_windows_and_restore_disarms() {
    let tmp = TempDir::new().unwrap();
    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), String::new(), test_cfg());
    let status = handle_dictation_op("hotkey_status", json!({}), &host).await;
    assert!(status.ok);
    #[cfg(not(windows))]
    assert_eq!(status.data["running"], false);

    let restore = handle_dictation_op("restore_hotkey", json!({}), &host).await;
    assert!(restore.ok);
}
