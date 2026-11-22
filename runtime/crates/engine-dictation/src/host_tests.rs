use httpmock::prelude::*;
use tempfile::TempDir;

use super::*;
use crate::hex::{
    hotkeys_match, DiscoveryRecord, DISCOVERY_FILENAME, ERR_HOTKEY_CONFLICT, ERR_INSTALL_HEX,
    ERR_SELECT_MODEL, ERR_UPDATE_HEX, SETTINGS_FILENAME,
};

fn test_cfg() -> DictationConfig {
    DictationConfig {
        hotkey: "Ctrl+Shift+;".into(),
        trigger_mode: TriggerMode::Toggle,
        inject_mode: InjectMode::ClipboardOnly,
        microphone_device_id: None,
        duck_audio_during_recording: false,
        launch_on_login: true,
        show_dock_icon: false,
    }
}

fn write_discovery(support_dir: &std::path::Path, port: u16, api_version: &str, token: &str) {
    std::fs::create_dir_all(support_dir).unwrap();
    let rec = DiscoveryRecord {
        port,
        token: token.into(),
        api_version: api_version.into(),
        pid: std::process::id(),
    };
    std::fs::write(
        support_dir.join(DISCOVERY_FILENAME),
        serde_json::to_vec(&rec).unwrap(),
    )
    .unwrap();
}

#[tokio::test]
async fn missing_local_api_json_returns_install_hex_and_sets_error_state() {
    let tmp = TempDir::new().unwrap();
    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), String::new(), test_cfg());

    let status_resp = handle_dictation_op("hex_status", json!({}), &host).await;
    assert!(status_resp.ok);
    assert_eq!(status_resp.data["state"], "not_installed");
    assert_eq!(status_resp.data["error"], ERR_INSTALL_HEX);

    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "toggle", "phase": "down"}),
    )
    .await;
    let state = host.current_state().await;
    assert_eq!(state["state"], "error");
    assert_eq!(state["lastError"], ERR_INSTALL_HEX);
}

#[tokio::test]
async fn dead_port_or_unauthorized_returns_install_hex() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let unauthorized = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(401).json_body(json!({"code": "unauthorized"}));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());

    let audio_b64 = base64::engine::general_purpose::STANDARD.encode(b"RIFFxxxxWAVEfmt ");
    let resp = handle_dictation_op(
        "speech.transcribe",
        json!({"audioB64": audio_b64, "delivery": "text_only"}),
        &host,
    )
    .await;
    assert!(!resp.ok);
    assert_eq!(resp.error.as_deref(), Some(ERR_INSTALL_HEX));
    unauthorized.assert_async().await;

    let state = host.current_state().await;
    assert_eq!(state["state"], "error");
    assert_eq!(state["lastError"], ERR_INSTALL_HEX);
    assert_eq!(state["hex"]["state"], "not_running");
}

#[tokio::test]
async fn incompatible_api_version_returns_update_hex_without_calling_endpoints() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let dictations_mock = server
        .mock_async(|when, then| {
            when.method(POST).path("/dictations");
            then.status(201);
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), String::new(), test_cfg());
    write_discovery(host.hex_support_dir(), server.port(), "1", "hex_token");

    let status_resp = handle_dictation_op("hex_status", json!({}), &host).await;
    assert!(status_resp.ok);
    assert_eq!(status_resp.data["state"], "incompatible");
    assert_eq!(status_resp.data["error"], ERR_UPDATE_HEX);

    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "ptt", "phase": "down"}),
    )
    .await;
    dictations_mock.assert_calls_async(0).await;

    let state = host.current_state().await;
    assert_eq!(state["state"], "error");
    assert_eq!(state["lastError"], ERR_UPDATE_HEX);

    write_discovery(host.hex_support_dir(), server.port(), "3", "hex_token");
    let audio_b64 = base64::engine::general_purpose::STANDARD.encode(b"RIFFxxxxWAVE");
    let resp = handle_dictation_op(
        "speech.transcribe",
        json!({"audioB64": audio_b64, "delivery": "text_only"}),
        &host,
    )
    .await;
    assert!(!resp.ok);
    assert_eq!(resp.error.as_deref(), Some(ERR_UPDATE_HEX));
}

#[tokio::test]
async fn model_not_loaded_or_missing_models_returns_select_model_in_hex() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200)
                .json_body(json!({"apiVersion": "2", "version": "0.9.0"}));
        })
        .await;
    let models_mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/models");
            then.status(200)
                .json_body(json!({"models": [{"id": "parakeet-v3", "installed": false}]}));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());

    let status = handle_dictation_op("hex_status", json!({}), &host).await;
    assert_eq!(status.data["state"], "model_not_ready");
    assert_eq!(status.data["error"], ERR_SELECT_MODEL);

    let audio_b64 = base64::engine::general_purpose::STANDARD.encode(b"RIFFxxxxWAVE");
    let resp = handle_dictation_op(
        "speech.transcribe",
        json!({"audioB64": audio_b64, "delivery": "text_only"}),
        &host,
    )
    .await;
    assert!(!resp.ok);
    assert_eq!(resp.error.as_deref(), Some(ERR_SELECT_MODEL));
    models_mock.delete_async().await;

    let _models_installed = server
        .mock_async(|when, then| {
            when.method(GET).path("/models");
            then.status(200).json_body(
                json!({"models": [{"id": "parakeet-v3", "installed": true, "verified": true}]}),
            );
        })
        .await;
    let dictations_503 = server
        .mock_async(|when, then| {
            when.method(POST).path("/dictations");
            then.status(503)
                .json_body(json!({"code": "model-not-loaded", "message": "raw 503"}));
        })
        .await;

    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "ptt", "phase": "down"}),
    )
    .await;
    let state = host.current_state().await;
    assert_eq!(state["state"], "error");
    assert_eq!(state["lastError"], ERR_SELECT_MODEL);
    dictations_503.delete_async().await;

    let _dictations_409 = server
        .mock_async(|when, then| {
            when.method(POST).path("/dictations");
            then.status(409)
                .json_body(json!({"code": "model-not-ready"}));
        })
        .await;
    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "ptt", "phase": "down"}),
    )
    .await;
    let state = host.current_state().await;
    assert_eq!(state["state"], "error");
    assert_eq!(state["lastError"], ERR_SELECT_MODEL);
}

#[tokio::test]
async fn hotkey_conflict_detected_on_trigger_and_update_config() {
    assert!(hotkeys_match("Ctrl+Space", "control+space"));
    assert!(hotkeys_match(
        "Ctrl+Shift+;",
        "left-control+shift+semicolon"
    ));
    assert!(!hotkeys_match("Ctrl+Shift+;", "control+space"));

    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200).json_body(json!({"apiVersion": "2"}));
        })
        .await;
    let _control = server
        .mock_async(|when, then| {
            when.method(POST).path("/control");
            then.status(200).json_body(json!({
                "settings": [{"key": "dictation_hotkey", "value": "control+space"}]
            }));
        })
        .await;

    let mut cfg = test_cfg();
    cfg.hotkey = "Ctrl+Space".into();
    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), cfg);

    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "toggle", "phase": "down"}),
    )
    .await;
    let state = host.current_state().await;
    assert_eq!(state["state"], "error");
    assert!(state["lastError"]
        .as_str()
        .unwrap()
        .contains("смени клавишу в Hex"));
    assert_eq!(state["lastError"], ERR_HOTKEY_CONFLICT);

    let update_conflict =
        handle_dictation_op("update_config", json!({"hotkey": "Control+Space"}), &host).await;
    assert!(!update_conflict.ok);
    assert!(update_conflict
        .error
        .as_deref()
        .unwrap()
        .contains("смени клавишу в Hex"));

    let update_ok =
        handle_dictation_op("update_config", json!({"hotkey": "Ctrl+Shift+;"}), &host).await;
    assert!(update_ok.ok);
    assert_eq!(update_ok.data["config"]["hotkey"], "Ctrl+Shift+;");
}

#[tokio::test]
async fn global_dictation_happy_path_ptt_and_toggle_calls_hex_sdk() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let expected_token = format!("hex_{}", "0".repeat(64));

    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200).json_body(json!({"apiVersion": "2"}));
        })
        .await;
    let _models = server
        .mock_async(|when, then| {
            when.method(GET).path("/models");
            then.status(200).json_body(
                json!({"models": [{"id": "parakeet-v3", "installed": true, "verified": true}]}),
            );
        })
        .await;
    let start_mock = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/dictations")
                .header("Authorization", format!("Bearer {expected_token}"))
                .json_body(json!({"source": "mundus", "partials": false}));
            then.status(201).json_body(json!({
                "id": 42,
                "ownerToken": "owner_secret_42",
                "sampleRate": 16000
            }));
        })
        .await;
    let finish_mock = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/dictations/42/finish")
                .header("Authorization", format!("Bearer {expected_token}"))
                .header("X-Hex-Dictation-Token", "owner_secret_42");
            then.status(200).json_body(json!({
                "transcript": "привет мир из hex",
                "durationMs": 2000
            }));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());
    std::fs::write(
        host.hex_support_dir().join(SETTINGS_FILENAME),
        r#"{"dictation_hotkey": "control+space"}"#,
    )
    .unwrap();
    let mut events = host.subscribe();

    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "ptt", "phase": "down"}),
    )
    .await;
    assert_eq!(host.current_state().await["state"], "recording");

    handle_engine_trigger(
        &host,
        &json!({"event": "dictation.trigger", "kind": "ptt", "phase": "up"}),
    )
    .await;
    assert_eq!(host.current_state().await["state"], "idle");

    start_mock.assert_calls_async(1).await;
    finish_mock.assert_calls_async(1).await;

    let stats = handle_dictation_op("get_stats", json!({}), &host).await;
    assert_eq!(stats.data["totalSessions"], 1);
    assert_eq!(stats.data["totalWords"], 4);

    let mut saw_recording = false;
    let mut saw_transcribing = false;
    let mut saw_transcript = false;
    while let Ok(ev) = events.try_recv() {
        if ev["event"] == "dictation_state_changed" {
            if ev["state"] == "recording" {
                saw_recording = true;
            } else if ev["state"] == "transcribing" {
                saw_transcribing = true;
            }
        } else if ev["event"] == "dictation_transcript" {
            assert_eq!(ev["text"], "привет мир из hex");
            saw_transcript = true;
        }
    }
    assert!(saw_recording && saw_transcribing && saw_transcript);

    let toggle1 = handle_dictation_op("toggle", json!({}), &host).await;
    assert_eq!(toggle1.data["state"], "recording");
    let toggle2 = handle_dictation_op("toggle", json!({}), &host).await;
    assert_eq!(toggle2.data["state"], "idle");
    start_mock.assert_calls_async(2).await;
    finish_mock.assert_calls_async(2).await;
}

#[tokio::test]
async fn cancel_during_recording_calls_hex_cancel_and_transitions_to_idle() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200).json_body(json!({"apiVersion": "2"}));
        })
        .await;
    let _start = server
        .mock_async(|when, then| {
            when.method(POST).path("/dictations");
            then.status(201).json_body(json!({
                "id": 99,
                "ownerToken": "cancel_token_99",
                "sampleRate": 16000
            }));
        })
        .await;
    let cancel_mock = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/dictations/99/cancel")
                .header("X-Hex-Dictation-Token", "cancel_token_99");
            then.status(200).json_body(json!({"ok": true}));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());
    std::fs::write(
        host.hex_support_dir().join(SETTINGS_FILENAME),
        r#"{"dictation_hotkey": "control+space"}"#,
    )
    .unwrap();

    handle_dictation_op("toggle", json!({}), &host).await;
    assert_eq!(host.current_state().await["state"], "recording");

    let cancel_resp = handle_dictation_op("cancel", json!({}), &host).await;
    assert!(cancel_resp.ok);
    assert_eq!(cancel_resp.data["state"], "idle");
    assert_eq!(host.current_state().await["state"], "idle");
    cancel_mock.assert_calls_async(1).await;
}

#[tokio::test]
async fn speech_transcribe_resolves_hex_model_and_posts_raw_wav() {
    let tmp = TempDir::new().unwrap();
    let server = MockServer::start_async().await;
    let _health = server
        .mock_async(|when, then| {
            when.method(GET).path("/health");
            then.status(200).json_body(json!({"apiVersion": "2"}));
        })
        .await;
    let models_mock = server
        .mock_async(|when, then| {
            when.method(GET).path("/models");
            then.status(200).json_body(json!({
                "models": [
                    {"id": "whisper-small", "installed": false, "verified": false},
                    {"id": "parakeet-tdt-0.6b-v3", "installed": true, "verified": true}
                ]
            }));
        })
        .await;
    let wav_payload = b"RIFF0000WAVEfmt 0000000000000000data0000";
    let transcribe_mock = server
        .mock_async(|when, then| {
            when.method(POST)
                .path("/transcriptions")
                .query_param("model", "parakeet-tdt-0.6b-v3")
                .header("content-type", "audio/wav")
                .body("RIFF0000WAVEfmt 0000000000000000data0000");
            then.status(200).json_body(json!({
                "transcript": "распознанный голос для атласа",
                "durationMs": 1450
            }));
        })
        .await;

    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), server.base_url(), test_cfg());
    let audio_b64 = base64::engine::general_purpose::STANDARD.encode(wav_payload);
    let resp = handle_dictation_op(
        "speech.transcribe",
        json!({"audioB64": audio_b64, "delivery": "text_only"}),
        &host,
    )
    .await;

    assert!(resp.ok, "unexpected error: {:?}", resp.error);
    assert_eq!(resp.data["text"], "распознанный голос для атласа");
    assert_eq!(resp.data["injected"], false);
    assert_eq!(resp.data["delivery"], "text_only");
    assert_eq!(resp.data["durationMs"], 1450);
    models_mock.assert_calls_async(1).await;
    transcribe_mock.assert_calls_async(1).await;
}

#[tokio::test]
async fn removed_legacy_operations_return_unknown_sub_operation() {
    let tmp = TempDir::new().unwrap();
    let host = DictationHost::new_for_test(tmp.path().to_path_buf(), String::new(), test_cfg());
    for op in [
        "set_api_key",
        "verify_api_key",
        "test_connectivity",
        "submit_audio",
        "start_recording",
        "list_pending",
        "retry",
        "discard",
        "discard_all",
        "retry_all",
        "list_local_models",
        "download_local_model",
        "use_local_model",
        "delete_local_model",
        "local_status",
    ] {
        let resp = handle_dictation_op(op, json!({}), &host).await;
        assert!(!resp.ok, "{op} should fail");
        assert!(
            resp.error
                .as_deref()
                .unwrap_or("")
                .contains("unknown sub-operation"),
            "{op} returned {:?}",
            resp.error
        );
    }
}
