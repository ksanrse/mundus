use super::*;

pub(super) fn apply_ptt_hook(cfg: &DictationConfig, _tx: &broadcast::Sender<Value>) {
    #[cfg(windows)]
    {
        let mode = match cfg.trigger_mode {
            TriggerMode::PushToTalk => hotkey_hook::HookMode::PushToTalk,
            TriggerMode::Toggle => hotkey_hook::HookMode::Toggle,
        };
        if let Some(matcher) = hotkey_hook::parse_accelerator(&cfg.hotkey) {
            hotkey_hook::set_active(Some(matcher), Some(_tx.clone()), mode);
        } else {
            eprintln!(
                "[dictation::host] hotkey '{}' не парсится — hook деактивирован",
                cfg.hotkey
            );
            hotkey_hook::set_active(None, None, mode);
        }
    }
    #[cfg(not(windows))]
    {
        #[cfg(target_os = "macos")]
        {
            if let Err(e) =
                crate::macos_native::set_hotkey_active(&cfg.hotkey, cfg.trigger_mode, _tx.clone())
            {
                eprintln!("[dictation::host] macOS hotkey helper unavailable: {e}");
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = cfg;
        }
    }
}

pub(super) async fn op_capture_foreground(host: &DictationHost) -> DictationResponse {
    let hwnd = inject::capture_foreground_window();
    let mut s = host.state.lock().await;
    s.prev_hwnd = hwnd;
    DictationResponse::ok(json!({ "captured": hwnd.is_some() }))
}

pub(super) async fn op_contract_foreground(host: &DictationHost) -> DictationResponse {
    let hwnd = inject::capture_foreground_window();
    if hwnd.is_none() {
        return DictationResponse::err("device_unavailable");
    }
    let window_id = uuid::Uuid::new_v4().to_string();
    let mut state = host.state.lock().await;
    state.prev_hwnd = hwnd;
    *host
        .contract_window_id
        .lock()
        .expect("window mutex poisoned") = Some(window_id.clone());
    DictationResponse::ok(json!({ "windowId": window_id }))
}

pub(super) fn parse_capture_source(
    params: &Value,
) -> Result<Option<crate::native_capture::CaptureSource>, String> {
    let Some(file) = params.get("sourceFile") else {
        return Ok(None);
    };
    let Some(path_str) = file.as_str() else {
        return Err("capture.start: sourceFile must be a string".into());
    };
    let path = std::path::PathBuf::from(path_str);
    if !path.is_file() {
        return Err(format!(
            "capture.start: sourceFile does not exist: {path_str}"
        ));
    };
    let speed = match params.get("sourceSpeed") {
        None => 1.0,
        Some(v) => v
            .as_f64()
            .filter(|s| s.is_finite())
            .ok_or("capture.start: sourceSpeed must be a finite number")?,
    };
    Ok(Some(crate::native_capture::CaptureSource {
        path,
        speed: speed.clamp(0.01, 64.0) as f32,
    }))
}

pub(super) async fn op_capture_start(
    params: Value,
    host: &Arc<DictationHost>,
) -> DictationResponse {
    host.contract_events
        .store(true, std::sync::atomic::Ordering::Release);
    if host.capture.lock().is_ok_and(|capture| capture.is_some()) {
        return DictationResponse::err("busy");
    }
    let device_id = params
        .get("deviceId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let source = match parse_capture_source(&params) {
        Ok(source) => source,
        Err(error) => return DictationResponse::err(error),
    };
    let capture_id = uuid::Uuid::new_v4().to_string();
    let started = op_start_recording(host).await;
    if !started.ok {
        return started;
    }
    let level_sink = if source.is_none() {
        let (level_tx, level_rx) = std::sync::mpsc::channel::<f32>();
        let events_tx = host.events_tx.clone();
        let level_capture_id = capture_id.clone();
        let pill = Arc::clone(&host.pill);
        std::thread::Builder::new()
            .name("mundus-dictation-levels".into())
            .spawn(move || {
                for level in level_rx {
                    pill.set_level(level);
                    let _ = events_tx.send(json!({
                        "event": "dictation_audio_level",
                        "captureId": level_capture_id,
                        "level": level,
                    }));
                }
            })
            .ok();
        Some(level_tx)
    } else {
        None
    };
    let native_capture_id = capture_id.clone();
    let result = tokio::task::spawn_blocking(move || {
        crate::native_capture::start(
            device_id.as_deref(),
            native_capture_id,
            level_sink,
            None,
            source,
        )
    })
    .await;
    match result {
        Ok(Ok((session, sample_rate, channels))) => {
            *host.capture.lock().expect("capture mutex poisoned") = Some(session);
            DictationResponse::ok(json!({
                "captureId": capture_id,
                "sampleRate": sample_rate,
                "channels": channels,
                "format": "wav"
            }))
        }
        Ok(Err(error)) => {
            let _ = op_cancel(host).await;
            DictationResponse::err(error)
        }
        Err(error) => {
            let _ = op_cancel(host).await;
            DictationResponse::err(format!("capture.start: {error}"))
        }
    }
}

pub(super) async fn op_capture_stop(params: Value, host: &Arc<DictationHost>) -> DictationResponse {
    let Some(capture_id) = params.get("captureId").and_then(Value::as_str) else {
        return DictationResponse::err("capture.stop: missing captureId");
    };
    if capture_id.is_empty() {
        return DictationResponse::err("capture.stop: invalid captureId");
    }
    let session = host.capture.lock().expect("capture mutex poisoned").take();
    let Some(session) = session else {
        return DictationResponse::err("capture.stop: capture not active");
    };
    if session.capture_id != capture_id {
        *host.capture.lock().expect("capture mutex poisoned") = Some(session);
        return DictationResponse::err("capture.stop: captureId does not match active capture");
    }
    let result = tokio::task::spawn_blocking(move || crate::native_capture::stop(session)).await;
    match result {
        Ok(Ok(audio)) => {
            crate::audio_duck::restore();
            let mut state = host.state.lock().await;
            let prev_hwnd = state.prev_hwnd;
            *state = HostState {
                prev_hwnd,
                ..HostState::idle()
            };
            let snapshot = state.clone();
            drop(state);
            host.emit_state(&snapshot).await;
            DictationResponse::ok(json!({
                "audioB64": base64::engine::general_purpose::STANDARD.encode(audio.wav),
                "format": audio.format,
                "durationMs": audio.duration_ms
            }))
        }
        Ok(Err(error)) => {
            let _ = op_cancel(host).await;
            DictationResponse::err(error)
        }
        Err(error) => {
            let _ = op_cancel(host).await;
            DictationResponse::err(format!("capture.stop: {error}"))
        }
    }
}

pub(super) async fn op_speech_transcribe(
    params: Value,
    host: &Arc<DictationHost>,
) -> DictationResponse {
    host.contract_events
        .store(true, std::sync::atomic::Ordering::Release);
    let Some(audio_b64) = params.get("audioB64").and_then(Value::as_str) else {
        return DictationResponse::err("speech.transcribe: missing audioB64");
    };
    let wav_bytes = match base64::engine::general_purpose::STANDARD.decode(audio_b64) {
        Ok(b) => b,
        Err(e) => {
            return DictationResponse::err(format!("speech.transcribe: invalid base64 ({e})"))
        }
    };
    let record_seconds = params
        .get("durationSec")
        .and_then(Value::as_f64)
        .map(|f| f.max(0.0) as f32)
        .filter(|s| *s > 0.0)
        .unwrap_or_else(|| wav_seconds(&wav_bytes));
    let language = params
        .get("language")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let text_only = params.get("delivery").and_then(Value::as_str) == Some("text_only");
    let uuid = uuid::Uuid::new_v4().to_string();

    let prev_hwnd = {
        let mut s = host.state.lock().await;
        let prev = s.prev_hwnd;
        s.name = DictationStateName::Transcribing;
        s.active_uuid = Some(uuid.clone());
        s.last_error = None;
        s.can_retry = false;
        let snap = s.clone();
        drop(s);
        host.emit_state(&snap).await;
        prev
    };

    let start = std::time::Instant::now();
    let res =
        crate::hex::transcribe_wav(&host.hex_support_dir, wav_bytes, language.as_deref()).await;
    match res {
        Ok(transcript) => {
            let duration_ms = if transcript.duration_ms > 0 {
                transcript.duration_ms
            } else {
                u64::try_from(start.elapsed().as_millis()).unwrap_or(0)
            };
            let cfg = host.snapshot_config().await;
            let injector: Arc<dyn inject::Injector> = if text_only {
                Arc::new(TextOnlyInjector)
            } else {
                Arc::new(inject::SystemInjector)
            };
            let delivery_res = deliver_transcript(
                host,
                &uuid,
                &transcript.transcript,
                duration_ms,
                record_seconds,
                prev_hwnd,
                cfg.inject_mode,
                injector,
            )
            .await;
            match delivery_res {
                Ok((injected, delivery)) => DictationResponse::ok(json!({
                    "uuid": uuid,
                    "text": transcript.transcript,
                    "durationMs": duration_ms,
                    "state": "idle",
                    "injected": injected,
                    "delivery": delivery.as_str(),
                    "deliveryReason": delivery.reason(),
                })),
                Err(reason) => DictationResponse::err(format!("speech.transcribe: {reason}")),
            }
        }
        Err(user_msg) => {
            host.set_error(&user_msg).await;
            DictationResponse::err(user_msg)
        }
    }
}

pub(super) async fn deliver_transcript(
    host: &DictationHost,
    uuid: &str,
    text: &str,
    duration_ms: u64,
    record_seconds: f32,
    prev_hwnd: Option<isize>,
    inject_mode: InjectMode,
    injector: Arc<dyn inject::Injector>,
) -> Result<(bool, inject::Delivery), &'static str> {
    let os_inject_requested = matches!(inject_mode, InjectMode::AutoPaste);
    let text_owned = text.to_owned();
    let inject_res = if text_owned.is_empty() {
        Ok(Ok(inject::DeliveryResult {
            delivery: inject::Delivery::TextOnly,
        }))
    } else {
        tokio::task::spawn_blocking(move || injector.inject(&text_owned, inject_mode, prev_hwnd))
            .await
    };
    let delivery_result = match inject_res {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => {
            let reason = err.safe_reason();
            host.set_error("Не удалось доставить текст").await;
            return Err(reason);
        }
        Err(_) => {
            host.set_error("Не удалось доставить текст").await;
            return Err("inject_task_failed");
        }
    };

    if !text.is_empty() {
        let mut stats_guard = host.stats.lock().await;
        stats_guard.record_session(text, record_seconds.round() as u64);
        let _ = save_stats_in(&host.data_dir, &stats_guard);
    }

    let injected = delivery_result.delivery.injected() && os_inject_requested && !text.is_empty();
    let _ = host.events_tx.send(json!({
        "event": "dictation_transcript",
        "text": text,
        "durationMs": duration_ms,
        "uuid": uuid,
        "injected": injected,
        "delivery": delivery_result.delivery.as_str(),
        "deliveryReason": delivery_result.delivery.reason(),
    }));
    if host
        .contract_events
        .load(std::sync::atomic::Ordering::Acquire)
    {
        let _ = host.events_tx.send(json!({
            "event": "dictation.transcription_ready",
            "requestId": uuid,
            "text": text,
        }));
    }
    let _ = host
        .events_tx
        .send(json!({ "event": "dictation_stats_changed" }));

    let mut s = host.state.lock().await;
    *s = HostState::idle();
    let snap = s.clone();
    drop(s);
    host.emit_state(&snap).await;

    Ok((injected, delivery_result.delivery))
}

pub(super) async fn op_start_recording(host: &DictationHost) -> DictationResponse {
    let cfg = host.snapshot_config().await;
    let mut s = host.state.lock().await;
    if !matches!(s.name, DictationStateName::Idle | DictationStateName::Error) {
        return DictationResponse::err(format!(
            "start_recording: state must be idle, got {}",
            state_name_str(s.name)
        ));
    }
    s.name = DictationStateName::Recording;
    s.last_error = None;
    let snapshot = s.clone();
    drop(s);
    host.emit_state(&snapshot).await;
    crate::audio_duck::duck_if_enabled(cfg.duck_audio_during_recording);
    DictationResponse::ok(json!({ "state": "recording" }))
}

pub(super) async fn op_cancel(host: &DictationHost) -> DictationResponse {
    crate::audio_duck::restore();
    if let Some(hex_session) = host.active_hex.lock().await.take() {
        let _ = crate::hex::cancel_dictation(hex_session).await;
    }
    let session = host.capture.lock().expect("capture mutex poisoned").take();
    if let Some(session) = session {
        tokio::task::spawn_blocking(move || {
            let _ = crate::native_capture::stop(session);
        });
    }
    *host
        .contract_window_id
        .lock()
        .expect("window mutex poisoned") = None;
    let mut s = host.state.lock().await;
    *s = HostState::idle();
    let snapshot = s.clone();
    drop(s);
    host.finish_pill();
    host.emit_state(&snapshot).await;
    DictationResponse::ok(json!({ "state": "idle" }))
}

fn wav_seconds(wav: &[u8]) -> f32 {
    if wav.len() < 12 {
        return 0.0;
    }
    let chunk_size = |at: usize| -> Option<usize> {
        let bytes = wav.get(at..at + 4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize)
    };
    let (mut channels, mut rate, mut bits, mut data_len) = (0u16, 0u32, 0u16, 0usize);
    let mut at = 12usize;
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size = chunk_size(at + 4).unwrap_or(0);
        let body = at + 8;
        if id == b"fmt " && body + 16 <= wav.len() {
            let fmt = &wav[body..body + 16];
            channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
            bits = u16::from_le_bytes([fmt[14], fmt[15]]);
        } else if id == b"data" {
            data_len = size.min(wav.len().saturating_sub(body));
        }
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    let sample = u32::from(channels.max(1)).saturating_mul(u32::from((bits.max(8)) / 8));
    let byte_rate = rate.max(1).saturating_mul(sample).max(1);
    data_len as f32 / byte_rate as f32
}
