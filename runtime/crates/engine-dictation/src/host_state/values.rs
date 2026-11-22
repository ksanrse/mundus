use serde_json::{json, Value};

use super::*;

pub fn state_name_str(n: DictationStateName) -> &'static str {
    match n {
        DictationStateName::Idle => "idle",
        DictationStateName::Recording => "recording",
        DictationStateName::Transcribing => "transcribing",
        DictationStateName::Pending => "pending",
        DictationStateName::Error => "error",
    }
}

pub fn config_to_value(cfg: &DictationConfig) -> Value {
    json!({
        "hotkey": cfg.hotkey,
        "triggerMode": match cfg.trigger_mode {
            TriggerMode::Toggle => "toggle",
            TriggerMode::PushToTalk => "push_to_talk",
        },
        "injectMode": match cfg.inject_mode {
            InjectMode::AutoPaste => "auto_paste",
            InjectMode::ClipboardOnly => "clipboard_only",
        },
        "microphoneDeviceId": cfg.microphone_device_id,
        "duckAudioDuringRecording": cfg.duck_audio_during_recording,
        "launchOnLogin": cfg.launch_on_login,
        "showDockIcon": cfg.show_dock_icon,
        "showMenuBarIcon": cfg.show_menu_bar_icon,
    })
}

pub fn stats_to_value(s: &DictationStats) -> Value {
    json!({
        "totalWords": s.total_words,
        "totalRecordSeconds": s.total_record_seconds,
        "totalSessions": s.total_sessions,
        "wpm": s.wpm(),
        "timeSavedSeconds": s.time_saved_seconds(),
        "days": s.days,
    })
}

pub struct DictationResponse {
    pub ok: bool,
    pub data: Value,
    pub error: Option<String>,
}

impl DictationResponse {
    pub fn ok(data: Value) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: Value::Null,
            error: Some(msg.into()),
        }
    }
}

pub async fn op_update_config(params: Value, host: &DictationHost) -> DictationResponse {
    let mut cfg = host.config.lock().await;
    let mut proposed_hotkey = cfg.hotkey.clone();
    if let Some(s) = params.get("hotkey").and_then(Value::as_str) {
        proposed_hotkey = s.to_owned();
    }
    if let Some(s) = params.get("triggerMode").and_then(Value::as_str) {
        cfg.trigger_mode = match s {
            "toggle" => TriggerMode::Toggle,
            "push_to_talk" => TriggerMode::PushToTalk,
            other => {
                return DictationResponse::err(format!(
                    "update_config: invalid triggerMode '{other}'"
                ));
            }
        };
    }
    if let Some(s) = params.get("injectMode").and_then(Value::as_str) {
        cfg.inject_mode = match s {
            "auto_paste" => InjectMode::AutoPaste,
            "clipboard_only" => InjectMode::ClipboardOnly,
            other => {
                return DictationResponse::err(format!(
                    "update_config: invalid injectMode '{other}'"
                ));
            }
        };
    }
    if let Some(s) = params.get("pillStyle").and_then(Value::as_str) {
        if !matches!(s, "large" | "compact") {
            return DictationResponse::err(format!("update_config: invalid pillStyle '{s}'"));
        }
    }
    if params.get("microphoneDeviceId").is_some() {
        cfg.microphone_device_id = params
            .get("microphoneDeviceId")
            .and_then(|v| {
                if v.is_null() {
                    None
                } else {
                    v.as_str().map(|s| {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_owned())
                        }
                    })
                }
            })
            .unwrap_or(None);
    }
    if let Some(enabled) = params
        .get("duckAudioDuringRecording")
        .and_then(Value::as_bool)
    {
        cfg.duck_audio_during_recording = enabled;
    }

    if params.get("hotkey").is_some() {
        let client = crate::hex::build_client();
        let record = crate::hex::read_discovery(&host.hex_support_dir).ok();
        if let Err(err) = crate::hex::check_hotkey_conflict(
            &client,
            &host.hex_support_dir,
            record.as_ref(),
            &proposed_hotkey,
        )
        .await
        {
            return DictationResponse::err(err);
        }
        cfg.hotkey = proposed_hotkey;
    }

    if let Err(e) = save_config_in(&host.data_dir, &cfg) {
        return DictationResponse::err(format!("update_config: save failed: {e}"));
    }
    let snapshot = cfg.clone();
    drop(cfg);
    apply_ptt_hook(&snapshot, &host.events_tx);
    host.emit_config_changed();
    DictationResponse::ok(json!({ "config": config_to_value(&snapshot) }))
}

pub async fn op_insert_text(params: Value, host: &DictationHost) -> DictationResponse {
    let Some(text) = params
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return DictationResponse::err("input.insert_text: missing text");
    };
    let Some(target) = params.get("targetWindow").and_then(Value::as_str) else {
        return DictationResponse::err("input.insert_text: missing targetWindow");
    };
    let matches = {
        let mut token = host
            .contract_window_id
            .lock()
            .expect("window mutex poisoned");
        let matches = token.as_deref() == Some(target);
        if matches {
            *token = None;
        }
        matches
    };
    if !matches {
        return DictationResponse::err("window_unavailable");
    }
    let prev_hwnd = host.state.lock().await.prev_hwnd;
    match tokio::task::spawn_blocking(move || {
        inject::inject_blocking(&text, InjectMode::AutoPaste, prev_hwnd)
    })
    .await
    {
        Ok(Ok(())) => DictationResponse::ok(json!({ "inserted": true, "method": "paste" })),
        Ok(Err(error)) => DictationResponse::err(format!("input.insert_text: {error}")),
        Err(error) => DictationResponse::err(format!("input.insert_text: {error}")),
    }
}

pub async fn handle_engine_trigger(host: &Arc<DictationHost>, event: &Value) {
    match event.get("event").and_then(Value::as_str) {
        Some("dictation_capture_key") | Some("dictation_capture_cancelled") => {
            if let Ok(mut slot) = host.last_capture.lock() {
                *slot = Some(event.clone());
            }
        }
        Some("dictation_escape_cancel") => {
            let _ = op_cancel(host).await;
        }
        Some("dictation.trigger") => {
            let kind = event
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("toggle");
            let phase = event.get("phase").and_then(Value::as_str).unwrap_or("down");
            match (kind, phase) {
                ("ptt", "down") => engine_begin_capture(host).await,
                ("ptt", "up") => engine_finish_capture(host).await,
                ("toggle", "down") => {
                    let is_recording =
                        matches!(host.state.lock().await.name, DictationStateName::Recording);
                    if is_recording {
                        engine_finish_capture(host).await;
                    } else {
                        engine_begin_capture(host).await;
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

pub async fn route_trigger_event<Invoke, InvokeFut, AppAlive, Engine, EngineFut, E>(
    event: &Value,
    invoke_worker: Invoke,
    app_alive: AppAlive,
    engine_handle: Engine,
) where
    Invoke: FnOnce(Value) -> InvokeFut,
    InvokeFut: std::future::Future<Output = Result<Value, E>>,
    E: std::fmt::Display,
    AppAlive: FnOnce() -> bool,
    Engine: FnOnce(Value) -> EngineFut,
    EngineFut: std::future::Future<Output = ()>,
{
    match event.get("event").and_then(Value::as_str) {
        Some("dictation.trigger") => {
            let params = json!({
                "kind": event.get("kind").and_then(Value::as_str),
                "phase": event.get("phase").and_then(Value::as_str),
            });
            match invoke_worker(params).await {
                Ok(_) => {}
                Err(error) if app_alive() => {
                    tracing::debug!(
                        error = %error,
                        "dictation trigger worker unavailable; app is running"
                    );
                }
                Err(error) => {
                    tracing::debug!(
                        error = %error,
                        "dictation trigger: no worker, no app; handling in-engine"
                    );
                    engine_handle(event.clone()).await;
                }
            }
        }
        Some("dictation_escape_cancel") => engine_handle(event.clone()).await,
        _ => {}
    }
}

pub async fn engine_begin_capture(host: &Arc<DictationHost>) {
    let _ = op_capture_foreground(host).await;
    let cfg = host.snapshot_config().await;
    match crate::hex::start_dictation(&host.hex_support_dir, &cfg.hotkey).await {
        Ok(session) => {
            *host.active_hex.lock().await = Some(session);
            let mut s = host.state.lock().await;
            s.name = DictationStateName::Recording;
            s.last_error = None;
            let snap = s.clone();
            drop(s);
            host.emit_state(&snap).await;
            crate::audio_duck::duck_if_enabled(cfg.duck_audio_during_recording);
        }
        Err(user_msg) => {
            host.set_error(&user_msg).await;
        }
    }
}

pub async fn engine_finish_capture(host: &Arc<DictationHost>) {
    let hex_session = host.active_hex.lock().await.take();
    let Some(hex_session) = hex_session else {
        let _ = op_cancel(host).await;
        return;
    };
    crate::audio_duck::restore();
    let uuid = uuid::Uuid::new_v4().to_string();
    let prev_hwnd = {
        let mut s = host.state.lock().await;
        let prev = s.prev_hwnd;
        s.name = DictationStateName::Transcribing;
        s.active_uuid = Some(uuid.clone());
        s.last_error = None;
        let snap = s.clone();
        drop(s);
        host.emit_state(&snap).await;
        prev
    };

    match crate::hex::finish_dictation(hex_session).await {
        Ok(result) => {
            let cfg = host.snapshot_config().await;
            let record_seconds = (result.duration_ms as f32 / 1000.0).max(1.0);
            let _ = deliver_transcript(
                host,
                &uuid,
                &result.transcript,
                result.duration_ms,
                record_seconds,
                prev_hwnd,
                cfg.inject_mode,
                Arc::new(inject::SystemInjector),
            )
            .await;
        }
        Err(user_msg) => {
            host.set_error(&user_msg).await;
        }
    }
}
