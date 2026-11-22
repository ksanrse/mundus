use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::native_apps::{self, NativeAppInstall, NativeAppStore};

use super::{InstalledPlugin, PluginError, PluginManifest, PluginStore, Result};

pub const DICTATION_PLUGIN_ID: &str = "computer.mundus.dictation";
pub const HEX_REPOSITORY: &str = "anomalyco/hex";

fn support_dir_for(store: &PluginStore) -> PathBuf {
    if let Ok(val) = std::env::var("HEX_APPLICATION_SUPPORT_DIR") {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if cfg!(test) {
        return store.data_dir.join("hex-support");
    }
    crate::dictation::hex::default_support_dir()
}

pub fn is_legacy_dictation_install(record: &NativeAppInstall) -> bool {
    record.id == DICTATION_PLUGIN_ID
        && (record.repository.contains("makekosmos/dictation")
            || record.executable.contains("dictation-gpui")
            || record.release_tag.starts_with("gpui-"))
}

pub fn sweep_legacy_dictation(apps: &NativeAppStore) {
    let is_legacy_record = apps
        .current(DICTATION_PLUGIN_ID)
        .ok()
        .flatten()
        .is_some_and(|rec| is_legacy_dictation_install(&rec));
    let app_dir = apps.root().join(DICTATION_PLUGIN_ID);
    let raw_legacy = !is_legacy_record
        && fs::read_to_string(app_dir.join("install.json"))
            .ok()
            .is_some_and(|text| {
                text.contains("dictation-gpui") || text.contains("makekosmos/dictation")
            });
    if !is_legacy_record && !raw_legacy {
        return;
    }
    if apps.uninstall(DICTATION_PLUGIN_ID).is_err() {
        let _ = fs::remove_file(app_dir.join("install.json"));
        let _ = fs::remove_dir_all(app_dir.join("0.4.4"));
    }
    tracing::info!(
        target: "plugins",
        id = DICTATION_PLUGIN_ID,
        "removed legacy pre-Hex dictation-gpui installation"
    );
}

pub fn normalize_dictation_manifest(plugin: &mut PluginManifest) {
    if plugin.id == DICTATION_PLUGIN_ID {
        plugin.settings.clear();
        plugin.settings_op = None;
        plugin.summary =
            "Речь в текст по горячей клавише через Hex и вставка в активное окно.".into();
        plugin.source = super::manifest::PluginSource::Release {
            repository: HEX_REPOSITORY.into(),
            tag_prefix: "v".into(),
            asset: "hex".into(),
            bundle: Some("Hex".into()),
        };
    }
}

pub async fn install_hex(
    store: &PluginStore,
    manifest: &PluginManifest,
) -> Result<InstalledPlugin> {
    let support_dir = support_dir_for(store);
    if store
        .apps
        .app_is_running(DICTATION_PLUGIN_ID)
        .unwrap_or(false)
    {
        crate::dictation::hex::quit_hex(&support_dir).await;
    }
    let app_dir = store.apps.root().join(&manifest.id);
    let artifact = crate::dictation::hex::download_and_stage_hex(&app_dir)
        .await
        .map_err(PluginError::Install)?;

    let installed_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let record = NativeAppInstall {
        schema_version: 1,
        id: manifest.id.clone(),
        version: artifact.version,
        executable: artifact.executable,
        sha256: artifact.sha256,
        size: artifact.size,
        repository: HEX_REPOSITORY.to_owned(),
        release_tag: artifact.release_tag,
        installed_at,
    };
    crate::lock_file::write_owner_only_json(&app_dir.join("install.json"), &record)
        .map_err(|error| PluginError::Install(error.to_string()))?;
    let mut normalized = manifest.clone();
    normalize_dictation_manifest(&mut normalized);
    store.save_manifest(&normalized)?;

    let _ = crate::dictation::hex::ensure_parakeet_ultra_on_disk(&support_dir);
    if !cfg!(test) {
        crate::dictation::hex::ensure_hex_parakeet_ultra_enabled();
    }
    let cfg = crate::dictation::config::load_from(
        &store.data_dir.join(crate::dictation::CONFIG_FILENAME),
    );
    let _ = crate::dictation::hex::set_show_dock_icon_on_disk(&support_dir, cfg.show_dock_icon);
    if crate::dictation::hex::read_show_menu_bar_icon_from_disk(&support_dir).is_none() {
        let _ = crate::dictation::hex::set_show_menu_bar_icon_on_disk(
            &support_dir,
            cfg.show_menu_bar_icon,
        );
    }
    crate::dictation::hex::sync_shared_models_in(&store.data_dir, &support_dir);

    if let Err(err) = spawn_hex_hidden(store, &manifest.id) {
        tracing::warn!(target: "plugins", %err, "auto-launch Hex after install failed");
    }

    let stored = store
        .record(&manifest.id)?
        .ok_or_else(|| PluginError::Install("установка не записалась".into()))?;
    Ok(store.describe(&stored))
}

fn spawn_hex_hidden(store: &PluginStore, id: &str) -> Result<()> {
    let exe = store
        .executable(id)
        .or_else(crate::dictation::hex::find_system_hex_executable)
        .ok_or(PluginError::NotInstalled)?;
    let args = [
        std::ffi::OsStr::new("app"),
        std::ffi::OsStr::new("--hidden"),
    ];
    native_apps::spawn_detached_with(&exe, &args, &[]).map_err(PluginError::Io)
}

pub async fn launch_hex(store: &PluginStore, id: &str) -> Result<()> {
    let support_dir = support_dir_for(store);
    let _ = crate::dictation::hex::ensure_parakeet_ultra_on_disk(&support_dir);
    if !cfg!(test) {
        crate::dictation::hex::ensure_hex_parakeet_ultra_enabled();
    }
    crate::dictation::hex::sync_shared_models_in(&store.data_dir, &support_dir);

    if crate::dictation::hex::open_settings(&support_dir, &store.data_dir, "settings")
        .await
        .is_ok()
    {
        return Ok(());
    }

    let exe = store
        .executable(id)
        .or_else(crate::dictation::hex::find_system_hex_executable)
        .ok_or(PluginError::NotInstalled)?;
    let _ = Value::Null;
    native_apps::spawn_detached_with(&exe, &[], &[]).map_err(PluginError::Io)
}

pub async fn ensure_running_silent(store: &PluginStore, id: &str) -> Result<()> {
    let support_dir = support_dir_for(store);
    let _ = crate::dictation::hex::ensure_parakeet_ultra_on_disk(&support_dir);
    crate::dictation::hex::sync_shared_models_in(&store.data_dir, &support_dir);

    let enabled = crate::dictation::config::load_from(
        &store.data_dir.join(crate::dictation::CONFIG_FILENAME),
    )
    .launch_on_login;
    if !enabled {
        tracing::debug!(
            target: "plugins",
            id,
            "skipping silent Hex launch because launch_on_login is disabled"
        );
        return Ok(());
    }

    let status =
        crate::dictation::hex::probe_status_with_data_dir(&support_dir, Some(&store.data_dir), "")
            .await;
    if status.running {
        return Ok(());
    }
    spawn_hex_hidden(store, id)
}

pub async fn remove_hex(store: &PluginStore, id: &str) -> Result<()> {
    let support_dir = support_dir_for(store);
    crate::dictation::hex::quit_hex(&support_dir).await;
    store.apps.uninstall(id).map_err(|error| match error {
        native_apps::NativeAppError::Running => PluginError::Running,
        other => PluginError::Install(other.to_string()),
    })
}
