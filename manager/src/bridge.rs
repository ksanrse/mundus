//! The Manager's bridge to the pages: `manager.bridge` in TSX.
//!
//! The pages own no truth. They send commands, this side runs them against the
//! Engine and pushes the whole state back — the same shape Atlas uses, with the
//! Engine as the only source of facts.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{App, Window};
use manager_nsh::{ComponentContext, NativeComponent};
use serde_json::{json, Value};

use crate::boot;
use crate::data::Loader;
use crate::engine::{self, Engine};

#[path = "bridge_snapshot.rs"]
mod snapshot;
pub use snapshot::data_directory;
use snapshot::snapshot;

/// Which page the sidebar is on. The pages ask for it and mirror what we say.
const ROUTES: [&str; 9] = [
    "server",
    "plugins",
    "models",
    "integrations",
    "storage",
    "activity",
    "devices",
    "browser",
    "settings",
];

/// Routes whose data keeps moving while a job runs (a download, an update):
/// the page is re-read until the job says it is done.
const FOLLOW: [&str; 0] = [];

pub struct ManagerBridge {
    context: ComponentContext,
    /// Shared with the Engine poller thread, which writes what it reads.
    state: Arc<Mutex<Value>>,
    route: String,
    loader: Option<Loader>,
    started: bool,
}

impl ManagerBridge {
    pub fn new(context: ComponentContext) -> Self {
        let state = Arc::new(Mutex::new(snapshot()));
        // The Engine is the only source of facts, so it is watched from the
        // moment the pages create this component — not from the first frame:
        // a hidden or offscreen window may never draw one, and the pages would
        // then sit on their demo values.
        let engine = Engine::new(engine::data_dir());
        engine::watch(engine.clone(), context.clone(), state.clone());
        let loader = Loader::start(engine, context.clone(), state.clone());
        // `MUNDUS_MANAGER_ROUTE` opens one page at start: a screenshot run
        // reaches any page without moving the pointer.
        let route = std::env::var("MUNDUS_MANAGER_ROUTE")
            .ok()
            .filter(|route| is_route(route))
            .unwrap_or_else(|| "server".to_owned());
        loader.open(&route);
        if route != "server" {
            // The pages start on the Server and follow their own history, so
            // they are told to open this one — after their handlers are
            // attached, and without waiting for a frame an offscreen window
            // may never draw.
            let context = context.clone();
            let asked = route.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(600));
                context.emit("navigate", json!({ "route": asked }));
            });
        }
        // The sidebar lists installed plugins on every page, not only on the
        // one that installs them, so that is read from the start.
        loader.open("plugins");
        // The global hotkey is the Engine's; this window only mirrors what it
        // reports, so closing the pages leaves the key working.
        crate::hotkey_view::attach(context.clone());
        Self {
            context,
            state,
            route,
            loader: Some(loader),
            started: false,
        }
    }

    fn publish(&self) {
        let hotkey = crate::hotkey_view::status();
        let state = {
            let mut state = self.state.lock().expect("the state lock");
            if let Some(object) = state.as_object_mut() {
                object.insert("hotkey".into(), hotkey);
            }
            state.clone()
        };
        self.context.emit("state", state);
    }

    /// Walks one `a.b` path of the state and writes what the page asked for.
    fn set(&mut self, path: &str, value: Value) {
        let mut state = self.state.lock().expect("the state lock");
        let mut cursor = &mut *state;
        for part in path.split('.').collect::<Vec<_>>() {
            if !cursor.is_object() {
                return;
            }
            cursor = cursor
                .as_object_mut()
                .expect("an object above")
                .entry(part)
                .or_insert(Value::Null);
        }
        *cursor = value;
    }

    fn status(&mut self, status: &str) {
        self.set("engine.status", json!(status));
        self.publish();
    }

    /// Runs one Engine lifecycle step on its own thread and publishes what came
    /// of it: a step that fails says nothing about the Engine itself, so the
    /// status falls back to what the poller will report.
    fn engine_step(
        &self,
        step: impl FnOnce() -> Result<(), String> + Send + 'static,
        done: &'static str,
    ) {
        let state = Arc::clone(&self.state);
        let context = self.context.clone();
        std::thread::spawn(move || {
            let outcome = step();
            if let Err(error) = &outcome {
                tracing::warn!(error = %error, "engine lifecycle step failed");
            }
            if let Ok(mut state) = state.lock() {
                if let Some(engine) = state.get_mut("engine").and_then(Value::as_object_mut) {
                    let status = if outcome.is_ok() { done } else { "unreachable" };
                    engine.insert("status".into(), json!(status));
                }
                context.emit("state", state.clone());
            }
        });
    }

    fn id(args: &Value) -> String {
        args.get("id")
            .or_else(|| args.get("value"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    /// Re-reads a page every couple of seconds for as long as the job runs, so
    /// a download shows progress instead of a frozen row.
    fn follow(&self, route: &str, loader: Loader, state: Arc<Mutex<Value>>) {
        let route = route.to_owned();
        std::thread::spawn(move || {
            for _ in 0..300 {
                std::thread::sleep(Duration::from_secs(2));
                loader.open(&route);
                let busy = is_busy(&route, &state);
                if !busy {
                    return;
                }
            }
        });
    }
}

/// A pairing ticket is opaque: the Engine answers a string or an object, and
/// the page shows whatever came back as text.
fn ticket(value: Value) -> Value {
    match value {
        Value::String(ticket) => json!(ticket),
        Value::Null => json!(""),
        other => json!(other.to_string()),
    }
}

/// A page the sidebar can open: one of the listed routes, or a plugin's own.
fn is_route(route: &str) -> bool {
    ROUTES.contains(&route) || route.starts_with("plugin/")
}

/// Whether a page still has something in flight.
fn is_busy(route: &str, state: &Arc<Mutex<Value>>) -> bool {
    let state = match state.lock() {
        Ok(state) => state,
        Err(_) => return false,
    };
    match route {
        "server" => {
            let percent = state["updates"]["percent"].as_f64().unwrap_or(0.0);
            let downloading = state["updates"]["state"]
                .as_str()
                .is_some_and(|state| state == "downloading");
            downloading && percent < 100.0
        }
        _ => false,
    }
}

impl NativeComponent for ManagerBridge {
    fn render(&mut self, _window: &mut Window, _cx: &mut App) -> Option<gpui::AnyElement> {
        if !self.started {
            self.started = true;
            // Re-send the snapshot once the page has its handlers attached.
            self.publish();
        }
        None
    }

    fn set_prop(&mut self, name: &str, value: Option<&Value>, _w: &mut Window, _cx: &mut App) {
        if name != "route" {
            return;
        }
        let route = value
            .and_then(Value::as_str)
            .filter(|route| is_route(route))
            .unwrap_or("server");
        self.route = route.to_owned();
        let route = self.route.clone();
        crate::log::append("manager", &format!("route {route}"));
        if let Some(loader) = &self.loader {
            loader.open(&route);
        }
        if FOLLOW.contains(&route.as_str()) {
            if let (Some(loader), true) = (&self.loader, is_busy(&route, &self.state)) {
                self.follow(&route, loader.clone(), self.state.clone());
            }
        }
        self.context.emit("navigate", json!({ "route": route }));
    }

    /// A plugin's own page, `plugin/<id>`: the id is the plugin's, so the
    /// route is built rather than listed.
    fn command(&mut self, name: &str, args: &Value, window: &mut Window, cx: &mut App) {
        let Some(loader) = self.loader.clone() else {
            return;
        };
        let flag = args.get("value").and_then(Value::as_bool).unwrap_or(false);
        match name {
            // The Engine's lifetime, off the UI thread. The pages ask for a
            // confirmation first; nothing is assumed here, the poller reports.
            "server.start" => {
                self.status("starting");
                self.engine_step(boot::ensure_engine, "running");
            }
            "server.stop" => {
                self.status("stopping");
                self.engine_step(boot::stop_engine, "stopped");
            }
            // Stop, then start again: the Engine answers `--shutdown` before its
            // core is gone, and `stop_engine` waits for the health surface to go
            // quiet, so the two run in this order, not racing.
            "server.restart" => {
                self.status("stopping");
                self.engine_step(
                    || boot::stop_engine().and_then(|()| boot::ensure_engine()),
                    "running",
                );
            }

            // Pairing decisions (KOS-369): the Engine closes the handshake.
            "sync.accept" => loader.then_reload(
                "sync",
                "accept_pairing",
                json!({ "device_id": Self::id(args) }),
                "devices",
            ),
            "sync.decline" => loader.then_reload(
                "sync",
                "decline_pairing",
                json!({ "device_id": Self::id(args) }),
                "devices",
            ),
            // The code this computer shows: the Engine escalates the bind to a
            // LAN-reachable ticket only when asked for one.
            "pairing.code" => {
                loader.call("sync.ownCode", "show_pairing_code", json!({}), Some(ticket))
            }
            "connect.code" => loader.then_reload(
                "sync",
                "connect_with_pairing_code",
                json!({ "pairing_code": Self::id(args) }),
                "devices",
            ),
            "device.unlink" => loader.then_reload(
                "sync",
                "disconnect_peer",
                json!({ "device_id": Self::id(args) }),
                "devices",
            ),

            // Backups: create, then restore the one the user picked.
            "backups.create" => {
                loader.then_reload("storage", "manager.db_backups.create", json!({}), "storage")
            }
            "backups.restore" => loader.then_reload(
                "storage",
                "manager.db_backups.restore",
                json!({ "backup_id": Self::id(args) }),
                "storage",
            ),

            // Updates: status is read, the download and the install need a
            // click each — nothing downloads behind the user's back.
            "updates.check" => loader.then_reload("updates", "updater.check", json!({}), "server"),
            "updates.download" => {
                loader.then_reload("updates", "updater.download", json!({}), "server");
                self.follow("server", loader.clone(), self.state.clone());
            }
            "updates.install" => {
                loader.then_reload("updates", "updater.install", json!({}), "server")
            }
            // «Обновить сейчас» из сообщения о запуске: скачать (если ещё нет)
            // и поставить одним нажатием — прогресс виден в той же карточке.
            "updates.installNow" => {
                loader.then_reload("updates", "updater.apply", json!({}), "server");
                self.follow("server", loader.clone(), self.state.clone());
            }
            // «Пропустить»: установка при выходе, а не сейчас. Сообщение уходит
            // само — состояние приходит с `deferred: true`.
            "updates.skip" => loader.then_reload("updates", "updater.skip", json!({}), "server"),

            // Switches the Engine owns: ask it, then show what it says.
            "settings.autostart" => loader.then_reload(
                "settings.autostart",
                "engine.autostart.set",
                json!({ "enabled": flag }),
                "settings",
            ),
            "settings.telemetry" => loader.then_reload(
                "settings",
                "engine.settings.set",
                json!({ "usage_tracker_enabled": flag }),
                "settings",
            ),
            // Авто-отчёт о краше: ручной «Сообщить об ошибке» от этого не
            // зависит, выключается только автоматическая отправка.
            "settings.autoCrashReport" => loader.then_reload(
                "settings",
                "engine.settings.set",
                json!({ "auto_crash_report": flag }),
                "settings",
            ),
            // Канал обновлений: Engine перечитывает ленту сразу, поэтому после
            // записи настройки обновляется и карточка обновлений.
            "settings.updateChannel" => {
                let channel = if flag { "nightly" } else { "stable" };
                loader.then_reload(
                    "settings",
                    "engine.settings.set",
                    json!({ "update_channel": channel }),
                    "settings",
                );
                loader.open("server");
            }

            // Connectors: the Engine syncs them; the Manager only asks.
            "connectors.syncNow" => loader.then_reload(
                "connectors",
                "integrations.sync_now",
                json!({}),
                "integrations",
            ),

            // Отчёт об ошибке или идее: логи собирает Engine, поэтому ответ
            // приходит в диалог, а не в страницу (`state.report`).
            "report.submit" => {
                crate::report::submit(self.context.clone(), Arc::clone(&self.state), args)
            }
            "report.dismiss" => crate::report::dismiss(&self.context, &self.state),

            // The rest of the page's presses move it, not the Engine.
            "connect.open" => self.context.emit("navigate", json!({ "route": "devices" })),

            // Plugins: the Engine installs from the catalog and keeps the
            // settings, so every one of these is a call and a re-read.
            // A download is one blocking call: the row it was pressed on says
            // so from the state while it waits, so an install is watched —
            // running, then why it failed.
            "plugins.install" | "plugins.remove" | "plugins.launch" => {
                let id = Self::id(args);
                let mut routes = vec!["plugins".to_owned()];
                if self.route == "plugin/computer.mundus.dictation" {
                    routes.push(self.route.clone());
                }
                let params = json!({ "id": id });
                if name == "plugins.install" {
                    loader.then_reload_all_watched(
                        "plugins.installed",
                        name,
                        params,
                        routes,
                        "plugins.installs",
                        &id,
                    );
                } else {
                    loader.then_reload_all("plugins.installed", name, params, routes);
                }
            }
            "hex.selectModel" => loader.then_reload_all(
                "hex",
                "dictation.hex_select_model",
                json!({ "model": Self::id(args) }),
                vec![
                    "plugin/computer.mundus.dictation".to_owned(),
                    "models".to_owned(),
                ],
            ),
            "hex.setLaunchOnLogin" => loader.call(
                "hex",
                "dictation.hex_set_launch_on_login",
                json!({ "enabled": flag }),
                None,
            ),
            "hex.setShowDockIcon" => loader.call(
                "hex",
                "dictation.hex_set_show_dock_icon",
                json!({ "enabled": flag }),
                None,
            ),
            "hex.setShowMenuBarIcon" => loader.call(
                "hex",
                "dictation.hex_set_show_menu_bar_icon",
                json!({ "enabled": flag }),
                None,
            ),
            "hex.openSettings" => loader.then_reload(
                "hexAction",
                "dictation.hex_open_settings",
                json!({ "pane": args.get("pane").and_then(Value::as_str).unwrap_or("settings") }),
                "plugin/computer.mundus.dictation",
            ),
            "models.delete" => loader.then_reload_all(
                "models",
                "models.delete",
                json!({ "id": Self::id(args) }),
                vec![
                    "models".to_owned(),
                    "plugin/computer.mundus.dictation".to_owned(),
                ],
            ),
            // A page whose answer never came asks for it again.
            "route.reload" => loader.open(&self.route),
            // The page that sent this is the plugin's own (`plugin/<id>`).
            "plugins.set" => loader.then_reload(
                "plugins.current",
                "plugins.settings.set",
                json!({
                    "id": Self::id(args),
                    "values": args.get("values").cloned().unwrap_or_else(|| json!({})),
                }),
                &self.route.clone(),
            ),

            // The window's bar and its sidebar: a press there moves the window,
            // which the host has to start itself (`chrome::start_move`).
            "window.drag" => crate::chrome::start_move(window, cx),
            // The settings page asks for a combination; the Engine's hook reads
            // the next press. A cancel leaves the stored hotkey as it was.
            "hotkey.capture" => {
                crate::hotkey_view::capture();
                self.publish();
            }
            "hotkey.cancel" => {
                crate::hotkey_view::cancel();
                self.publish();
            }
            // macOS keeps the grant in the Input Monitoring pane; the page
            // cannot open it, so the Manager does — and asks the Engine for the
            // access again, because a row appears there only after the app that
            // holds the tap requests it.
            "hotkey.settings" => {
                crate::hotkey_view::request_access();
                // Windows has no pane to open: its hotkey is a hook, not a
                // permission, so the request alone is the whole job.
                #[cfg(target_os = "macos")]
                {
                    const INPUT_MONITORING: &str = concat!(
                        "x-apple.systempreferences:",
                        "com.apple.preference.security?Privacy_ListenEvent"
                    );
                    let _ = std::process::Command::new("open")
                        .arg(INPUT_MONITORING)
                        .spawn();
                }
            }
            _ => {}
        }
    }
}
