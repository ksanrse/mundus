use super::{
    atomic_temp_path, backup_path, load_from, save_to, write_atomic, DictationConfig, InjectMode,
    TriggerMode, CONFIG_FILENAME,
};
use tempfile::TempDir;

#[test]
fn load_returns_default_when_missing() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join(CONFIG_FILENAME);
    let cfg = load_from(&path);
    assert_eq!(cfg.hotkey, "Ctrl+Shift+;");
    assert_eq!(cfg.trigger_mode, TriggerMode::Toggle);
    assert_eq!(cfg.inject_mode, InjectMode::AutoPaste);
    assert_eq!(cfg.microphone_device_id, None);
    assert!(!cfg.duck_audio_during_recording);
    assert!(!cfg.launch_on_login);
    assert!(!cfg.show_dock_icon);
    assert!(!cfg.show_menu_bar_icon);
}

#[test]
fn save_then_load_roundtrip() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    let cfg = DictationConfig {
        hotkey: "Ctrl+Alt+D".into(),
        trigger_mode: TriggerMode::PushToTalk,
        inject_mode: InjectMode::ClipboardOnly,
        microphone_device_id: Some("mic-42".into()),
        duck_audio_during_recording: true,
        launch_on_login: false,
        show_dock_icon: true,
        show_menu_bar_icon: true,
    };
    save_to(&path, &cfg).expect("save");
    let loaded = load_from(&path);
    assert_eq!(loaded, cfg);
}

#[test]
fn load_ignores_legacy_fields_on_disk() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("legacy.json");
    std::fs::write(
        &path,
        concat!(
            r#"{"hotkey":"Ctrl+Alt+Space","triggerMode":"push_to_talk","language":"ru","#,
            r#""injectMode":"clipboard_only","networkProfile":{"kind":"system"},"#,
            r#""provider":"groq","providerEnabled":true,"model":"whisper-large-v3","#,
            r#""localEngine":"whisper.cpp","localModel":"parakeet-ultra","#,
            r#""localIdleUnloadMs":600000,"duckAudioDuringRecording":true}"#
        ),
    )
    .expect("write");
    let loaded = load_from(&path);
    assert_eq!(loaded.hotkey, "Ctrl+Alt+Space");
    assert_eq!(loaded.trigger_mode, TriggerMode::PushToTalk);
    assert_eq!(loaded.inject_mode, InjectMode::ClipboardOnly);
    assert!(loaded.duck_audio_during_recording);
}

#[test]
fn load_ignores_malformed_json() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("broken.json");
    std::fs::write(&path, "{not json").expect("write");
    let cfg = load_from(&path);
    assert_eq!(cfg.hotkey, "Ctrl+Shift+;");
}

#[test]
fn load_uses_backup_when_primary_is_malformed() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    let mut cfg = DictationConfig::default();
    cfg.hotkey = "Super+H".into();
    cfg.inject_mode = InjectMode::ClipboardOnly;
    save_to(&path, &cfg).expect("save");
    std::fs::write(&path, "{truncated").expect("corrupt primary");

    let loaded = load_from(&path);
    assert_eq!(loaded.hotkey, "Super+H");
    assert_eq!(loaded.inject_mode, InjectMode::ClipboardOnly);
}

#[test]
fn load_uses_backup_when_primary_is_missing() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    let mut cfg = DictationConfig::default();
    cfg.hotkey = "Shift+PageUp".into();
    save_to(&path, &cfg).expect("save");
    std::fs::remove_file(&path).expect("remove primary");

    let loaded = load_from(&path);
    assert_eq!(loaded.hotkey, "Shift+PageUp");
}

#[test]
fn lenient_recovery_preserves_hotkey_when_one_field_is_bad_typed() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    std::fs::write(
        &path,
        concat!(
            r#"{"hotkey":"Shift+PageUp","triggerMode":"push_to_talk","#,
            r#""injectMode":"clipboard_only","duckAudioDuringRecording":"not-a-bool"}"#
        ),
    )
    .expect("write");

    let loaded = load_from(&path);
    assert_eq!(loaded.hotkey, "Shift+PageUp");
    assert_eq!(loaded.trigger_mode, TriggerMode::PushToTalk);
    assert_eq!(loaded.inject_mode, InjectMode::ClipboardOnly);
    assert!(!loaded.duck_audio_during_recording);
}

#[test]
fn save_writes_backup_copy() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    save_to(&path, &DictationConfig::default()).expect("save");
    assert!(backup_path(&path).exists());
}

#[test]
fn atomic_temp_paths_are_unique_per_write() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    assert_ne!(atomic_temp_path(&path), atomic_temp_path(&path));
}

#[test]
fn concurrent_saves_leave_valid_files_and_no_temps() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        for index in 0..8 {
            let path = &path;
            let barrier = &barrier;
            scope.spawn(move || {
                let cfg = DictationConfig {
                    hotkey: format!("Ctrl+Shift+{index}"),
                    ..Default::default()
                };
                barrier.wait();
                save_to(path, &cfg).expect("concurrent save");
            });
        }
    });

    for saved_path in [&path, &backup_path(&path)] {
        let bytes = std::fs::read(saved_path).expect("saved config");
        serde_json::from_slice::<DictationConfig>(&bytes).expect("valid config JSON");
    }
    assert!(std::fs::read_dir(tmp.path())
        .expect("read tempdir")
        .all(|entry| !entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .contains(".tmp.")));
}

#[test]
fn failed_atomic_replace_removes_temp_file() {
    let tmp = TempDir::new().expect("tempdir");
    let destination = tmp.path().join("destination");
    std::fs::create_dir(&destination).expect("destination directory");
    assert!(write_atomic(&destination, b"config").is_err());
    assert!(std::fs::read_dir(tmp.path())
        .expect("read tempdir")
        .all(|entry| !entry
            .expect("entry")
            .file_name()
            .to_string_lossy()
            .contains(".tmp.")));
}

#[test]
fn save_replaces_existing_config() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("cfg.json");
    save_to(&path, &DictationConfig::default()).expect("first save");

    let cfg = DictationConfig {
        hotkey: "Ctrl+Shift+K".into(),
        inject_mode: InjectMode::ClipboardOnly,
        ..Default::default()
    };
    save_to(&path, &cfg).expect("second save");

    let loaded = load_from(&path);
    assert_eq!(loaded.hotkey, "Ctrl+Shift+K");
    assert_eq!(loaded.inject_mode, InjectMode::ClipboardOnly);
}
