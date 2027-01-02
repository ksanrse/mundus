//! What each page asks the Engine for, and how the answer lands in the state.
//!
//! The pages never name an op. They ask the bridge to open a route once, and the
//! table here decides which Engine calls that costs. Every answer is mapped
//! defensively: the Engine states more than the Manager shows, and a field that
//! moves must not blank a page.

use std::sync::{mpsc, Arc, Mutex};

use crate::events::Events;
use serde_json::{json, Map, Value};

use crate::engine::Engine;

/// The page shapes live beside the loader: the loader fetches, `rows` narrows.
#[path = "data/rows.rs"]
pub(crate) mod rows;
pub use rows::sync_view;
use rows::*;

/// One Engine call and where its result goes in the state.
type Call = (&'static str, &'static str, Value);

/// route → the calls that page needs.
///
/// The Activity page has no row here: what it reads depends on the period the
/// person picked, so the page asks for it (`activity.load`) instead of the
/// route table guessing a default and the read happening twice.
fn calls(route: &str) -> Vec<Call> {
    match route {
        "devices" => vec![
            ("sync", "sync.snapshot", json!({})),
            ("syncPolicy", "sync.policy.get", json!({})),
            ("registry", "devices.snapshot", json!({})),
        ],
        "storage" => vec![
            ("backups", "manager.db_backups.list", json!({})),
            ("storage", "manager.data.storage", json!({})),
        ],
        // The server page owns the update card, so it reads the status too,
        // and the autostart switch on it: a setting read only where another
        // page asked for it is a switch that shows its default.
        "server" => vec![
            ("updates", "updater.status", json!({})),
            ("settings.autostart", "engine.autostart.get", json!({})),
        ],
        "settings" => vec![
            ("settings", "engine.settings.get", json!({})),
            ("settings.autostart", "engine.autostart.get", json!({})),
        ],
        "connectors" | "sources" => vec![("connectors", "connectors.auth.status", json!({}))],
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
    /// The Activity page's read: the instants it asked for, and the period's
    /// own name, which the page draws its pills from.
    Activity {
        period: String,
        from_ms: i64,
        to_ms: i64,
    },
    /// One application's runs, sliced from the last activity read.
    ActivityApp {
        id: String,
    },
}

/// Runs the table on one thread of its own: an Engine that is slow or absent
/// must never stall the window, and its answers arrive as `state` events.
#[derive(Clone)]
pub struct Loader {
    jobs: mpsc::Sender<Job>,
}

impl Loader {
    pub fn start(engine: Engine, context: Events, state: Arc<Mutex<Value>>) -> Self {
        let (jobs, queue) = mpsc::channel::<Job>();
        std::thread::spawn(move || {
            // The last activity read lives on this thread: the drilldown is a
            // slice of it, so opening an app costs no Engine call, and nothing
            // of it ever lands on the UI thread.
            let mut activity = crate::activity::Cache::default();
            for job in queue {
                match job {
                    Job::Route(route) => {
                        for (key, op, params) in calls(&route) {
                            run(
                                &engine,
                                &context,
                                &state,
                                Run {
                                    key,
                                    op,
                                    params,
                                    transform: None,
                                },
                            );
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
                        run(
                            &engine,
                            &context,
                            &state,
                            Run {
                                key: &key,
                                op: &op,
                                params,
                                transform,
                            },
                        );
                        for route in reload {
                            for (key, op, params) in calls(&route) {
                                run(
                                    &engine,
                                    &context,
                                    &state,
                                    Run {
                                        key,
                                        op,
                                        params,
                                        transform: None,
                                    },
                                );
                            }
                        }
                    }
                    Job::Activity {
                        period,
                        from_ms,
                        to_ms,
                    } => {
                        let range = crate::activity::Range::new(from_ms, to_ms);
                        let value = activity.reload(&engine, &period, &range);
                        publish_activity(&context, &state, value);
                    }
                    Job::ActivityApp { id } => {
                        context.emit("activity", activity.detail(&id));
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

    /// The Activity page's read for the range it asked for.
    pub fn activity(&self, period: &str, from_ms: i64, to_ms: i64) {
        let _ = self.jobs.send(Job::Activity {
            period: period.to_owned(),
            from_ms,
            to_ms,
        });
    }

    /// One application's runs, from the last activity read.
    pub fn activity_app(&self, id: &str) {
        let _ = self.jobs.send(Job::ActivityApp { id: id.to_owned() });
    }
}

/// Lands one activity answer in the state and tells the pages: the read is one
/// key, so the page draws its skeleton until `read.activity` arrives.
fn publish_activity(context: &Events, state: &Arc<Mutex<Value>>, value: Value) {
    let Ok(mut state) = state.lock() else {
        return;
    };
    write(&mut state, "activity", value);
    mark_read(&mut state, "activity");
    context.emit("state", state.clone());
}

/// Sends the state once more, after the page that asked for it has mounted.
///
/// An answer to a fast Engine lands while the new page is still being built,
/// and that first `state` event is lost with the page it was aimed at: the page
/// then shows «nothing» even though the state holds the answer. A second send a
/// quarter of a second later reaches the page that is on screen by then.
fn resend(context: &Events, state: &Arc<Mutex<Value>>) {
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

/// One call as the loader runs it: the Engine operation, the state path its
/// answer lands on, and the mapping that narrows it.
struct Run<'a> {
    key: &'a str,
    op: &'a str,
    params: Value,
    transform: Option<fn(Value) -> Value>,
}

fn run(engine: &Engine, context: &Events, state: &Arc<Mutex<Value>>, call: Run<'_>) {
    let Run {
        key,
        op,
        params,
        transform,
    } = call;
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
    match key {
        // `engine.autostart.get` answers `{available, enabled, reason}`; the
        // screen wants the switch's position, not the object it arrives in.
        "settings.autostart" => Value::Bool(
            data.pointer("/enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        "sync" => sync(&data),
        "syncPolicy" => sync_policy(&data),
        "registry" => registry(&data),
        "backups" => Value::Array(
            array(&data, &["/backups", "/data/backups"])
                .iter()
                .map(backup_row)
                .collect(),
        ),
        "updates" => updates(&data),
        "storage" => storage(&data),
        "settings" => settings(&data),
        "connectors" => connectors_map(data),
        _ => data,
    }
}

/// Convert `connectors.auth.status` (`{ connectors: [{ id, connected, ... }] }`)
/// into the `{ [id]: { connected, ... } }` map pages read.
pub(crate) fn connectors_map(data: Value) -> Value {
    let mut map = Map::new();
    if let Some(items) = data.get("connectors").and_then(Value::as_array) {
        for item in items {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                map.insert(id.to_owned(), item.clone());
            }
        }
    }
    Value::Object(map)
}

/// The whole sync surface: peers for the Devices page and the pairing requests
/// the modal shows on whatever page the user is on.
#[cfg(test)]
mod tests;
