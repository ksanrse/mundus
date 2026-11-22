use std::fs;
use std::path::Path;

use serde_json::{json, Map, Value};

use super::{
    base_url, build_client, default_support_dir, read_discovery, DiscoveryRecord, SETTINGS_FILENAME,
};

pub fn ensure_hex_parakeet_ultra_enabled() {
    let support_dir = default_support_dir();
    if let (Ok(record), Ok(handle)) = (
        read_discovery(&support_dir),
        tokio::runtime::Handle::try_current(),
    ) {
        handle.spawn(async move {
            let client = build_client();
            if ensure_parakeet_ultra_live(&client, &record).await.is_err() {
                let _ = ensure_parakeet_ultra_on_disk(&support_dir);
            }
        });
    } else {
        let _ = ensure_parakeet_ultra_on_disk(&support_dir);
    }
}

pub fn ensure_parakeet_ultra_on_disk(support_dir: &Path) -> Result<bool, String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    let already = root
        .get("labs")
        .and_then(Value::as_object)
        .and_then(|labs| labs.get("parakeet_ultra"))
        .and_then(Value::as_bool)
        == Some(true);
    if already {
        return Ok(false);
    }
    let labs = root
        .entry("labs".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !labs.is_object() {
        *labs = Value::Object(Map::new());
    }
    if let Some(labs_obj) = labs.as_object_mut() {
        labs_obj.insert("parakeet_ultra".to_owned(), Value::Bool(true));
    }
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex settings failed: {e}"))?;
    Ok(true)
}

pub(crate) async fn ensure_parakeet_ultra_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Result<(), String> {
    send_settings_set_live(client, record, "labs.parakeet_ultra", "true").await
}

pub(crate) fn parse_launch_at_login_reply(body: &Value) -> Option<bool> {
    if let Some(enabled) = body.get("enabled").and_then(Value::as_bool) {
        return Some(enabled);
    }
    let msg = body
        .get("message")
        .and_then(Value::as_str)?
        .to_ascii_lowercase();
    if msg.contains(" is on") || msg.contains(" already on") {
        Some(true)
    } else if msg.contains(" is off") || msg.contains(" already off") {
        Some(false)
    } else {
        None
    }
}

pub(crate) async fn read_launch_at_login_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Option<bool> {
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({ "version": 4, "command": "launch-at-login" }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    if body.get("status").and_then(Value::as_str) == Some("error") {
        return None;
    }
    parse_launch_at_login_reply(&body)
}

pub(crate) async fn set_launch_at_login_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    enabled: bool,
) -> Result<bool, String> {
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "launch-at-login",
            "enabled": enabled,
        }))
        .send()
        .await
        .map_err(|e| format!("Hex launch-at-login failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() || body.get("status").and_then(Value::as_str) == Some("error") {
        return Err(super::map_hex_http_error(status, &body));
    }
    Ok(parse_launch_at_login_reply(&body).unwrap_or(enabled))
}

pub async fn set_launch_on_login(
    support_dir: &Path,
    data_dir: &Path,
    mundus_hotkey: &str,
    enabled: bool,
) -> Result<super::HexStatus, String> {
    let not_running = || "Запусти Hex, чтобы изменить запуск при входе".to_owned();
    let record = read_discovery(support_dir).map_err(|_| not_running())?;
    let client = build_client();
    super::verify_health(&client, &record)
        .await
        .map_err(|_| not_running())?;
    set_launch_at_login_live(&client, &record, enabled).await?;
    Ok(super::probe_status_with_data_dir(support_dir, Some(data_dir), mundus_hotkey).await)
}

pub fn read_show_dock_icon_from_disk(support_dir: &Path) -> Option<bool> {
    let path = support_dir.join(SETTINGS_FILENAME);
    read_settings_object(&path)
        .get("show_dock_icon")
        .and_then(Value::as_bool)
}

pub fn set_show_dock_icon_on_disk(support_dir: &Path, enabled: bool) -> Result<(), String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    root.insert("show_dock_icon".to_owned(), Value::Bool(enabled));
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex show_dock_icon failed: {e}"))
}

pub(crate) async fn read_show_dock_icon_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Option<bool> {
    read_bool_setting_live(client, record, "show_dock_icon").await
}

pub(crate) async fn set_show_dock_icon_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    enabled: bool,
) -> Result<(), String> {
    let value = if enabled { "true" } else { "false" };
    send_settings_set_live(client, record, "show_dock_icon", value).await
}

pub async fn set_show_dock_icon(
    support_dir: &Path,
    data_dir: &Path,
    mundus_hotkey: &str,
    enabled: bool,
) -> Result<super::HexStatus, String> {
    if let Some((client, record)) = live_client_if_healthy(support_dir).await {
        set_show_dock_icon_live(&client, &record, enabled).await?;
    } else {
        set_show_dock_icon_on_disk(support_dir, enabled)?;
    }
    Ok(super::probe_status_with_data_dir(support_dir, Some(data_dir), mundus_hotkey).await)
}

pub fn read_show_menu_bar_icon_from_disk(support_dir: &Path) -> Option<bool> {
    let path = support_dir.join(SETTINGS_FILENAME);
    read_settings_object(&path)
        .get("labs")
        .and_then(Value::as_object)
        .and_then(|labs| labs.get("hide_menu_bar_icon"))
        .and_then(Value::as_bool)
        .map(|hidden| !hidden)
}

pub fn set_show_menu_bar_icon_on_disk(support_dir: &Path, enabled: bool) -> Result<(), String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    let labs = root
        .entry("labs".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !labs.is_object() {
        *labs = Value::Object(Map::new());
    }
    if let Some(labs_obj) = labs.as_object_mut() {
        labs_obj.insert("hide_menu_bar_icon".to_owned(), Value::Bool(!enabled));
    }
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex labs.hide_menu_bar_icon failed: {e}"))
}

pub(crate) async fn read_show_menu_bar_icon_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Option<bool> {
    read_bool_setting_live(client, record, "labs.hide_menu_bar_icon")
        .await
        .map(|hidden| !hidden)
}

pub(crate) async fn set_show_menu_bar_icon_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    enabled: bool,
) -> Result<(), String> {
    let value = if enabled { "false" } else { "true" };
    send_settings_set_live(client, record, "labs.hide_menu_bar_icon", value).await
}

pub async fn set_show_menu_bar_icon(
    support_dir: &Path,
    data_dir: &Path,
    mundus_hotkey: &str,
    enabled: bool,
) -> Result<super::HexStatus, String> {
    if let Some((client, record)) = live_client_if_healthy(support_dir).await {
        set_show_menu_bar_icon_live(&client, &record, enabled).await?;
    } else {
        set_show_menu_bar_icon_on_disk(support_dir, enabled)?;
    }
    Ok(super::probe_status_with_data_dir(support_dir, Some(data_dir), mundus_hotkey).await)
}

async fn live_client_if_healthy(support_dir: &Path) -> Option<(reqwest::Client, DiscoveryRecord)> {
    let record = read_discovery(support_dir).ok()?;
    let client = build_client();
    super::verify_health(&client, &record)
        .await
        .ok()
        .map(|_| (client, record))
}

async fn read_bool_setting_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    key: &str,
) -> Option<bool> {
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "settings-get",
            "key": key,
        }))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    if body.get("status").and_then(Value::as_str) == Some("error") {
        return None;
    }
    let items = body.get("settings").and_then(Value::as_array)?;
    let entry = items
        .iter()
        .find(|item| item.get("key").and_then(Value::as_str) == Some(key))
        .or_else(|| items.first())?;
    entry.get("value").and_then(Value::as_bool)
}

async fn send_settings_set_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "settings-set",
            "key": key,
            "value": value,
        }))
        .send()
        .await
        .map_err(|e| format!("Hex settings-set failed: {e}"))?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() || body.get("status").and_then(Value::as_str) == Some("error") {
        return Err(super::map_hex_http_error(status, &body));
    }
    Ok(())
}

pub fn persist_selected_model_on_disk(support_dir: &Path, model_id: &str) -> Result<(), String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    let transcription = root
        .entry("transcription".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !transcription.is_object() {
        *transcription = Value::Object(Map::new());
    }
    if let Some(obj) = transcription.as_object_mut() {
        obj.insert("model".to_owned(), Value::String(model_id.to_owned()));
    }
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex model setting failed: {e}"))
}

fn read_settings_object(path: &Path) -> Map<String, Value> {
    let Ok(bytes) = fs::read(path) else {
        return Map::new();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}
