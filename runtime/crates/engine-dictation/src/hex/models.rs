use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::hotkey::{
    hotkeys_match, read_configured_model, read_hex_hotkey, read_hex_hotkey_from_disk,
};
use super::install::{find_installed_hex_executable, spawn_hex_detached};
use super::sync::{
    ensure_parakeet_ultra_live, ensure_parakeet_ultra_on_disk, persist_selected_model_on_disk,
    sync_shared_models_in,
};
use super::{
    base_url, build_client, map_hex_http_error, read_discovery, verify_health, DiscoveryRecord,
    HexStatus, DISCOVERY_FILENAME, ERR_HOTKEY_CONFLICT, ERR_INSTALL_HEX, ERR_SELECT_MODEL,
    ERR_UPDATE_HEX, SETTINGS_FILENAME,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HexModelEntry {
    pub id: String,
    pub name: String,
    pub installed: bool,
    pub verified: bool,
    pub selected: bool,
    pub download_bytes: Option<u64>,
}

fn long_client() -> reqwest::Client {
    engine_base::http::client_builder()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(5))
        .no_proxy()
        .build()
        .unwrap_or_else(|_| build_client())
}

fn parse_raw_models(body: &Value) -> Vec<Value> {
    body.get("models")
        .and_then(Value::as_array)
        .or_else(|| body.as_array())
        .cloned()
        .unwrap_or_default()
}

fn model_id_of(m: &Value) -> Option<String> {
    m.get("id")
        .or_else(|| m.get("model"))
        .or_else(|| m.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn model_name_of(m: &Value, id: &str) -> String {
    let raw = m
        .get("name")
        .or_else(|| m.get("displayName"))
        .or_else(|| m.get("display_name"))
        .or_else(|| m.get("label"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if id == "parakeet_ultra" && raw.is_none_or(|n| n == id || n == "parakeet-ultra") {
        return "Parakeet Ultra".to_owned();
    }
    raw.unwrap_or(id).to_owned()
}

fn is_installed(m: &Value) -> bool {
    m.get("installed")
        .and_then(Value::as_bool)
        .or_else(|| m.get("downloaded").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn is_verified(m: &Value, installed: bool) -> bool {
    m.get("verified")
        .and_then(Value::as_bool)
        .unwrap_or(installed)
}

fn download_bytes_of(m: &Value) -> Option<u64> {
    m.get("downloadBytes")
        .or_else(|| m.get("download_bytes"))
        .or_else(|| m.get("sizeBytes"))
        .or_else(|| m.get("size_bytes"))
        .or_else(|| m.get("bytes"))
        .and_then(Value::as_u64)
}

pub(crate) fn pick_active_model(models: &[Value], configured: Option<&str>) -> Option<String> {
    if let Some(cfg_model) = configured {
        if models
            .iter()
            .any(|m| is_installed(m) && model_id_of(m).as_deref() == Some(cfg_model))
        {
            return Some(cfg_model.to_owned());
        }
    }
    if let Some(selected) = models.iter().find(|m| {
        is_installed(m)
            && (m.get("selected").and_then(Value::as_bool) == Some(true)
                || m.get("active").and_then(Value::as_bool) == Some(true))
    }) {
        if let Some(id) = model_id_of(selected) {
            return Some(id);
        }
    }
    if let Some(first_verified) = models
        .iter()
        .find(|m| is_installed(m) && is_verified(m, true))
    {
        if let Some(id) = model_id_of(first_verified) {
            return Some(id);
        }
    }
    models
        .iter()
        .find(|m| is_installed(m))
        .and_then(model_id_of)
}

async fn get_models_raw(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Result<Vec<Value>, String> {
    let url = format!("{}/models", base_url(record.port));
    let resp = client
        .get(&url)
        .bearer_auth(&record.token)
        .send()
        .await
        .map_err(|_| ERR_INSTALL_HEX.to_string())?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(map_hex_http_error(status, &body));
    }
    Ok(parse_raw_models(&body))
}

fn build_model_entries(raw: &[Value], active: Option<&str>) -> Vec<HexModelEntry> {
    let mut entries: Vec<HexModelEntry> = raw
        .iter()
        .filter_map(|m| {
            let id = model_id_of(m)?;
            let installed = is_installed(m);
            let verified = is_verified(m, installed);
            let selected = active == Some(id.as_str());
            Some(HexModelEntry {
                name: model_name_of(m, &id),
                id,
                installed,
                verified,
                selected,
                download_bytes: download_bytes_of(m),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        (!a.selected)
            .cmp(&!b.selected)
            .then_with(|| (!a.installed).cmp(&!b.installed))
            .then_with(|| (a.id != "parakeet_ultra").cmp(&(b.id != "parakeet_ultra")))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

pub async fn fetch_models_status(
    client: &reqwest::Client,
    support_dir: &Path,
    record: &DiscoveryRecord,
) -> (Option<String>, Vec<HexModelEntry>) {
    let configured = read_configured_model(client, support_dir, record).await;
    let Ok(raw) = get_models_raw(client, record).await else {
        return (None, Vec::new());
    };
    let active = pick_active_model(&raw, configured.as_deref());
    let entries = build_model_entries(&raw, active.as_deref());
    (active, entries)
}

pub async fn probe_status(support_dir: &Path, mundus_hotkey: &str) -> HexStatus {
    probe_status_with_data_dir(support_dir, None, mundus_hotkey).await
}

pub async fn probe_status_with_data_dir(
    support_dir: &Path,
    data_dir: Option<&Path>,
    mundus_hotkey: &str,
) -> HexStatus {
    let has_discovery = support_dir.join(DISCOVERY_FILENAME).is_file();
    let has_settings = support_dir.join(SETTINGS_FILENAME).is_file();
    let installed = has_discovery || has_settings;
    if installed {
        let _ = ensure_parakeet_ultra_on_disk(support_dir);
    }
    if let Some(dir) = data_dir {
        if installed || dir.join("models/dictation").is_dir() || support_dir.join("models").is_dir()
        {
            sync_shared_models_in(dir, support_dir);
        }
    }
    let hex_hotkey_fallback = read_hex_hotkey_from_disk(support_dir);

    let record = match read_discovery(support_dir) {
        Ok(r) => r,
        Err(err) => {
            if err == ERR_UPDATE_HEX {
                let raw_api = std::fs::read_to_string(support_dir.join(DISCOVERY_FILENAME))
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .and_then(|v| {
                        v.get("apiVersion")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    });
                return incompatible_status(raw_api, Some(hex_hotkey_fallback));
            }
            let state = if installed {
                "not_running"
            } else {
                "not_installed"
            };
            return offline_status(state, installed, installed.then_some(hex_hotkey_fallback));
        }
    };

    let client = build_client();
    let (version, api_version) = match verify_health(&client, &record).await {
        Ok(res) => res,
        Err(err) => {
            if err == ERR_UPDATE_HEX {
                return incompatible_status(Some(record.api_version), Some(hex_hotkey_fallback));
            }
            return offline_status("not_running", true, Some(hex_hotkey_fallback));
        }
    };

    let (mut model, mut models) = fetch_models_status(&client, support_dir, &record).await;
    if !models.is_empty() && !models.iter().any(|m| m.id == "parakeet_ultra") {
        if ensure_parakeet_ultra_live(&client, &record).await.is_ok() {
            (model, models) = fetch_models_status(&client, support_dir, &record).await;
        }
    }

    let hex_hotkey = read_hex_hotkey(&client, support_dir, Some(&record)).await;
    let hotkey_conflict = hotkeys_match(mundus_hotkey, &hex_hotkey);

    let (state, error) = if hotkey_conflict {
        ("hotkey_conflict", Some(ERR_HOTKEY_CONFLICT.to_owned()))
    } else if model.is_none() {
        ("model_not_ready", Some(ERR_SELECT_MODEL.to_owned()))
    } else {
        ("ready", None)
    };

    HexStatus {
        state: state.into(),
        installed: true,
        running: true,
        compatible: true,
        version,
        api_version: Some(api_version),
        model,
        models,
        hotkey_conflict,
        hex_hotkey: Some(hex_hotkey),
        error,
    }
}

fn incompatible_status(api_version: Option<String>, hex_hotkey: Option<String>) -> HexStatus {
    HexStatus {
        state: "incompatible".into(),
        installed: true,
        running: true,
        compatible: false,
        version: None,
        api_version,
        model: None,
        models: Vec::new(),
        hotkey_conflict: false,
        hex_hotkey,
        error: Some(ERR_UPDATE_HEX.into()),
    }
}

fn offline_status(state: &str, installed: bool, hex_hotkey: Option<String>) -> HexStatus {
    HexStatus {
        state: state.into(),
        installed,
        running: false,
        compatible: false,
        version: None,
        api_version: None,
        model: None,
        models: Vec::new(),
        hotkey_conflict: false,
        hex_hotkey,
        error: Some(ERR_INSTALL_HEX.into()),
    }
}

pub async fn select_model(
    support_dir: &Path,
    data_dir: &Path,
    mundus_hotkey: &str,
    model_id: &str,
) -> Result<HexStatus, String> {
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return Err("missing model id".to_owned());
    }
    ensure_parakeet_ultra_on_disk(support_dir)?;
    sync_shared_models_in(data_dir, support_dir);

    if let Ok(record) = read_discovery(support_dir) {
        let client = build_client();
        if verify_health(&client, &record).await.is_ok() {
            if model_id == "parakeet_ultra" {
                let _ = ensure_parakeet_ultra_live(&client, &record).await;
            }
            let raw = get_models_raw(&client, &record).await.unwrap_or_default();
            let already_installed = raw
                .iter()
                .any(|m| model_id_of(m).as_deref() == Some(model_id) && is_installed(m));
            if !already_installed {
                prepare_remote_model(&record, model_id).await?;
                sync_shared_models_in(data_dir, support_dir);
            }
            send_model_use(&client, &record, model_id).await?;
        }
    }
    persist_selected_model_on_disk(support_dir, model_id)?;
    Ok(probe_status_with_data_dir(support_dir, Some(data_dir), mundus_hotkey).await)
}

async fn prepare_remote_model(record: &DiscoveryRecord, model_id: &str) -> Result<(), String> {
    let client = long_client();
    let prepare_url = format!("{}/models/{model_id}/prepare", base_url(record.port));
    let resp = client
        .post(&prepare_url)
        .bearer_auth(&record.token)
        .send()
        .await
        .map_err(|e| format!("Hex prepare failed: {e}"))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::METHOD_NOT_ALLOWED
    {
        let ctrl_url = format!("{}/control", base_url(record.port));
        let ctrl = client
            .post(&ctrl_url)
            .bearer_auth(&record.token)
            .json(&json!({
                "version": 4,
                "command": "model-install",
                "model": model_id,
            }))
            .send()
            .await
            .map_err(|e| format!("Hex model-install failed: {e}"))?;
        let ctrl_status = ctrl.status();
        let ctrl_body: Value = ctrl.json().await.unwrap_or(Value::Null);
        if !ctrl_status.is_success() {
            return Err(map_hex_http_error(ctrl_status, &ctrl_body));
        }
    } else if !status.is_success() {
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        return Err(map_hex_http_error(status, &body));
    }

    let check_client = build_client();
    for _ in 0..300 {
        if let Ok(raw) = get_models_raw(&check_client, record).await {
            if raw
                .iter()
                .any(|m| model_id_of(m).as_deref() == Some(model_id) && is_installed(m))
            {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(format!("timed out waiting for Hex model '{model_id}'"))
}

async fn send_model_use(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    model_id: &str,
) -> Result<(), String> {
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "model-use",
            "model": model_id,
        }))
        .send()
        .await
        .map_err(|e| format!("Hex model-use failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        return Err(map_hex_http_error(status, &body));
    }
    Ok(())
}

pub async fn open_settings(
    support_dir: &Path,
    data_dir: &Path,
    pane: &str,
) -> Result<Value, String> {
    let pane = if pane == "models" {
        "models"
    } else {
        "settings"
    };
    let _ = ensure_parakeet_ultra_on_disk(support_dir);
    sync_shared_models_in(data_dir, support_dir);

    if let Ok(record) = read_discovery(support_dir) {
        let client = build_client();
        if verify_health(&client, &record).await.is_ok() {
            let url = format!("{}/control", base_url(record.port));
            let resp = client
                .post(&url)
                .bearer_auth(&record.token)
                .json(&json!({
                    "version": 4,
                    "command": "window-show",
                    "pane": pane,
                }))
                .send()
                .await
                .map_err(|e| format!("Hex window-show failed: {e}"))?;
            let status = resp.status();
            if !status.is_success() {
                let body: Value = resp.json().await.unwrap_or(Value::Null);
                return Err(map_hex_http_error(status, &body));
            }
            return Ok(json!({ "opened": true, "pane": pane }));
        }
    }

    let Some(exe) = find_installed_hex_executable(data_dir) else {
        return Err(ERR_INSTALL_HEX.to_owned());
    };
    spawn_hex_detached(&exe).map_err(|e| format!("failed to launch Hex: {e}"))?;
    Ok(json!({ "launched": true, "pane": pane }))
}

pub async fn resolve_active_model(
    client: &reqwest::Client,
    support_dir: &Path,
    record: &DiscoveryRecord,
) -> Result<String, String> {
    let configured = read_configured_model(client, support_dir, record).await;
    let raw = get_models_raw(client, record).await?;
    pick_active_model(&raw, configured.as_deref()).ok_or_else(|| ERR_SELECT_MODEL.to_string())
}
