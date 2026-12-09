//! What each page asks the Engine for, and how the answer lands in the state.
//!
//! The pages never name an op. They ask the bridge to open a route once, and the
//! table here decides which Engine calls that costs. Every answer is mapped
//! defensively: the Engine states more than the Manager shows, and a field that
//! moves must not blank a page.

use std::sync::{mpsc, Arc, Mutex};

use manager_nsh::ComponentContext;
use serde_json::{json, Map, Value};

use crate::engine::Engine;

/// The page shapes live beside the loader: the loader fetches, `rows` narrows.
#[path = "data/rows.rs"]
pub(crate) mod rows;
pub use rows::sync_view;
use rows::*;
pub(crate) use rows::{array, text};

/// One Engine call and where its result goes in the state.
type Call = (&'static str, &'static str, Value);

/// route → the calls that page needs.
fn calls(route: &str) -> Vec<Call> {
    // One plugin's page: its manifest and its stored settings.
    if let Some(id) = route.strip_prefix("plugin/") {
        let mut out = vec![(
            "plugins.current",
            "plugins.settings.get",
            json!({ "id": id }),
        )];
        if id == "computer.mundus.dictation" || id == "com.kosmos.dictation" {
            out.push(("hex", "dictation.hex_status", json!({})));
        }
        return out;
    }
    match route {
        "devices" => vec![("sync", "get_sync_snapshot", json!({}))],
        "storage" => vec![
            ("backups", "manager.db_backups.list", json!({})),
            ("storage", "manager.data.storage", json!({})),
        ],
        "activity" => vec![(
            "usage",
            // `usage.analytics` is the Engine's own name for the daily trend
            // and the top apps; the page reads both from one answer.
            "usage.analytics",
            json!({ "range_days": 21, "top_apps_limit": 8 }),
        )],
        "integrations" => vec![("connectors", "integrations.list", json!({}))],
        // The server page owns the update card, so it reads the status too,
        // and the autostart switch on it: a setting read only where another
        // page asked for it is a switch that shows its default.
        "server" => vec![
            ("updates", "updater.status", json!({})),
            ("settings.autostart", "engine.autostart.get", json!({})),
        ],
        "plugins" => vec![
            ("plugins.catalog", "plugins.catalog", json!({})),
            ("plugins.installed", "plugins.list", json!({})),
            ("plugins.releases", "plugins.releases", json!({})),
            ("hex", "dictation.hex_status", json!({})),
        ],
        "models" => vec![("models", "models.list", json!({}))],
        "settings" => vec![
            ("settings", "engine.settings.get", json!({})),
            ("settings.autostart", "engine.autostart.get", json!({})),
        ],
        _ => Vec::new(),
    }
}

enum Job {
    Route(String),
    Rpc {
        key: String,
        op: String,
        params: Value,
        transform: Option<fn(Value) -> Value>,
        /// Ask pages to re-read themselves once the call is done (a download
        /// changes rows the call's own answer does not carry).
        reload: Vec<String>,
    },
}

/// Runs the table on one thread of its own: an Engine that is slow or absent
/// must never stall the window, and its answers arrive as `state` events.
#[derive(Clone)]
pub struct Loader {
    jobs: mpsc::Sender<Job>,
}

impl Loader {
    pub fn start(engine: Engine, context: ComponentContext, state: Arc<Mutex<Value>>) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            for job in queue {
                match job {
                    Job::Route(route) => {
                        note_pending(&context, &state, &route);
                        for (key, op, params) in calls(&route) {
                            run(&engine, &context, &state, key, op, params, None);
                        }
                        resend(&context, &state);
                    }
                    Job::Rpc {
                        key,
                        op,
                        params,
                        transform,
                        reload,
                    } => {
                        run(&engine, &context, &state, &key, &op, params, transform);
                        for route in reload {
                            for (key, op, params) in calls(&route) {
                                run(&engine, &context, &state, key, op, params, None);
                            }
                        }
                    }
                }
            }
        });
        Self { jobs }
    }

    /// Re-reads what a page shows. Called when the sidebar opens it.
    pub fn open(&self, route: &str) {
        let _ = self.jobs.send(Job::Route(route.to_owned()));
    }

    /// One call whose answer belongs back in the state (`key` is the path).
    pub fn call(&self, key: &str, op: &str, params: Value, transform: Option<fn(Value) -> Value>) {
        let _ = self.jobs.send(Job::Rpc {
            key: key.to_owned(),
            op: op.to_owned(),
            params,
            transform,
            reload: Vec::new(),
        });
    }

    /// A call after which `route` must be read again (downloads, restores).
    pub fn then_reload(&self, key: &str, op: &str, params: Value, route: &str) {
        self.then_reload_all(key, op, params, vec![route.to_owned()]);
    }

    /// A call after which multiple routes must be read again.
    pub fn then_reload_all(&self, key: &str, op: &str, params: Value, routes: Vec<String>) {
        let _ = self.jobs.send(Job::Rpc {
            key: key.to_owned(),
            op: op.to_owned(),
            params,
            transform: None,
            reload: routes,
        });
    }
}

/// Says «loading» where a page would otherwise read «nothing to show»: the
/// Engine's answer takes a moment, and a plugin's page has no other way to tell
/// that moment from a plugin it does not know.
fn note_pending(context: &ComponentContext, state: &Arc<Mutex<Value>>, route: &str) {
    let Some(id) = route.strip_prefix("plugin/") else {
        return;
    };
    let Ok(mut state) = state.lock() else {
        return;
    };
    write(
        &mut state,
        "plugins.current",
        json!({ "id": id, "manifest": Value::Null, "values": json!({}), "loading": true }),
    );
    context.emit("state", state.clone());
}

/// Sends the state once more, after the page that asked for it has mounted.
///
/// An answer to a fast Engine lands while the new page is still being built,
/// and that first `state` event is lost with the page it was aimed at: the page
/// then shows «nothing» even though the state holds the answer. A second send a
/// quarter of a second later reaches the page that is on screen by then.
fn resend(context: &ComponentContext, state: &Arc<Mutex<Value>>) {
    let context = context.clone();
    let state = Arc::clone(state);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let Ok(state) = state.lock() else {
            return;
        };
        context.emit("state", state.clone());
    });
}

fn run(
    engine: &Engine,
    context: &ComponentContext,
    state: &Arc<Mutex<Value>>,
    key: &str,
    op: &str,
    params: Value,
    transform: Option<fn(Value) -> Value>,
) {
    let answer = engine.rpc(op, params);
    let mut state = match state.lock() {
        Ok(state) => state,
        Err(_) => return,
    };
    match answer {
        Ok(data) => {
            apply(&mut state, key, data, transform);
            crate::log::append("manager", &format!("{op} ok -> {key}"));
        }
        Err(message) => {
            // Keep what the page shows: a failed refresh is not an empty page.
            tracing::warn!(op, error = %message, "engine call failed");
            crate::log::append("manager", &format!("{op} failed -> {key}: {message}"));
        }
    }
    // The page is told that this key has been asked, whatever the answer: a
    // skeleton that waited for a failed call would never go away.
    mark_read(&mut state, key);
    context.emit("state", state.clone());
}

/// `state.read.<key>` — the Engine has answered this key at least once this
/// session. Pages draw a skeleton until then, and their own data after: a read
/// that is still in flight must not look like «nothing here».
pub(crate) fn mark_read(state: &mut Value, key: &str) {
    let Some(object) = state.as_object_mut() else {
        return;
    };
    let read = object
        .entry("read".to_owned())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    if let Some(read) = read.as_object_mut() {
        read.insert(key.to_owned(), Value::Bool(true));
    }
}

/// Narrows one answer and writes it where the pages read it. Split out of `run`
/// so the mapping that reaches the state can be tested without an Engine.
pub(crate) fn apply(
    state: &mut Value,
    key: &str,
    answer: Value,
    transform: Option<fn(Value) -> Value>,
) {
    let mapped = match transform {
        Some(transform) => transform(answer),
        None => shape(key, answer),
    };
    write(state, key, mapped);
}

/// Writes `a.b` (or `a`) in the state. An answer that carries a piece of an
/// object merges into it: `engine.settings.get` must not drop the
/// `settings.autostart` another call already wrote.
fn write(state: &mut Value, path: &str, value: Value) {
    let Some(object) = state.as_object_mut() else {
        return;
    };
    let mut cursor = object;
    let mut parts = path.split('.').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            match value {
                Value::Object(fresh) => match cursor.get_mut(part) {
                    Some(Value::Object(existing)) => {
                        existing.extend(fresh);
                    }
                    _ => {
                        cursor.insert(part.to_owned(), Value::Object(fresh));
                    }
                },
                other => {
                    cursor.insert(part.to_owned(), other);
                }
            }
            return;
        }
        let entry = cursor
            .entry(part.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        cursor = entry.as_object_mut().expect("just made an object");
    }
}

/// The Engine's answer, narrowed to what the pages render.
fn shape(key: &str, data: Value) -> Value {
    // Plugins are shaped in a module of their own: nothing here knows them.
    if let Some(shaped) = crate::plugins::shape(key, &data) {
        return shaped;
    }
    match key {
        // `engine.autostart.get` answers `{available, enabled, reason}`; the
        // screen wants the switch's position, not the object it arrives in.
        // The Engine keeps no installed-app catalog here: the Apps page has
        // nothing to ask for and renders its empty state.
        "settings.autostart" => Value::Bool(
            data.pointer("/enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        "hex" => hex_status(&data),
        "models" => models(&data),
        "sync" => sync(&data),
        "connectors" => Value::Array(
            array(&data, &["/providers", "/data/providers"])
                .iter()
                .map(connector_row)
                .collect(),
        ),
        "backups" => Value::Array(
            array(&data, &["/backups", "/data/backups"])
                .iter()
                .map(backup_row)
                .collect(),
        ),
        "updates" => updates(&data),
        "usage" => usage(&data),
        "storage" => storage(&data),
        "settings" => settings(&data),
        _ => data,
    }
}

/// The whole sync surface: peers for the Devices page and the pairing requests
/// the modal shows on whatever page the user is on.
#[cfg(test)]
mod tests;
