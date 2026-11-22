use serde::{Deserialize, Serialize};
use std::io::Write as _;
use std::path::{Path, PathBuf};

pub const CONFIG_FILENAME: &str = "dictation-config.json";
// TODO(unified-dictation): sync shared dictation settings (hotkey, trigger/inject mode,
// audio ducking, launch_on_login, show_dock_icon) across Hex and future providers (e.g. Handy).

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TriggerMode {
    #[default]
    Toggle,
    PushToTalk,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InjectMode {
    #[default]
    AutoPaste,
    ClipboardOnly,
}

pub fn default_launch_on_login() -> bool {
    false
}

pub fn default_show_menu_bar_icon() -> bool {
    false
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct DictationConfig {
    pub hotkey: String,
    pub trigger_mode: TriggerMode,
    pub inject_mode: InjectMode,
    #[serde(default)]
    pub microphone_device_id: Option<String>,
    #[serde(default)]
    pub duck_audio_during_recording: bool,
    #[serde(default = "default_launch_on_login")]
    pub launch_on_login: bool,
    #[serde(default)]
    pub show_dock_icon: bool,
    #[serde(default = "default_show_menu_bar_icon")]
    pub show_menu_bar_icon: bool,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            hotkey: "Ctrl+Shift+;".into(),
            trigger_mode: TriggerMode::Toggle,
            inject_mode: InjectMode::AutoPaste,
            microphone_device_id: None,
            duck_audio_during_recording: false,
            launch_on_login: default_launch_on_login(),
            show_dock_icon: false,
            show_menu_bar_icon: default_show_menu_bar_icon(),
        }
    }
}

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("MUNDUS_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var("APPDATA")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
        });
    base.join("Mundus")
}

pub fn config_path() -> PathBuf {
    data_dir().join(CONFIG_FILENAME)
}

pub fn load() -> DictationConfig {
    load_from(&config_path())
}

pub fn load_from(path: &Path) -> DictationConfig {
    if matches!(std::fs::metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        let backup = backup_path(path);
        if let Ok(cfg) = read_config_file(&backup) {
            eprintln!(
                "[dictation] WARN config missing for {}; restored backup",
                path.display()
            );
            return cfg;
        }
        if let Some(cfg) = read_config_file_lenient(&backup) {
            eprintln!(
                "[dictation] WARN config missing for {}; recovered backup fields field-by-field",
                path.display()
            );
            return cfg;
        }
        return DictationConfig::default();
    }
    match read_config_file(path) {
        Ok(cfg) => cfg,
        Err(primary_err) => match read_config_file(&backup_path(path)) {
            Ok(cfg) => {
                eprintln!(
                    "[dictation] WARN config load failed for {} ({primary_err}); restored backup",
                    path.display()
                );
                cfg
            }
            Err(backup_err) => {
                if let Some(cfg) = read_config_file_lenient(path)
                    .or_else(|| read_config_file_lenient(&backup_path(path)))
                {
                    eprintln!(
                        "[dictation] WARN config strict load failed for {} ({primary_err}); \
                         recovered fields field-by-field",
                        path.display()
                    );
                    return cfg;
                }
                eprintln!(
                    "[dictation] WARN config load failed for {} ({primary_err}); \
                     backup failed ({backup_err}); using defaults",
                    path.display()
                );
                DictationConfig::default()
            }
        },
    }
}

fn read_config_file_lenient(path: &Path) -> Option<DictationConfig> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(deserialize_lenient(&value))
}

fn deserialize_lenient(value: &serde_json::Value) -> DictationConfig {
    let mut cfg = DictationConfig::default();
    let Some(obj) = value.as_object() else {
        return cfg;
    };
    macro_rules! field {
        ($key:literal, $target:expr) => {
            if let Some(v) = obj.get($key) {
                if let Ok(parsed) = serde_json::from_value(v.clone()) {
                    $target = parsed;
                }
            }
        };
    }
    field!("hotkey", cfg.hotkey);
    field!("triggerMode", cfg.trigger_mode);
    field!("injectMode", cfg.inject_mode);
    field!("microphoneDeviceId", cfg.microphone_device_id);
    field!("duckAudioDuringRecording", cfg.duck_audio_during_recording);
    field!("launchOnLogin", cfg.launch_on_login);
    field!("showDockIcon", cfg.show_dock_icon);
    field!("showMenuBarIcon", cfg.show_menu_bar_icon);
    cfg
}

pub fn save(cfg: &DictationConfig) -> std::io::Result<()> {
    save_to(&config_path(), cfg)
}

pub fn save_to(path: &Path, cfg: &DictationConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    write_atomic(path, text.as_bytes())?;
    if let Err(e) = write_atomic(&backup_path(path), text.as_bytes()) {
        eprintln!("[dictation] WARN config backup save failed: {e}");
    }
    Ok(())
}

fn read_config_file(path: &Path) -> Result<DictationConfig, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension(format!(
        "{}.bak",
        path.extension().and_then(|s| s.to_str()).unwrap_or("json")
    ))
}

fn atomic_temp_path(path: &Path) -> PathBuf {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(
        ".{}.tmp.{}.{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(CONFIG_FILENAME),
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
}

static ATOMIC_WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _guard = ATOMIC_WRITE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp_path = atomic_temp_path(path);
    let result = (|| {
        {
            let mut f = std::fs::File::create(&temp_path)?;
            f.write_all(bytes)?;
            f.sync_all()?;
        }

        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows::core::PCWSTR;
            use windows::Win32::Storage::FileSystem::{
                MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
            };

            let from: Vec<u16> = temp_path.as_os_str().encode_wide().chain([0]).collect();
            let to: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            unsafe {
                MoveFileExW(
                    PCWSTR(from.as_ptr()),
                    PCWSTR(to.as_ptr()),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
                )
                .map_err(std::io::Error::other)
            }
        }
        #[cfg(not(windows))]
        {
            std::fs::rename(&temp_path, path)
        }
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp_path);
    }
    result
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default, clippy::panic)]
#[path = "config/tests.rs"]
mod tests;
