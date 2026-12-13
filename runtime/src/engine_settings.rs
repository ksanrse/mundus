//! Engine-owned settings shared by Runtime and Manager.

use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub const SETTINGS_FILE_NAME: &str = "engine-manager-settings.json";
// MIGRATION(KOS-267): remove after 2026-11-01. Settings file written by the
// Electron shell; it lands in the renamed data dir under its old name.
pub const LEGACY_SHELL_SETTINGS_FILE_NAME: &str = "kepler-shell-settings.json";
/// Авто-отчёт о краше при старте (MNDS-13). Default ON: падение без отчёта
/// остаётся незамеченным, а отчёт анонимный.
const AUTO_CRASH_REPORT_KEY: &str = "auto_crash_report";
/// Канал обновлений (MNDS-35): `stable` — только стабильные выпуски, `nightly`
/// — ещё и ночные сборки. По нему Engine выбирает ленту (`updater::feed`).
const UPDATE_CHANNEL_KEY: &str = "update_channel";
/// Пробная сборка не должна приезжать на машину, у которой об этом не просили,
/// поэтому канал по умолчанию — только стабильные выпуски.
const DEFAULT_UPDATE_CHANNEL: &str = "stable";
const UPDATE_CHANNELS: [&str; 2] = [DEFAULT_UPDATE_CHANNEL, "nightly"];
/// Сколько снимков базы Engine держит в `backups/` (ротация по количеству,
/// не по давности). Env `MUNDUS_BACKUP_RETAIN_COUNT` — override для тестов.
const BACKUP_RETENTION_COUNT_KEY: &str = "backup_retention_count";
pub const DEFAULT_BACKUP_RETENTION_COUNT: usize = 7;
const MIN_BACKUP_RETENTION_COUNT: usize = 1;
const MAX_BACKUP_RETENTION_COUNT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageTrackerSettingSource {
    Engine,
    LegacyMigrated,
    Default,
    TestOverride,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageTrackerStartupConfig {
    pub enabled: bool,
    pub source: UsageTrackerSettingSource,
}

pub fn settings_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SETTINGS_FILE_NAME)
}

fn read_object(path: &Path) -> Option<Map<String, Value>> {
    let value = serde_json::from_str::<Value>(&std::fs::read_to_string(path).ok()?).ok()?;
    value.as_object().cloned()
}

fn write_object_atomic(path: &Path, object: &Map<String, Value>) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or_else(|| Path::new(".")))?;
    let temporary = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let bytes = serde_json::to_vec_pretty(&Value::Object(object.clone()))?;
    {
        let mut file = std::fs::File::create(&temporary)?;
        use std::io::Write;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let from = temporary
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        let to = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
            .map_err(std::io::Error::from)
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(temporary, path)
    }
}

fn read_engine_usage_enabled(data_dir: &Path) -> Option<bool> {
    read_object(&settings_path(data_dir))?
        .get("usage_tracker")
        .and_then(Value::as_object)
        .and_then(|tracker| tracker.get("enabled"))
        .and_then(Value::as_bool)
}

fn read_legacy_usage_enabled(data_dir: &Path) -> Option<bool> {
    read_object(&data_dir.join(LEGACY_SHELL_SETTINGS_FILE_NAME))?
        .get("usageTrackerEnabled")
        .and_then(Value::as_bool)
}

pub fn resolve_usage_tracker(
    data_dir: &Path,
    test_override: Option<bool>,
) -> UsageTrackerStartupConfig {
    if let Some(enabled) = test_override {
        return UsageTrackerStartupConfig {
            enabled,
            source: UsageTrackerSettingSource::TestOverride,
        };
    }
    if let Some(enabled) = read_engine_usage_enabled(data_dir) {
        return UsageTrackerStartupConfig {
            enabled,
            source: UsageTrackerSettingSource::Engine,
        };
    }
    let Some(enabled) = read_legacy_usage_enabled(data_dir) else {
        return UsageTrackerStartupConfig {
            enabled: true,
            source: UsageTrackerSettingSource::Default,
        };
    };
    let path = settings_path(data_dir);
    let mut object = read_object(&path).unwrap_or_default();
    let tracker = object
        .entry("usage_tracker")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(tracker) = tracker.as_object_mut() {
        tracker.insert("enabled".into(), Value::Bool(enabled));
    } else {
        *tracker = Value::Object(Map::from_iter([("enabled".into(), Value::Bool(enabled))]));
    }
    if let Err(error) = write_object_atomic(&path, &object) {
        eprintln!("[mundus-engine] usage tracker settings migration failed: {error}");
    }
    UsageTrackerStartupConfig {
        enabled,
        source: UsageTrackerSettingSource::LegacyMigrated,
    }
}

pub fn read_settings(data_dir: &Path) -> Value {
    let mut object = read_object(&settings_path(data_dir)).unwrap_or_default();
    let enabled = object
        .get("usage_tracker")
        .and_then(Value::as_object)
        .and_then(|tracker| tracker.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    object
        .entry("usage_tracker")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(tracker) = object
        .get_mut("usage_tracker")
        .and_then(Value::as_object_mut)
    {
        tracker.insert("enabled".into(), Value::Bool(enabled));
    }
    let auto_crash = object
        .get(AUTO_CRASH_REPORT_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(true);
    object.insert(AUTO_CRASH_REPORT_KEY.into(), Value::Bool(auto_crash));
    let channel = object
        .get(UPDATE_CHANNEL_KEY)
        .and_then(Value::as_str)
        .filter(|value| UPDATE_CHANNELS.contains(value))
        .unwrap_or(DEFAULT_UPDATE_CHANNEL);
    object.insert(UPDATE_CHANNEL_KEY.into(), Value::String(channel.into()));
    let retention = object
        .get(BACKUP_RETENTION_COUNT_KEY)
        .and_then(Value::as_u64)
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| (MIN_BACKUP_RETENTION_COUNT..=MAX_BACKUP_RETENTION_COUNT).contains(value))
        .unwrap_or(DEFAULT_BACKUP_RETENTION_COUNT);
    object.insert(
        BACKUP_RETENTION_COUNT_KEY.into(),
        Value::from(retention as u64),
    );
    Value::Object(object)
}

/// Авто-отчёт о краше включён, пока в настройках не сказано обратное.
pub fn auto_crash_report_enabled(data_dir: &Path) -> bool {
    read_object(&settings_path(data_dir))
        .and_then(|object| object.get(AUTO_CRASH_REPORT_KEY).cloned())
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
}

/// Канал обновлений: `nightly` или `stable` — им Engine выбирает ленту.
pub fn update_channel(data_dir: &Path) -> String {
    read_object(&settings_path(data_dir))
        .and_then(|object| object.get(UPDATE_CHANNEL_KEY).cloned())
        .and_then(|value| value.as_str().map(str::to_owned))
        .filter(|value| UPDATE_CHANNELS.contains(&value.as_str()))
        .unwrap_or_else(|| DEFAULT_UPDATE_CHANNEL.to_owned())
}

/// Сколько снимков базы держать в `backups/`: валидное значение из настроек.
pub fn backup_retention_count(data_dir: &Path) -> usize {
    read_object(&settings_path(data_dir))
        .and_then(|object| object.get(BACKUP_RETENTION_COUNT_KEY).cloned())
        .and_then(|value| value.as_u64())
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| (MIN_BACKUP_RETENTION_COUNT..=MAX_BACKUP_RETENTION_COUNT).contains(value))
        .unwrap_or(DEFAULT_BACKUP_RETENTION_COUNT)
}

pub fn update_settings(
    data_dir: &Path,
    usage_tracker_enabled: Option<bool>,
    auto_crash_report: Option<bool>,
    update_channel: Option<&str>,
    backup_retention_count: Option<usize>,
) -> Result<Value, String> {
    let path = settings_path(data_dir);
    let mut object = read_object(&path).unwrap_or_default();
    if let Some(count) = backup_retention_count {
        if !(MIN_BACKUP_RETENTION_COUNT..=MAX_BACKUP_RETENTION_COUNT).contains(&count) {
            return Err("invalid-backup-retention-count".into());
        }
        object.insert(BACKUP_RETENTION_COUNT_KEY.into(), Value::from(count as u64));
    }
    if let Some(channel) = update_channel {
        if !UPDATE_CHANNELS.contains(&channel) {
            return Err("invalid-update-channel".into());
        }
        object.insert(UPDATE_CHANNEL_KEY.into(), Value::String(channel.into()));
    }
    if let Some(enabled) = auto_crash_report {
        object.insert(AUTO_CRASH_REPORT_KEY.into(), Value::Bool(enabled));
    }
    if let Some(enabled) = usage_tracker_enabled {
        let tracker = object
            .entry("usage_tracker")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(tracker) = tracker.as_object_mut() {
            tracker.insert("enabled".into(), Value::Bool(enabled));
        } else {
            *tracker = Value::Object(Map::from_iter([("enabled".into(), Value::Bool(enabled))]));
        }
    }
    write_object_atomic(&path, &object).map_err(|error| error.to_string())?;
    Ok(read_settings(data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_false_migrates_without_mutating_shell_settings() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(LEGACY_SHELL_SETTINGS_FILE_NAME);
        std::fs::write(
            &legacy,
            r#"{"usageTrackerEnabled":false,"hiddenCommandIds":["focus.start"]}"#,
        )
        .unwrap();
        let before = std::fs::read_to_string(&legacy).unwrap();
        let resolved = resolve_usage_tracker(dir.path(), None);
        assert!(!resolved.enabled);
        assert_eq!(resolved.source, UsageTrackerSettingSource::LegacyMigrated);
        assert_eq!(read_engine_usage_enabled(dir.path()), Some(false));
        assert_eq!(std::fs::read_to_string(legacy).unwrap(), before);
    }

    #[test]
    fn engine_setting_wins_and_updates_preserve_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            settings_path(dir.path()),
            concat!(
                r#"{"future_root":{"x":true,"future":7},"#,
                r#""usage_tracker":{"enabled":true}}"#
            ),
        )
        .unwrap();
        assert!(resolve_usage_tracker(dir.path(), None).enabled);
        let result = update_settings(dir.path(), Some(false), None, None, None).unwrap();
        assert_eq!(result["future_root"]["future"], 7);
        assert_eq!(result["future_root"]["x"], true);
        assert_eq!(result["usage_tracker"]["enabled"], false);
    }

    #[test]
    fn auto_crash_reports_default_on_and_can_be_switched_off() {
        let dir = tempfile::tempdir().unwrap();
        assert!(auto_crash_report_enabled(dir.path()));
        assert_eq!(read_settings(dir.path())["auto_crash_report"], true);
        update_settings(dir.path(), None, Some(false), None, None).unwrap();
        assert!(!auto_crash_report_enabled(dir.path()));
        assert_eq!(read_settings(dir.path())["auto_crash_report"], false);
    }

    #[test]
    fn test_override_is_not_persisted() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!resolve_usage_tracker(dir.path(), Some(false)).enabled);
        assert!(!settings_path(dir.path()).exists());
    }

    #[test]
    fn update_channel_defaults_to_stable_and_rejects_anything_else() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(update_channel(dir.path()), "stable");
        assert_eq!(read_settings(dir.path())["update_channel"], "stable");
        let saved = update_settings(dir.path(), None, None, Some("nightly"), None).unwrap();
        assert_eq!(saved["update_channel"], "nightly");
        assert_eq!(update_channel(dir.path()), "nightly");
        assert_eq!(
            update_settings(dir.path(), None, None, Some("beta"), None),
            Err("invalid-update-channel".into())
        );
        assert_eq!(
            update_channel(dir.path()),
            "nightly",
            "a refused value changes nothing"
        );
    }

    #[test]
    fn backup_retention_count_defaults_to_7_and_validates_range() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            backup_retention_count(dir.path()),
            DEFAULT_BACKUP_RETENTION_COUNT
        );
        assert_eq!(read_settings(dir.path())["backup_retention_count"], 7);
        let saved = update_settings(dir.path(), None, None, None, Some(10)).unwrap();
        assert_eq!(saved["backup_retention_count"], 10);
        assert_eq!(backup_retention_count(dir.path()), 10);
        assert_eq!(
            update_settings(dir.path(), None, None, None, Some(0)),
            Err("invalid-backup-retention-count".into())
        );
        assert_eq!(
            update_settings(dir.path(), None, None, None, Some(101)),
            Err("invalid-backup-retention-count".into())
        );
        assert_eq!(backup_retention_count(dir.path()), 10);
    }
}
