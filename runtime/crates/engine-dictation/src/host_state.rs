use super::*;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DictationStateName {
    Idle,
    Recording,
    Transcribing,
    Pending,
    Error,
}

#[derive(Debug, Clone)]
pub(super) struct HostState {
    pub(super) name: DictationStateName,
    pub(super) prev_hwnd: Option<isize>,
    pub(super) last_error: Option<String>,
    pub(super) active_uuid: Option<String>,
    pub(super) attempts: u32,
    pub(super) can_retry: bool,
}

impl HostState {
    pub(super) fn idle() -> Self {
        Self {
            name: DictationStateName::Idle,
            prev_hwnd: None,
            last_error: None,
            active_uuid: None,
            attempts: 0,
            can_retry: false,
        }
    }
}

pub struct DictationHost {
    pub(super) state: Arc<Mutex<HostState>>,
    pub(super) config: Arc<Mutex<DictationConfig>>,
    pub(super) stats: Arc<Mutex<DictationStats>>,
    pub(super) events_tx: broadcast::Sender<Value>,
    pub(super) data_dir: std::path::PathBuf,
    pub(super) hex_support_dir: std::path::PathBuf,
    pub(super) active_hex: Mutex<Option<crate::hex::ActiveHexDictation>>,
    pub(super) capture: std::sync::Mutex<Option<crate::native_capture::Session>>,
    pub(super) contract_window_id: std::sync::Mutex<Option<String>>,
    pub(super) contract_events: std::sync::atomic::AtomicBool,
    pub(super) pill: Arc<crate::pill_frame::PillTicker>,
    pub(super) last_capture: std::sync::Mutex<Option<Value>>,
    pub(super) pill_stage: std::sync::Mutex<Option<crate::pill_scope::Stage>>,
}

impl DictationHost {
    pub fn new(data_dir: std::path::PathBuf) -> Arc<Self> {
        let cfg = config::load_from(&data_dir.join(config::CONFIG_FILENAME));
        let stats = stats::load_from(&data_dir.join("dictation-stats.json"));
        let (events_tx, _) = broadcast::channel::<Value>(64);
        let hex_support_dir = crate::hex::default_support_dir();
        let host = Arc::new(Self {
            state: Arc::new(Mutex::new(HostState::idle())),
            config: Arc::new(Mutex::new(cfg.clone())),
            stats: Arc::new(Mutex::new(stats)),
            events_tx: events_tx.clone(),
            data_dir,
            hex_support_dir,
            active_hex: Mutex::new(None),
            capture: std::sync::Mutex::new(None),
            contract_window_id: std::sync::Mutex::new(None),
            contract_events: std::sync::atomic::AtomicBool::new(false),
            pill: Arc::new(crate::pill_frame::PillTicker::new()),
            last_capture: std::sync::Mutex::new(None),
            pill_stage: std::sync::Mutex::new(None),
        });
        apply_ptt_hook(&cfg, &events_tx);
        host
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn new_for_test(
        data_dir: std::path::PathBuf,
        hex_endpoint: String,
        cfg: DictationConfig,
    ) -> Arc<Self> {
        let (events_tx, _) = broadcast::channel::<Value>(64);
        let hex_support_dir = data_dir.join("hex-support");
        if !hex_endpoint.trim().is_empty() {
            crate::hex::write_discovery_for_endpoint(&hex_support_dir, &hex_endpoint);
        }
        Arc::new(Self {
            state: Arc::new(Mutex::new(HostState::idle())),
            config: Arc::new(Mutex::new(cfg)),
            stats: Arc::new(Mutex::new(DictationStats::default())),
            events_tx,
            data_dir,
            hex_support_dir,
            active_hex: Mutex::new(None),
            capture: std::sync::Mutex::new(None),
            contract_window_id: std::sync::Mutex::new(None),
            contract_events: std::sync::atomic::AtomicBool::new(false),
            pill: Arc::new(crate::pill_frame::PillTicker::new()),
            last_capture: std::sync::Mutex::new(None),
            pill_stage: std::sync::Mutex::new(None),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn hex_support_dir(&self) -> &std::path::Path {
        &self.hex_support_dir
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.events_tx.subscribe()
    }

    pub(super) async fn emit_state(&self, state: &HostState) {
        self.drive_pill(state.name);
        let v = json!({
            "event": "dictation_state_changed",
            "state": state_name_str(state.name),
            "error": state.last_error,
            "activeUuid": state.active_uuid,
            "attempts": state.attempts,
            "canRetry": state.can_retry,
        });
        let _ = self.events_tx.send(v);
        if self
            .contract_events
            .load(std::sync::atomic::Ordering::Acquire)
        {
            let _ = self.events_tx.send(json!({
                "event": "dictation.state_changed",
                "state": match state.name {
                    DictationStateName::Recording => "capturing",
                    DictationStateName::Transcribing => "transcribing",
                    DictationStateName::Pending => "pending",
                    DictationStateName::Error => "error",
                    DictationStateName::Idle => "idle",
                },
                "errorCode": state.last_error,
                "requestId": state.active_uuid,
            }));
            if let Some(error) = state.last_error.as_deref() {
                let error_code = if error.contains("модель") || error.contains("model") {
                    "model_unavailable"
                } else {
                    "provider_disabled"
                };
                let _ = self.events_tx.send(json!({
                    "event": "dictation.error",
                    "requestId": state.active_uuid,
                    "errorCode": error_code,
                    "retryable": state.can_retry,
                }));
            }
        }
    }

    fn drive_pill(&self, name: DictationStateName) {
        use crate::pill_scope::Stage;
        let previous = self.pill_stage.lock().ok().and_then(|stage| *stage);
        let stage = match name {
            DictationStateName::Recording => Stage::Recording,
            DictationStateName::Transcribing | DictationStateName::Pending => Stage::Processing,
            DictationStateName::Error => Stage::Failed,
            DictationStateName::Idle if previous == Some(Stage::Recording) => Stage::Processing,
            DictationStateName::Idle => Stage::Done,
        };
        if let Ok(mut slot) = self.pill_stage.lock() {
            *slot = Some(stage);
        }
        self.pill.set_stage(stage);
        if matches!(stage, Stage::Recording) {
            self.pill.begin(self.events_tx.clone());
        }
    }

    pub fn finish_pill(&self) {
        if let Ok(mut slot) = self.pill_stage.lock() {
            *slot = Some(crate::pill_scope::Stage::Done);
        }
    }

    pub(super) async fn set_error(&self, user_msg: &str) {
        let mut s = self.state.lock().await;
        s.name = DictationStateName::Error;
        s.last_error = Some(user_msg.to_string());
        s.can_retry = false;
        s.prev_hwnd = None;
        let snap = s.clone();
        drop(s);
        self.emit_state(&snap).await;
    }

    pub(super) fn emit_config_changed(&self) {
        let _ = self
            .events_tx
            .send(json!({ "event": "dictation_config_changed" }));
    }

    pub async fn current_state(&self) -> Value {
        let (state_name, last_error, active_uuid, attempts, can_retry) = {
            let s = self.state.lock().await;
            (
                state_name_str(s.name),
                s.last_error.clone(),
                s.active_uuid.clone(),
                s.attempts,
                s.can_retry,
            )
        };
        let cfg = self.config.lock().await.clone();
        let hex_status = crate::hex::probe_status_with_data_dir(
            &self.hex_support_dir,
            Some(&self.data_dir),
            &cfg.hotkey,
        )
        .await;
        json!({
            "state": state_name,
            "lastError": last_error,
            "activeUuid": active_uuid,
            "attempts": attempts,
            "canRetry": can_retry,
            "config": config_to_value(&cfg),
            "hex": hex_status,
        })
    }

    pub(super) async fn snapshot_config(&self) -> DictationConfig {
        self.config.lock().await.clone()
    }

    pub async fn list_local_models(&self) -> crate::hex::LocalModelsInventory {
        let live_model = crate::hex::detect_live_active_model(&self.hex_support_dir).await;
        crate::hex::list_local_models_with_active(
            &self.data_dir,
            &self.hex_support_dir,
            live_model.as_deref(),
        )
    }

    pub async fn delete_local_model(
        &self,
        model_id: &str,
    ) -> Result<crate::hex::LocalModelsInventory, String> {
        let inv = crate::hex::delete_local_model(&self.data_dir, &self.hex_support_dir, model_id)?;
        let live_model = crate::hex::detect_live_active_model(&self.hex_support_dir).await;
        if live_model.is_some() {
            return Ok(crate::hex::list_local_models_with_active(
                &self.data_dir,
                &self.hex_support_dir,
                live_model.as_deref(),
            ));
        }
        Ok(inv)
    }
}

pub(super) struct TextOnlyInjector;

impl inject::Injector for TextOnlyInjector {
    fn inject(
        &self,
        _text: &str,
        _mode: InjectMode,
        _prev_hwnd: Option<isize>,
    ) -> Result<inject::DeliveryResult, InjectError> {
        Ok(inject::DeliveryResult {
            delivery: inject::Delivery::TextOnly,
        })
    }
}

pub(super) async fn op_get_stats(host: &DictationHost) -> DictationResponse {
    let s = host.stats.lock().await;
    DictationResponse::ok(stats_to_value(&s))
}

pub(super) async fn op_reset_stats(host: &DictationHost) -> DictationResponse {
    let mut s = host.stats.lock().await;
    *s = DictationStats::default();
    if let Err(e) = save_stats_in(&host.data_dir, &s) {
        return DictationResponse::err(format!("reset_stats: save failed: {e}"));
    }
    let snap = stats_to_value(&s);
    drop(s);
    let _ = host
        .events_tx
        .send(json!({ "event": "dictation_stats_changed" }));
    DictationResponse::ok(snap)
}

pub(super) fn op_accelerator(params: &Value) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        crate::macos_native::capture_value_to_accelerator(params)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = params;
        None
    }
}

pub(super) async fn op_begin_hotkey_capture(host: &DictationHost) -> DictationResponse {
    if let Ok(mut slot) = host.last_capture.lock() {
        *slot = None;
    }
    #[cfg(windows)]
    {
        hotkey_hook::set_capture_mode(true, Some(host.events_tx.clone()));
        DictationResponse::ok(json!({ "ok": true }))
    }
    #[cfg(target_os = "macos")]
    {
        match crate::macos_native::begin_capture(host.events_tx.clone()) {
            Ok(()) => DictationResponse::ok(json!({ "ok": true })),
            Err(e) => DictationResponse::err(format!("begin_hotkey_capture: {e}")),
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = host;
        DictationResponse::err("begin_hotkey_capture: unsupported platform")
    }
}

pub(super) async fn op_end_hotkey_capture(host: &DictationHost) -> DictationResponse {
    #[cfg(windows)]
    {
        let _ = host;
        hotkey_hook::set_capture_mode(false, None);
        DictationResponse::ok(json!({ "ok": true }))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = host;
        crate::macos_native::end_capture();
        DictationResponse::ok(json!({ "ok": true }))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = host;
        DictationResponse::ok(json!({ "ok": true }))
    }
}

#[path = "host_state/values.rs"]
mod values;
pub use values::*;
