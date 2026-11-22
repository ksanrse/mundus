use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::settings_sync::*;
use super::{write_discovery_for_endpoint, SETTINGS_FILENAME};
use crate::config::{self, DictationConfig, InjectMode, TriggerMode};
use crate::host::{handle_dictation_op, DictationHost};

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
    let body =
        serde_json::from_slice(&buf[header_end..header_end + content_len]).unwrap_or(Value::Null);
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
    write_discovery_for_endpoint(&support, &format!("http://{addr}"));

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

#[tokio::test]
async fn set_show_menu_bar_icon_inverts_hide_menu_bar_icon_live_and_offline() {
    let tmp = TempDir::new().unwrap();
    let offline_support = tmp.path().join("offline-hex");
    let offline_data = tmp.path().join("offline-data");

    let on_status = set_show_menu_bar_icon(&offline_support, &offline_data, "", true)
        .await
        .unwrap();
    assert!(on_status.show_menu_bar_icon);
    assert_eq!(
        read_show_menu_bar_icon_from_disk(&offline_support),
        Some(true)
    );
    let disk: Value = serde_json::from_str(
        &std::fs::read_to_string(offline_support.join(SETTINGS_FILENAME)).unwrap(),
    )
    .unwrap();
    assert_eq!(disk["labs"]["hide_menu_bar_icon"], json!(false));

    let off_status = set_show_menu_bar_icon(&offline_support, &offline_data, "", false)
        .await
        .unwrap();
    assert!(!off_status.show_menu_bar_icon);
    let disk_off: Value = serde_json::from_str(
        &std::fs::read_to_string(offline_support.join(SETTINGS_FILENAME)).unwrap(),
    )
    .unwrap();
    assert_eq!(disk_off["labs"]["hide_menu_bar_icon"], json!(true));

    let support = tmp.path().join("live-hex");
    let data = tmp.path().join("live-data");
    set_show_menu_bar_icon_on_disk(&support, false).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    write_discovery_for_endpoint(&support, &format!("http://{addr}"));

    let live_hidden = Arc::new(Mutex::new(true));
    let seen = Arc::new(Mutex::new(Vec::<(Option<bool>, Value)>::new()));
    let hidden_srv = Arc::clone(&live_hidden);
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
                let disk_at_arrival = read_show_menu_bar_icon_from_disk(&support_srv);
                if req.get("key").and_then(Value::as_str) == Some("labs.hide_menu_bar_icon") {
                    let val = req.get("value").and_then(Value::as_str) == Some("true");
                    *hidden_srv.lock().unwrap() = val;
                }
                seen_srv.lock().unwrap().push((disk_at_arrival, req));
                json!({"version": 4, "status": "done", "changed": true})
            } else if req.get("key").and_then(Value::as_str) == Some("labs.hide_menu_bar_icon") {
                let hidden = *hidden_srv.lock().unwrap();
                json!({
                    "version": 4,
                    "status": "settings",
                    "settings": [{"key": "labs.hide_menu_bar_icon", "value": hidden}],
                })
            } else {
                json!({"version": 4, "status": "settings", "settings": []})
            };
            write_json_resp(&mut stream, resp).await;
        }
    });

    let host = DictationHost::new_for_test(
        data.clone(),
        format!("http://{addr}"),
        DictationConfig {
            hotkey: "Ctrl+Shift+;".into(),
            trigger_mode: TriggerMode::Toggle,
            inject_mode: InjectMode::ClipboardOnly,
            microphone_device_id: None,
            duck_audio_during_recording: false,
            launch_on_login: true,
            show_dock_icon: false,
            show_menu_bar_icon: false,
        },
    );

    let enable_resp = handle_dictation_op(
        "hex_set_show_menu_bar_icon",
        json!({"enabled": true}),
        &host,
    )
    .await;
    assert!(enable_resp.ok, "unexpected error: {:?}", enable_resp.error);
    assert_eq!(enable_resp.data["showMenuBarIcon"], true);
    assert!(config::load_from(&data.join(config::CONFIG_FILENAME)).show_menu_bar_icon);

    let disable_resp = handle_dictation_op(
        "hex_set_show_menu_bar_icon",
        json!({"enabled": false}),
        &host,
    )
    .await;
    assert!(
        disable_resp.ok,
        "unexpected error: {:?}",
        disable_resp.error
    );
    assert_eq!(disable_resp.data["showMenuBarIcon"], false);
    assert!(!config::load_from(&data.join(config::CONFIG_FILENAME)).show_menu_bar_icon);

    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, Some(false));
    assert_eq!(calls[0].1["key"], json!("labs.hide_menu_bar_icon"));
    assert_eq!(calls[0].1["value"], json!("false"));
    assert_eq!(calls[1].0, Some(false));
    assert_eq!(calls[1].1["key"], json!("labs.hide_menu_bar_icon"));
    assert_eq!(calls[1].1["value"], json!("true"));
    server.abort();
}
