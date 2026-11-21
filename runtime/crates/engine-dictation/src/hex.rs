use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;

#[path = "hex/hotkey.rs"]
mod hotkey;
pub use hotkey::{
    check_hotkey_conflict, hotkeys_match, normalize_hotkey, probe_status, read_hex_hotkey,
};

pub const EXPECTED_API_VERSION: &str = "2";
pub const DISCOVERY_FILENAME: &str = "local-api.json";
pub const SETTINGS_FILENAME: &str = "settings.json";

pub const ERR_INSTALL_HEX: &str = "Установи Hex";
pub const ERR_UPDATE_HEX: &str = "Обнови Hex";
pub const ERR_SELECT_MODEL: &str = "Выбери модель в Hex";
pub const ERR_HOTKEY_CONFLICT: &str = "Хоткей совпадает с Hex — смени клавишу в Hex или в Mundus";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryRecord {
    pub port: u16,
    pub token: String,
    pub api_version: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HexStatus {
    pub state: String,
    pub installed: bool,
    pub running: bool,
    pub compatible: bool,
    pub version: Option<String>,
    pub api_version: Option<String>,
    pub model: Option<String>,
    pub hotkey_conflict: bool,
    pub hex_hotkey: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug)]
pub struct ActiveHexDictation {
    pub id: u64,
    pub owner_token: String,
    pub port: u16,
    pub token: String,
    pub stop_heartbeat: Option<oneshot::Sender<()>>,
}

impl ActiveHexDictation {
    pub fn stop(&mut self) {
        if let Some(tx) = self.stop_heartbeat.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for ActiveHexDictation {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationTranscript {
    pub transcript: String,
    pub duration_ms: u64,
}

pub fn default_support_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("HEX_APPLICATION_SUPPORT_DIR") {
        let trimmed = dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    platform_support_dir()
}

pub fn platform_support_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join("Library").join("Application Support").join("hex")
    }
    #[cfg(windows)]
    {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("hex")
    }
    #[cfg(all(not(target_os = "macos"), not(windows)))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join("hex");
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join(".local").join("share").join("hex")
    }
}

pub fn write_discovery_for_endpoint(support_dir: &Path, endpoint: &str) {
    let Some(port) = parse_endpoint_port(endpoint) else {
        return;
    };
    let _ = std::fs::create_dir_all(support_dir);
    let record = DiscoveryRecord {
        port,
        token: format!("hex_{}", "0".repeat(64)),
        api_version: EXPECTED_API_VERSION.to_string(),
        pid: std::process::id(),
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&record) {
        let _ = std::fs::write(support_dir.join(DISCOVERY_FILENAME), bytes);
    }
}

fn parse_endpoint_port(endpoint: &str) -> Option<u16> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let host_port = without_scheme.split('/').next()?;
    let (_, port_str) = host_port.rsplit_once(':')?;
    port_str.parse::<u16>().ok().filter(|p| *p > 0)
}

pub fn read_discovery(support_dir: &Path) -> Result<DiscoveryRecord, String> {
    let path = support_dir.join(DISCOVERY_FILENAME);
    let bytes = std::fs::read(&path).map_err(|_| ERR_INSTALL_HEX.to_string())?;
    let record: DiscoveryRecord =
        serde_json::from_slice(&bytes).map_err(|_| ERR_INSTALL_HEX.to_string())?;
    if record.port == 0 || record.pid == 0 || record.token.trim().is_empty() {
        return Err(ERR_INSTALL_HEX.to_string());
    }
    if record.api_version != EXPECTED_API_VERSION {
        return Err(ERR_UPDATE_HEX.to_string());
    }
    Ok(record)
}

pub(crate) fn build_client() -> reqwest::Client {
    engine_base::http::client_builder()
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
        .unwrap_or_else(|_| engine_base::http::client())
}

fn base_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

fn map_hex_http_error(status: reqwest::StatusCode, body: &Value) -> String {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return ERR_INSTALL_HEX.to_string();
    }
    let code = body
        .get("code")
        .or_else(|| body.pointer("/error/code"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if status == reqwest::StatusCode::SERVICE_UNAVAILABLE
        || status == reqwest::StatusCode::CONFLICT
        || matches!(
            code,
            "model-not-loaded"
                | "model-not-ready"
                | "unknown-model"
                | "unsupported-model"
                | "no-model"
        )
    {
        return ERR_SELECT_MODEL.to_string();
    }
    if let Some(msg) = body
        .get("message")
        .or_else(|| body.get("error"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return msg.to_string();
    }
    ERR_INSTALL_HEX.to_string()
}

pub(super) async fn verify_health(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Result<(Option<String>, String), String> {
    let url = format!("{}/health", base_url(record.port));
    let resp = client
        .get(&url)
        .bearer_auth(&record.token)
        .send()
        .await
        .map_err(|_| ERR_INSTALL_HEX.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok((None, record.api_version.clone()));
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(ERR_INSTALL_HEX.to_string());
    }
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(map_hex_http_error(status, &body));
    }
    let api_version = body
        .get("apiVersion")
        .and_then(Value::as_str)
        .unwrap_or(&record.api_version)
        .to_string();
    if api_version != EXPECTED_API_VERSION {
        return Err(ERR_UPDATE_HEX.to_string());
    }
    let version = body
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok((version, api_version))
}

pub async fn resolve_active_model(
    client: &reqwest::Client,
    support_dir: &Path,
    record: &DiscoveryRecord,
) -> Result<String, String> {
    let configured = hotkey::read_configured_model(client, support_dir, record).await;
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
    let models = body
        .get("models")
        .and_then(Value::as_array)
        .or_else(|| body.as_array())
        .cloned()
        .unwrap_or_default();
    let is_installed = |m: &Value| {
        m.get("installed")
            .and_then(Value::as_bool)
            .or_else(|| m.get("downloaded").and_then(Value::as_bool))
            .unwrap_or(false)
    };
    let is_verified = |m: &Value| m.get("verified").and_then(Value::as_bool).unwrap_or(true);
    let model_id = |m: &Value| {
        m.get("id")
            .or_else(|| m.get("model"))
            .or_else(|| m.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if let Some(ref cfg_model) = configured {
        if models
            .iter()
            .any(|m| is_installed(m) && model_id(m).as_deref() == Some(cfg_model.as_str()))
        {
            return Ok(cfg_model.clone());
        }
    }
    if let Some(selected) = models.iter().find(|m| {
        is_installed(m)
            && (m.get("selected").and_then(Value::as_bool) == Some(true)
                || m.get("active").and_then(Value::as_bool) == Some(true))
    }) {
        if let Some(id) = model_id(selected) {
            return Ok(id);
        }
    }
    if let Some(first_verified) = models.iter().find(|m| is_installed(m) && is_verified(m)) {
        if let Some(id) = model_id(first_verified) {
            return Ok(id);
        }
    }
    if let Some(first_installed) = models.iter().find(|m| is_installed(m)) {
        if let Some(id) = model_id(first_installed) {
            return Ok(id);
        }
    }
    Err(ERR_SELECT_MODEL.to_string())
}

pub async fn start_dictation(
    support_dir: &Path,
    mundus_hotkey: &str,
) -> Result<ActiveHexDictation, String> {
    let record = read_discovery(support_dir)?;
    let client = build_client();
    let _ = verify_health(&client, &record).await?;
    check_hotkey_conflict(&client, support_dir, Some(&record), mundus_hotkey).await?;

    let url = format!("{}/dictations", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "source": "mundus",
            "partials": false,
        }))
        .send()
        .await
        .map_err(|_| ERR_INSTALL_HEX.to_string())?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(map_hex_http_error(status, &body));
    }
    let id = body
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| ERR_INSTALL_HEX.to_string())?;
    let owner_token = body
        .get("ownerToken")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ERR_INSTALL_HEX.to_string())?
        .to_owned();

    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
    let hb_client = client.clone();
    let hb_port = record.port;
    let hb_token = record.token.clone();
    let hb_owner = owner_token.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        interval.tick().await;
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                _ = interval.tick() => {
                    let hb_url = format!("{}/dictations/{id}/heartbeat", base_url(hb_port));
                    let _ = hb_client
                        .post(&hb_url)
                        .bearer_auth(&hb_token)
                        .header("X-Hex-Dictation-Token", &hb_owner)
                        .send()
                        .await;
                }
            }
        }
    });

    Ok(ActiveHexDictation {
        id,
        owner_token,
        port: record.port,
        token: record.token,
        stop_heartbeat: Some(stop_tx),
    })
}

pub async fn finish_dictation(
    mut session: ActiveHexDictation,
) -> Result<DictationTranscript, String> {
    session.stop();
    let client = build_client();
    let url = format!(
        "{}/dictations/{}/finish",
        base_url(session.port),
        session.id
    );
    let resp = client
        .post(&url)
        .bearer_auth(&session.token)
        .header("X-Hex-Dictation-Token", &session.owner_token)
        .send()
        .await
        .map_err(|_| ERR_INSTALL_HEX.to_string())?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(map_hex_http_error(status, &body));
    }
    let transcript = body
        .get("processed")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| body.get("transcript").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let duration_ms = body.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
    Ok(DictationTranscript {
        transcript,
        duration_ms,
    })
}

pub async fn cancel_dictation(mut session: ActiveHexDictation) -> Result<(), String> {
    session.stop();
    let client = build_client();
    let url = format!(
        "{}/dictations/{}/cancel",
        base_url(session.port),
        session.id
    );
    let _ = client
        .post(&url)
        .bearer_auth(&session.token)
        .header("X-Hex-Dictation-Token", &session.owner_token)
        .send()
        .await;
    Ok(())
}

pub async fn transcribe_wav(
    support_dir: &Path,
    wav_bytes: Vec<u8>,
    language_override: Option<&str>,
) -> Result<DictationTranscript, String> {
    let record = read_discovery(support_dir)?;
    let client = build_client();
    let _ = verify_health(&client, &record).await?;
    let model = resolve_active_model(&client, support_dir, &record).await?;
    let mut url = reqwest::Url::parse(&format!("{}/transcriptions", base_url(record.port)))
        .map_err(|_| ERR_INSTALL_HEX.to_string())?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("model", &model);
        if let Some(lang) = language_override
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "auto")
        {
            query.append_pair("language", lang);
        }
    }
    let resp = client
        .post(url)
        .bearer_auth(&record.token)
        .header(reqwest::header::CONTENT_TYPE, "audio/wav")
        .body(wav_bytes)
        .send()
        .await
        .map_err(|_| ERR_INSTALL_HEX.to_string())?;
    let status = resp.status();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(map_hex_http_error(status, &body));
    }
    let transcript = body
        .get("processed")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| body.get("transcript").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    let duration_ms = body.get("durationMs").and_then(Value::as_u64).unwrap_or(0);
    Ok(DictationTranscript {
        transcript,
        duration_ms,
    })
}
