use std::sync::Arc;

use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio::sync::Mutex;

use super::config::{self, DictationConfig, InjectMode, TriggerMode};
#[cfg(windows)]
use super::hotkey_hook;
use super::inject::{self, InjectError};
use super::stats::{self, DictationStats};

#[path = "host_state.rs"]
mod state;
use state::*;
pub use state::{DictationHost, DictationResponse, DictationStateName};

fn save_config_in(data_dir: &std::path::Path, cfg: &DictationConfig) -> std::io::Result<()> {
    config::save_to(&data_dir.join(config::CONFIG_FILENAME), cfg)
}

fn save_stats_in(data_dir: &std::path::Path, value: &DictationStats) -> std::io::Result<()> {
    stats::save_to(&data_dir.join("dictation-stats.json"), value)
}

pub async fn handle_dictation_op(
    subop: &str,
    params: Value,
    host: &Arc<DictationHost>,
) -> DictationResponse {
    tracing::debug!(subop, "dictation operation received");
    match subop {
        "get_state" => DictationResponse::ok(host.current_state().await),
        "hex_status" => {
            let cfg = host.snapshot_config().await;
            let status = crate::hex::probe_status_with_data_dir(
                &host.hex_support_dir,
                Some(&host.data_dir),
                &cfg.hotkey,
            )
            .await;
            DictationResponse::ok(json!(status))
        }
        "hex_select_model" => {
            let model_id = params.get("model").and_then(Value::as_str).unwrap_or("");
            let cfg = host.snapshot_config().await;
            match crate::hex::select_model(
                &host.hex_support_dir,
                &host.data_dir,
                &cfg.hotkey,
                model_id,
            )
            .await
            {
                Ok(status) => DictationResponse::ok(json!(status)),
                Err(err) => DictationResponse::err(err),
            }
        }
        "hex_open_settings" => {
            let pane = params
                .get("pane")
                .and_then(Value::as_str)
                .unwrap_or("settings");
            match crate::hex::open_settings(&host.hex_support_dir, &host.data_dir, pane).await {
                Ok(val) => DictationResponse::ok(val),
                Err(err) => DictationResponse::err(err),
            }
        }
        "hex_set_launch_on_login" => {
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hotkey = host.snapshot_config().await.hotkey;
            let status = match crate::hex::set_launch_on_login(
                &host.hex_support_dir,
                &host.data_dir,
                &hotkey,
                enabled,
            )
            .await
            {
                Ok(status) => status,
                Err(err) => return DictationResponse::err(err),
            };
            let mut cfg = host.config.lock().await;
            cfg.launch_on_login = status.launch_on_login;
            if let Err(err) = save_config_in(&host.data_dir, &cfg) {
                return DictationResponse::err(format!("hex_set_launch_on_login: {err}"));
            }
            drop(cfg);
            host.emit_config_changed();
            DictationResponse::ok(json!(status))
        }
        "hex_set_show_dock_icon" => {
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hotkey = host.snapshot_config().await.hotkey;
            let status = match crate::hex::set_show_dock_icon(
                &host.hex_support_dir,
                &host.data_dir,
                &hotkey,
                enabled,
            )
            .await
            {
                Ok(status) => status,
                Err(err) => return DictationResponse::err(err),
            };
            let mut cfg = host.config.lock().await;
            cfg.show_dock_icon = status.show_dock_icon;
            if let Err(err) = save_config_in(&host.data_dir, &cfg) {
                return DictationResponse::err(format!("hex_set_show_dock_icon: {err}"));
            }
            drop(cfg);
            host.emit_config_changed();
            DictationResponse::ok(json!(status))
        }
        "hex_set_show_menu_bar_icon" => {
            let enabled = params
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let hotkey = host.snapshot_config().await.hotkey;
            let status = match crate::hex::set_show_menu_bar_icon(
                &host.hex_support_dir,
                &host.data_dir,
                &hotkey,
                enabled,
            )
            .await
            {
                Ok(status) => status,
                Err(err) => return DictationResponse::err(err),
            };
            let mut cfg = host.config.lock().await;
            cfg.show_menu_bar_icon = status.show_menu_bar_icon;
            if let Err(err) = save_config_in(&host.data_dir, &cfg) {
                return DictationResponse::err(format!("hex_set_show_menu_bar_icon: {err}"));
            }
            drop(cfg);
            host.emit_config_changed();
            DictationResponse::ok(json!(status))
        }
        "get_config" => {
            let cfg = host.snapshot_config().await;
            DictationResponse::ok(json!({
                "config": config_to_value(&cfg),
            }))
        }
        "update_config" => op_update_config(params, host).await,
        "capture_foreground_window" => op_capture_foreground(host).await,
        "toggle" => {
            state::handle_engine_trigger(
                host,
                &json!({"event": "dictation.trigger", "kind": "toggle", "phase": "down"}),
            )
            .await;
            DictationResponse::ok(host.current_state().await)
        }
        "cancel" => op_cancel(host).await,
        "pill_frame" => {
            let state = host.current_state().await;
            let name = state
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_owned();
            let running = matches!(name.as_str(), "recording" | "transcribing" | "pending");
            DictationResponse::ok(json!({
                "active": running && host.pill.is_active(),
                "frame": host.pill.last_frame().unwrap_or(Value::Null),
                "loudness": host.pill.loudness(),
            }))
        }
        "hotkey_status" => {
            let captured = host.last_capture.lock().ok().and_then(|slot| slot.clone());
            #[cfg(windows)]
            let (running, capturing, held) = (
                hotkey_hook::is_armed(),
                hotkey_hook::is_capturing(),
                hotkey_hook::held_modifiers(),
            );
            #[cfg(not(windows))]
            let (running, capturing, held) = (false, false, Vec::<&str>::new());
            DictationResponse::ok(json!({
                "running": running,
                "capturing": capturing,
                "held": held,
                "listenAccess": cfg!(not(target_os = "macos")),
                "captured": captured,
            }))
        }
        "hotkey_settings" => DictationResponse::ok(json!({})),
        "accelerator" => DictationResponse::ok(json!({
            "accelerator": op_accelerator(&params),
        })),
        "restore_hotkey" => {
            let config = host.config.lock().await.clone();
            apply_ptt_hook(&config, &host.events_tx);
            DictationResponse::ok(json!({}))
        }
        "release_hotkey" => {
            #[cfg(target_os = "macos")]
            crate::macos_native::release_listeners();
            #[cfg(windows)]
            {
                tracing::info!(target: "dictation::hotkey", "hotkey handed to the Manager");
                crate::hotkey_hook::set_active(None, None, crate::hotkey_hook::HookMode::Toggle);
            }
            DictationResponse::ok(json!({}))
        }
        "get_stats" => op_get_stats(host).await,
        "reset_stats" => op_reset_stats(host).await,
        "begin_hotkey_capture" => op_begin_hotkey_capture(host).await,
        "end_hotkey_capture" => op_end_hotkey_capture(host).await,
        "capture.start" => op_capture_start(params, host).await,
        "capture.stop" => op_capture_stop(params, host).await,
        "speech.transcribe" => op_speech_transcribe(params, host).await,
        "input.insert_text" => op_insert_text(params, host).await,
        "window.foreground" => op_contract_foreground(host).await,
        other => DictationResponse::err(format!("dictation.{other}: unknown sub-operation")),
    }
}

#[path = "host_capture.rs"]
mod capture;
use capture::*;
pub use state::{handle_engine_trigger, route_trigger_event};

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
