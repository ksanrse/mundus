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
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "settings-get",
            "key": "show_dock_icon",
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
        .find(|item| item.get("key").and_then(Value::as_str) == Some("show_dock_icon"))
        .or_else(|| items.first())?;
    entry.get("value").and_then(Value::as_bool)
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
    let live_client = match read_discovery(support_dir) {
        Ok(record) => {
            let client = build_client();
            if super::verify_health(&client, &record).await.is_ok() {
                Some((client, record))
            } else {
                None
            }
        }
        Err(_) => None,
    };
    if let Some((client, record)) = live_client {
        set_show_dock_icon_live(&client, &record, enabled).await?;
    } else {
        set_show_dock_icon_on_disk(support_dir, enabled)?;
    }
    Ok(super::probe_status_with_data_dir(support_dir, Some(data_dir), mundus_hotkey).await)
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    async fn read_http_req(stream: &mut tokio::net::TcpStream) -> (String, Value) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let header_end = loop {
            let n = stream.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP request");
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]);
        let target = head.lines().next().unwrap_or("").to_owned();
        let content_len = head
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_len {
            let n = stream.read(&mut tmp).await.unwrap();
            assert!(n > 0, "unexpected EOF reading HTTP body");
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = serde_json::from_slice(&buf[header_end..header_end + content_len])
            .unwrap_or(Value::Null);
        (target, body)
    }

    async fn write_json_resp(stream: &mut tokio::net::TcpStream, body: Value) {
        let payload = body.to_string();
        let resp = format!(
            concat!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n",
                "Connection: close\r\nContent-Length: {}\r\n\r\n{}"
            ),
            payload.len(),
            payload
        );
        stream.write_all(resp.as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn set_show_dock_icon_live_keeps_old_disk_value_and_offline_writes_disk() {
        let tmp = TempDir::new().unwrap();
        let offline_support = tmp.path().join("offline-hex");
        let offline_data = tmp.path().join("offline-data");
        let offline_status = set_show_dock_icon(&offline_support, &offline_data, "", true)
            .await
            .unwrap();
        assert!(offline_status.show_dock_icon);
        assert_eq!(read_show_dock_icon_from_disk(&offline_support), Some(true));

        let support = tmp.path().join("live-hex");
        let data = tmp.path().join("live-data");
        set_show_dock_icon_on_disk(&support, false).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        super::super::write_discovery_for_endpoint(&support, &format!("http://{addr}"));

        let seen = Arc::new(Mutex::new(None::<(Option<bool>, Value)>));
        let seen_srv = Arc::clone(&seen);
        let support_srv = support.clone();
        let server = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (target, req) = read_http_req(&mut stream).await;
                let resp = if target.starts_with("GET /health ") {
                    json!({"apiVersion": "2"})
                } else if target.starts_with("GET /models ") {
                    json!({"models": []})
                } else if req.get("command").and_then(Value::as_str) == Some("settings-set") {
                    let disk_at_arrival = read_show_dock_icon_from_disk(&support_srv);
                    *seen_srv.lock().unwrap() = Some((disk_at_arrival, req));
                    json!({"version": 4, "status": "done", "changed": true})
                } else {
                    json!({
                        "version": 4,
                        "status": "settings",
                        "settings": [{"key": "show_dock_icon", "value": true}],
                    })
                };
                write_json_resp(&mut stream, resp).await;
            }
        });

        let live_status = set_show_dock_icon(&support, &data, "", true).await.unwrap();
        assert!(live_status.show_dock_icon);
        let (disk_at_arrival, sent) = seen.lock().unwrap().take().unwrap();
        assert_eq!(disk_at_arrival, Some(false));
        assert_eq!(sent["key"], json!("show_dock_icon"));
        assert_eq!(sent["value"], json!("true"));
        server.abort();
    }
}
