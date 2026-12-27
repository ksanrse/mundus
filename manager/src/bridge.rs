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
use snapshot::snapshot;

#[path = "bridge_helpers.rs"]
mod helpers;
use helpers::{is_busy, ticket};

/// Which page the sidebar is on. The pages ask for it and mirror what we say.
const ROUTES: &[&str] = &[
    "server",
    "sources",
    "storage",
    "activity",
    "devices",
    "settings",
    "connectors",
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
        // Every page's data is read once at start, in the background, so a
        // page opened later finds its answer already in the state instead of a
        // skeleton while the Engine answers again.
        for other in ROUTES {
            if *other != route {
                loader.open(other);
            }
        }
        // Which connectors hold a key — never the keys themselves.
        loader.call("connectors", "connectors.auth.status", json!({}), None);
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
        Self {
            context,
            state,
            route,
            loader: Some(loader),
            started: false,
        }
    }

    fn publish(&self) {
        let state = {
            let state = self.state.lock().expect("the state lock");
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

    /// Opens a link outside the app, with the OS's own handler.
    fn open_link(url: &str) {
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
        }
        #[cfg(target_os = "macos")]
        {
            let _ = std::process::Command::new("open").arg(url).spawn();
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let _ = std::process::Command::new("xdg-open").arg(url).spawn();
        }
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

/// A page the sidebar can open: one of the listed routes.
fn is_route(route: &str) -> bool {
    ROUTES.contains(&route)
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

    /// One press from a page: an Engine operation, or a move of the window.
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
                "sync.pair.accept",
                json!({ "device_id": Self::id(args) }),
                "devices",
            ),
            "sync.decline" => loader.then_reload(
                "sync",
                "sync.pair.decline",
                json!({ "device_id": Self::id(args) }),
                "devices",
            ),
            // The code this computer shows: the Engine escalates the bind to a
            // LAN-reachable ticket only when asked for one, so the ask carries
            // the all-interfaces bind the kernel requires explicitly.
            "pairing.code" => loader.call(
                "sync.ownCode",
                "sync.pair.show",
                json!({ "bind": "all_interfaces" }),
                Some(ticket),
            ),
            "connect.code" => loader.then_reload(
                "sync",
                "sync.pair.connect",
                json!({ "pairing_code": Self::id(args), "bind": "all_interfaces" }),
                "devices",
            ),
            "device.unlink" => loader.then_reload(
                "sync",
                "sync.disconnect",
                json!({ "device_id": Self::id(args) }),
                "devices",
            ),
            "sync.policy.set" => loader.then_reload(
                "syncPolicy",
                "sync.policy.set",
                json!({
                    "profileId": args["profileId"].clone(),
                    "name": args["name"].clone(),
                    "active": args["active"].clone(),
                    "expectedRevision": args["expectedRevision"].clone(),
                    "rules": args["rules"].clone(),
                }),
                "devices",
            ),
            "device.disable" => loader.then_reload(
                "registry",
                "devices.disable",
                json!({ "target_device_id": Self::id(args) }),
                "devices",
            ),

            // A paired node's status, asked through the LOCAL node's P2P
            // relay — not through the Engine, which carries no management
            // slice. The answer lands in `state.nodeStatus`.
            "node.status" => crate::node::ask_status(&self.context, &self.state, Self::id(args)),

            // The other remote management families (mgmt-ops contract v2): the
            // same relay as node.status, commands named after the CLI commands
            // (the list is crate::node::COMMANDS); answer lands in `state.nodeOp`.
            name if crate::node::COMMANDS.contains(&name) => {
                crate::node::ask(&self.context, &self.state, name, args)
            }
            // The local connector runtime (/v1/connectors routes, PR #385): the
            // answer lands in `state.connectorOp` ({command, id?, ok, data|error}).
            name if crate::connectors::COMMANDS.contains(&name) => {
                crate::connectors::ask(&self.context, &self.state, name, args)
            }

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
            // «Очистить» в «Хранилище»: страница спросила подтверждение,
            // здесь — только вызов и перезагрузка состояния.
            "storage.clean" => loader.then_reload(
                "storage",
                "manager.data.clean",
                json!({ "id": Self::id(args) }),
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
            "settings.appIcon" => {
                crate::icon::handle_app_icon_command(args, &self.state, &self.context);
            }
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
            // Сколько снимков базы держать: настройка Engine, после смены
            // ротация применяется сразу, обе вкладки перезагружаем.
            "settings.backupRetention" => {
                let count = args.get("value").and_then(Value::as_u64).unwrap_or(7);
                loader.then_reload(
                    "settings",
                    "engine.settings.set",
                    json!({ "backup_retention_count": count }),
                    "settings",
                );
                self.follow("storage", loader.clone(), self.state.clone());
            }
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

            // Отчёт об ошибке или идее: логи собирает Engine, поэтому ответ
            // приходит в диалог, а не в страницу (`state.report`).
            "report.submit" => {
                crate::report::submit(self.context.clone(), Arc::clone(&self.state), args)
            }
            "report.dismiss" => crate::report::dismiss(&self.context, &self.state),

            // The rest of the page's presses move it, not the Engine.
            "connect.open" => self.context.emit("navigate", json!({ "route": "devices" })),

            // A page whose answer never came asks for it again.
            "route.reload" => loader.open(&self.route),

            // The Activity page owns the local calendar — the range is the two
            // instants it derived from its own `Date` — and the read of them is
            // the loader's, on its own thread, one page of one UTC day at a
            // time. Nothing of a month of spans passes through the UI thread.
            "activity.load" => {
                let period = match args.get("period").and_then(Value::as_str) {
                    Some("week") => "week",
                    Some("month") => "month",
                    Some("year") => "year",
                    Some("all") => "all",
                    _ => "today",
                };
                // A press without instants is a broken press, not a default:
                // the loader refuses the empty range and the page says why.
                let instant =
                    |key: &str| args.get(key).and_then(Value::as_f64).unwrap_or_default() as i64;
                loader.activity(period, instant("fromMs"), instant("toMs"));
            }
            // One app's runs, sliced from the read already in memory.
            "activity.app" => loader.activity_app(&Self::id(args)),

            // The window's bar and its sidebar: a press there moves the window,
            // which the host has to start itself (`chrome::start_move`).
            "window.drag" => crate::chrome::start_move(window, cx),
            // The burger's system commands: the window's own controls, the same
            // ones the macOS menu binds (menu.rs).
            "window.minimize" => window.minimize_window(),
            "window.close" => crate::lifecycle::request_close(window, cx),
            "app.quit" => crate::lifecycle::quit_gui(cx),
            // The connector store's «Подключить»: the key goes to the Engine's
            // local store and the status is read back (never the key).
            "connector.auth" => {
                loader.call(
                    "connectors",
                    "connectors.auth.set",
                    json!({
                        "id": Self::id(args),
                        "key": args.get("key").and_then(Value::as_str).unwrap_or(""),
                    }),
                    None,
                );
                loader.call("connectors", "connectors.auth.status", json!({}), None);
            }
            // The dialog's «Проверить»: the key goes to the Engine, which asks the
            // service; the answer lands in the state as `connectors.check` and
            // carries the nonce back, never the key.
            "connector.auth.check" => {
                loader.call(
                    "connectors.check",
                    "connectors.auth.check",
                    json!({
                        "id": Self::id(args),
                        "key": args.get("key").and_then(Value::as_str).unwrap_or(""),
                        "nonce": args.get("nonce").cloned().unwrap_or(Value::Null),
                    }),
                    None,
                );
            }
            // A link out of the app (where a service's key is taken): the OS
            // opens it, the app never embeds a browser.
            "link.open" => {
                if let Some(url) = args.get("url").and_then(Value::as_str) {
                    if url.starts_with("https://") || url.starts_with("http://") {
                        Self::open_link(url);
                    }
                }
            }
            _ => {}
        }
    }
}
