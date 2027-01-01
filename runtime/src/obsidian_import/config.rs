//! Reading Obsidian's own vault configuration and discovering local vaults.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::types::{DiscoveredVault, ObsidianVaultConfig};

/// Reads Obsidian's global `obsidian.json` on this computer to list known vaults.
pub fn discover_local_vaults() -> Vec<DiscoveredVault> {
    let mut results = Vec::new();
    for config_path in obsidian_config_candidates() {
        let Ok(bytes) = std::fs::read(&config_path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let Some(vaults) = value.get("vaults").and_then(Value::as_object) else {
            continue;
        };
        for entry in vaults.values() {
            let Some(path_str) = entry.get("path").and_then(Value::as_str) else {
                continue;
            };
            let path = PathBuf::from(path_str);
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path_str)
                .to_owned();
            let exists = path.is_dir();
            if !results.iter().any(|v: &DiscoveredVault| v.path == path_str) {
                results.push(DiscoveredVault {
                    path: path_str.to_owned(),
                    name,
                    exists,
                });
            }
        }
    }
    results.sort_by(|a, b| b.exists.cmp(&a.exists).then(a.name.cmp(&b.name)));
    results
}

fn obsidian_config_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        paths.push(
            home.join("Library")
                .join("Application Support")
                .join("obsidian")
                .join("obsidian.json"),
        );
        paths.push(home.join(".config").join("obsidian").join("obsidian.json"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
        paths.push(appdata.join("obsidian").join("obsidian.json"));
    }
    paths
}

/// Reads `.obsidian/` settings inside a vault: Daily Notes, Periodic Notes,
/// Templates, and Templater. Missing or malformed files are silently ignored.
pub fn read_vault_config(vault_root: &Path) -> ObsidianVaultConfig {
    let mut cfg = ObsidianVaultConfig::default();
    let obs = vault_root.join(".obsidian");

    // 1. Core Daily Notes plugin: `.obsidian/daily-notes.json`
    if let Some(daily) = read_json(&obs.join("daily-notes.json")) {
        cfg.daily_folder = non_empty_folder(daily.get("folder").and_then(Value::as_str));
        cfg.daily_format = non_empty_str(daily.get("format").and_then(Value::as_str));
    }

    // 2. Community Periodic Notes plugin: `.obsidian/plugins/periodic-notes/data.json`
    if let Some(periodic) = read_json(&obs.join("plugins").join("periodic-notes").join("data.json"))
    {
        apply_periodic_entry(
            periodic.get("daily"),
            &mut cfg.daily_folder,
            &mut cfg.daily_format,
        );
        apply_periodic_entry(
            periodic.get("weekly"),
            &mut cfg.weekly_folder,
            &mut cfg.weekly_format,
        );
        apply_periodic_entry(
            periodic.get("monthly"),
            &mut cfg.monthly_folder,
            &mut cfg.monthly_format,
        );
        apply_periodic_entry(
            periodic.get("quarterly"),
            &mut cfg.quarterly_folder,
            &mut cfg.quarterly_format,
        );
        apply_periodic_entry(
            periodic.get("yearly"),
            &mut cfg.yearly_folder,
            &mut cfg.yearly_format,
        );
    }

    // 3. Core Templates plugin: `.obsidian/templates.json`
    if let Some(tpl) = read_json(&obs.join("templates.json")) {
        if let Some(folder) = non_empty_folder(tpl.get("folder").and_then(Value::as_str)) {
            push_unique(&mut cfg.template_folders, folder);
        }
    }

    // 4. Community Templater plugin: `.obsidian/plugins/templater-obsidian/data.json`
    if let Some(tpl) = read_json(
        &obs.join("plugins")
            .join("templater-obsidian")
            .join("data.json"),
    ) {
        if let Some(folder) = non_empty_folder(tpl.get("templates_folder").and_then(Value::as_str))
        {
            push_unique(&mut cfg.template_folders, folder);
        }
    }

    cfg
}

fn apply_periodic_entry(
    entry: Option<&Value>,
    folder_slot: &mut Option<String>,
    format_slot: &mut Option<String>,
) {
    let Some(entry) = entry else {
        return;
    };
    let enabled = entry
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !enabled {
        return;
    }
    if let Some(folder) = non_empty_folder(entry.get("folder").and_then(Value::as_str)) {
        *folder_slot = Some(folder);
    }
    if let Some(format) = non_empty_str(entry.get("format").and_then(Value::as_str)) {
        *format_slot = Some(format);
    }
}

fn read_json(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn non_empty_str(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

pub fn normalize_rel_folder(raw: &str) -> String {
    raw.trim().replace('\\', "/").trim_matches('/').to_owned()
}

fn non_empty_folder(value: Option<&str>) -> Option<String> {
    value.map(normalize_rel_folder).filter(|s| !s.is_empty())
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(&item))
    {
        list.push(item);
    }
}
