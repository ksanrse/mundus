//! Native OAuth login flow for connectors (Huawei Health).
//!
//! On macOS, opens a lightweight native `WKWebView` window (via `/usr/bin/swift`
//! or a bundled `oauth-webview` helper) that loads the provider's authorize URL
//! and intercepts `hms://redirect_url?...` automatically without OS scheme
//! registration or copy-paste. On platforms without a native webview helper,
//! falls back to opening the system browser and accepting the pasted callback URL.
//!
//! Tokens never touch the UI: the callback URL goes directly from this host
//! thread to Engine `connectors.auth.oauth.complete`, and only non-secret status
//! (`connected`, `dataOrigin`, `siteId`) is published to UI state.

use std::sync::{Arc, Mutex};

use crate::events::Events as ComponentContext;
use serde_json::{json, Value};

use crate::connectors::oauth_webview::{open_native_webview, open_system_browser, WebviewOutcome};
use crate::engine::{self, Engine};

/// Bridge command names handled by this module.
pub const COMMANDS: &[&str] = &[
    "connector.oauth.login",
    "connector.oauth.complete",
    "connector.oauth.disconnect",
    "connector.oauth.sync",
    "connector.oauth.importFile",
    "connector.oauth.syncReset",
];

const MAX_IMPORT_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Dispatch one OAuth bridge command on a background thread.
pub fn dispatch(name: &str, args: &Value, state: Arc<Mutex<Value>>, context: ComponentContext) {
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let args = args.clone();
    let command = name.to_owned();
    std::thread::spawn(move || match command.as_str() {
        "connector.oauth.login" => run_login(&id, &state, &context),
        "connector.oauth.complete" => {
            let cb = args
                .get("callbackUrl")
                .and_then(Value::as_str)
                .unwrap_or("");
            run_complete(&id, cb, &state, &context);
        }
        "connector.oauth.disconnect" => run_disconnect(&id, &state, &context),
        "connector.oauth.sync" => run_sync(&id, &state, &context),
        "connector.oauth.importFile" => run_import_file(&id, &args, &state, &context),
        "connector.oauth.syncReset" => run_sync_reset(&id, &state, &context),
        _ => {}
    });
}

fn run_login(id: &str, state: &Arc<Mutex<Value>>, context: &ComponentContext) {
    publish_oauth(state, context, json!({ "id": id, "status": "loading" }));
    let engine = Engine::new(engine::data_dir());
    let begun = match engine.rpc("connectors.auth.oauth.begin", json!({ "id": id })) {
        Ok(value) => value,
        Err(error) => {
            publish_oauth(
                state,
                context,
                json!({ "id": id, "status": "error", "error": error }),
            );
            return;
        }
    };
    let auth_url = begun["authUrl"].as_str().unwrap_or("").to_owned();
    let completion = begun["completionUrl"]
        .as_str()
        .unwrap_or("hms://redirect_url")
        .to_owned();
    if auth_url.is_empty() {
        publish_oauth(
            state,
            context,
            json!({ "id": id, "status": "error", "error": "Engine не вернул authUrl" }),
        );
        return;
    }

    match open_native_webview(&auth_url, &completion) {
        WebviewOutcome::Callback(callback_url) => {
            finish_exchange(&engine, id, &callback_url, &auth_url, state, context);
        }
        WebviewOutcome::Cancelled => {
            let _ = engine.rpc("connectors.auth.oauth.cancel", json!({ "id": id }));
            publish_oauth(state, context, json!({ "id": id, "status": "cancelled" }));
        }
        WebviewOutcome::Unavailable(reason) => {
            open_system_browser(&auth_url);
            publish_oauth(
                state,
                context,
                json!({
                    "id": id,
                    "status": "awaiting_callback",
                    "authUrl": auth_url,
                    "error": reason,
                }),
            );
        }
    }
}

fn run_complete(
    id: &str,
    callback_url: &str,
    state: &Arc<Mutex<Value>>,
    context: &ComponentContext,
) {
    publish_oauth(state, context, json!({ "id": id, "status": "exchanging" }));
    let engine = Engine::new(engine::data_dir());
    finish_exchange(&engine, id, callback_url, "", state, context);
}

fn run_disconnect(id: &str, state: &Arc<Mutex<Value>>, context: &ComponentContext) {
    let engine = Engine::new(engine::data_dir());
    let _ = engine.rpc("connectors.auth.set", json!({ "id": id, "key": "" }));
    refresh_connectors_status(
        &engine,
        state,
        context,
        json!({ "id": id, "status": "idle" }),
    );
}

fn find_dist_dir(id: &str) -> Option<std::path::PathBuf> {
    let candidates = [
        std::path::PathBuf::from("connectors").join("dist").join(id),
        std::path::PathBuf::from("..")
            .join("..")
            .join("connectors")
            .join("dist")
            .join(id),
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("connectors")
            .join("dist")
            .join(id),
    ];
    candidates
        .into_iter()
        .find(|path| path.is_dir())
        .map(|path| std::fs::canonicalize(&path).unwrap_or(path))
}

fn run_sync(id: &str, state: &Arc<Mutex<Value>>, context: &ComponentContext) {
    let started = std::time::Instant::now();
    publish_oauth_sync(
        state,
        context,
        json!({ "id": id, "status": "running", "mode": "cloud" }),
    );
    let client = crate::node::NodeClient::new(crate::node::data_dir());
    if let Some(dist_dir) = find_dist_dir(id) {
        if let Err(error) = client.connectors_install(&dist_dir.to_string_lossy()) {
            publish_oauth_sync(
                state,
                context,
                json!({ "id": id, "status": "error", "mode": "cloud", "error": error }),
            );
            return;
        }
    }
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let poller = spawn_progress_poller(id, state, context, Arc::clone(&done));
    let run_result = client.connectors_run(id, json!({ "mode": "sync" }));
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = poller.join();
    let duration_ms = started.elapsed().as_millis() as u64;
    publish_run_result(id, "cloud", None, duration_ms, run_result, state, context);
}

fn read_import_file(args: &Value) -> Result<(String, String), String> {
    if let (Some(name), Some(text)) = (
        args.get("fileName").and_then(Value::as_str),
        args.get("text").and_then(Value::as_str),
    ) {
        return Ok((name.to_owned(), text.to_owned()));
    }
    let path_raw = args
        .get("filePath")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| "Не передан файл для импорта".to_owned())?;
    let path = std::path::Path::new(path_raw);
    let meta = std::fs::metadata(path).map_err(|e| format!("Не удалось открыть файл: {e}"))?;
    if meta.len() > MAX_IMPORT_FILE_BYTES {
        return Err("Файл слишком большой для импорта (лимит 64 МБ)".to_owned());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Не удалось прочитать файл как UTF-8: {e}"))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export.json".to_owned());
    Ok((file_name, text))
}

fn run_import_file(id: &str, args: &Value, state: &Arc<Mutex<Value>>, context: &ComponentContext) {
    let (file_name, text) = match read_import_file(args) {
        Ok(pair) => pair,
        Err(error) => {
            publish_oauth_sync(
                state,
                context,
                json!({ "id": id, "status": "error", "mode": "file", "error": error }),
            );
            return;
        }
    };
    let started = std::time::Instant::now();
    publish_oauth_sync(
        state,
        context,
        json!({ "id": id, "status": "running", "mode": "file", "fileName": file_name }),
    );
    let client = crate::node::NodeClient::new(crate::node::data_dir());
    if let Some(dist_dir) = find_dist_dir(id) {
        if let Err(error) = client.connectors_install(&dist_dir.to_string_lossy()) {
            publish_oauth_sync(
                state,
                context,
                json!({
                    "id": id, "status": "error", "mode": "file",
                    "fileName": file_name, "error": error,
                }),
            );
            return;
        }
    }
    let run_result = client.connectors_run(id, json!({ "fileName": file_name, "text": text }));
    let duration_ms = started.elapsed().as_millis() as u64;
    publish_run_result(
        id,
        "file",
        Some(&file_name),
        duration_ms,
        run_result,
        state,
        context,
    );
}

fn run_sync_reset(id: &str, state: &Arc<Mutex<Value>>, context: &ComponentContext) {
    publish_oauth_sync(state, context, json!({ "id": id, "status": "idle" }));
}

fn publish_run_result(
    id: &str,
    mode: &str,
    file_name: Option<&str>,
    duration_ms: u64,
    run_result: Result<Value, String>,
    state: &Arc<Mutex<Value>>,
    context: &ComponentContext,
) {
    let mut payload = match run_result {
        Ok(data) => {
            let entry = data.get("result").cloned().unwrap_or(data);
            if entry.get("ok").and_then(Value::as_bool) == Some(false) {
                let error = entry
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Синхронизация не удалась");
                json!({ "id": id, "status": "error", "mode": mode, "error": clean_sync_error(error) })
            } else {
                json!({
                    "id": id, "status": "done", "mode": mode,
                    "result": entry, "durationMs": duration_ms,
                })
            }
        }
        Err(error) => {
            json!({ "id": id, "status": "error", "mode": mode, "error": clean_sync_error(&error) })
        }
    };
    if let (Some(name), Some(map)) = (file_name, payload.as_object_mut()) {
        map.insert("fileName".to_owned(), Value::String(name.to_owned()));
    }
    publish_oauth_sync(state, context, payload);
}

fn spawn_progress_poller(
    id: &str,
    state: &Arc<Mutex<Value>>,
    context: &ComponentContext,
    done: Arc<std::sync::atomic::AtomicBool>,
) -> std::thread::JoinHandle<()> {
    let key = format!("mundus.connector.{id}.progress");
    let id = id.to_owned();
    let state = Arc::clone(state);
    let context = context.clone();
    std::thread::spawn(move || {
        let engine = Engine::new(engine::data_dir());
        while !done.load(std::sync::atomic::Ordering::Relaxed) {
            if let Ok(val) = engine.rpc("kv.get", json!({ "key": key })) {
                let raw = val
                    .as_str()
                    .or_else(|| val.get("value").and_then(Value::as_str));
                if let Some(progress) = raw.and_then(|s| serde_json::from_str::<Value>(s).ok()) {
                    if !done.load(std::sync::atomic::Ordering::Relaxed) {
                        publish_oauth_sync(
                            &state,
                            &context,
                            json!({
                                "id": id, "status": "running", "mode": "cloud", "progress": progress,
                            }),
                        );
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(900));
        }
    })
}

fn clean_sync_error(raw: &str) -> String {
    let Some(start) = raw.find("String(Ok(\"") else {
        return raw.to_owned();
    };
    let after = &raw[start + "String(Ok(\"".len()..];
    let Some(end) = after.rfind("\"))") else {
        return raw.to_owned();
    };
    let inner = &after[..end];
    let mut unescaped = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => unescaped.push('"'),
                Some('\\') => unescaped.push('\\'),
                Some('n') => unescaped.push('\n'),
                Some(other) => {
                    unescaped.push('\\');
                    unescaped.push(other);
                }
                None => unescaped.push('\\'),
            }
        } else {
            unescaped.push(ch);
        }
    }
    unescaped
        .strip_prefix("host operation \"http.post\" failed: ")
        .unwrap_or(&unescaped)
        .to_owned()
}

fn publish_oauth_sync(state: &Arc<Mutex<Value>>, context: &ComponentContext, sync: Value) {
    let snapshot = {
        let Ok(mut guard) = state.lock() else {
            return;
        };
        let Some(root) = guard.as_object_mut() else {
            return;
        };
        let entry = root
            .entry("connectors".to_owned())
            .or_insert_with(|| json!({}));
        if let Some(map) = entry.as_object_mut() {
            map.insert("oauthSync".to_owned(), sync);
        }
        guard.clone()
    };
    context.emit("state", snapshot);
}

fn finish_exchange(
    engine: &Engine,
    id: &str,
    callback_url: &str,
    auth_url: &str,
    state: &Arc<Mutex<Value>>,
    context: &ComponentContext,
) {
    publish_oauth(state, context, json!({ "id": id, "status": "exchanging" }));
    match engine.rpc(
        "connectors.auth.oauth.complete",
        json!({ "id": id, "callbackUrl": callback_url }),
    ) {
        Ok(answer) => {
            refresh_connectors_status(
                engine,
                state,
                context,
                json!({
                    "id": id,
                    "status": "done",
                    "dataOrigin": answer.get("dataOrigin").cloned().unwrap_or(Value::Null),
                    "siteId": answer.get("siteId").cloned().unwrap_or(Value::Null),
                }),
            );
        }
        Err(error) => {
            publish_oauth(
                state,
                context,
                json!({
                    "id": id,
                    "status": "error",
                    "error": error,
                    "authUrl": auth_url,
                }),
            );
        }
    }
}

fn publish_oauth(state: &Arc<Mutex<Value>>, context: &ComponentContext, oauth: Value) {
    let snapshot = {
        let Ok(mut guard) = state.lock() else {
            return;
        };
        let Some(root) = guard.as_object_mut() else {
            return;
        };
        let entry = root
            .entry("connectors".to_owned())
            .or_insert_with(|| json!({}));
        if let Some(map) = entry.as_object_mut() {
            map.insert("oauth".to_owned(), oauth);
        }
        guard.clone()
    };
    context.emit("state", snapshot);
}

fn refresh_connectors_status(
    engine: &Engine,
    state: &Arc<Mutex<Value>>,
    context: &ComponentContext,
    oauth: Value,
) {
    let status_map = engine
        .rpc("connectors.auth.status", json!({}))
        .map(crate::data::connectors_map)
        .unwrap_or_else(|_| json!({}));
    let snapshot = {
        let Ok(mut guard) = state.lock() else {
            return;
        };
        if let Some(root) = guard.as_object_mut() {
            let mut next = status_map.as_object().cloned().unwrap_or_default();
            if let Some(existing_check) =
                root.get("connectors").and_then(|c| c.get("check")).cloned()
            {
                next.insert("check".to_owned(), existing_check);
            }
            next.insert("oauth".to_owned(), oauth);
            root.insert("connectors".to_owned(), Value::Object(next));
        }
        guard.clone()
    };
    context.emit("state", snapshot);
}

#[cfg(test)]
mod tests {
    use super::{clean_sync_error, COMMANDS};

    #[test]
    fn clean_sync_error_unwraps_quickjs_host_envelope() {
        let raw = "the local node answered HTTP 500: connector js failed: Exception generated by quickjs: String(Ok(\"host operation \\\"http.post\\\" failed: read dataQuery/sport/getSportsDataByVersion: error decoding response body\"))";
        assert_eq!(
            clean_sync_error(raw),
            "read dataQuery/sport/getSportsDataByVersion: error decoding response body"
        );
    }

    #[test]
    fn clean_sync_error_leaves_plain_messages_intact() {
        let raw = "Huawei dataQuery/sport/test returned HTTP 403";
        assert_eq!(clean_sync_error(raw), raw);
    }

    #[test]
    fn commands_list_covers_oauth_file_import_and_reset() {
        let src = include_str!("oauth.rs");
        for cmd in COMMANDS {
            assert!(
                src.contains(&format!("\"{cmd}\" =>")),
                "dispatch missing handler for {cmd}"
            );
        }
        assert!(COMMANDS.contains(&"connector.oauth.importFile"));
        assert!(COMMANDS.contains(&"connector.oauth.syncReset"));
    }
}
