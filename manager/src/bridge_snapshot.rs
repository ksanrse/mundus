use serde_json::{json, Value};

/// What the pages see before the Engine answers. Every field is overwritten by
/// the first poll or page load.
pub(super) fn snapshot() -> Value {
    json!({
        // Nothing has been answered yet: every page draws a skeleton until its
        // own key arrives, rather than the empty states below.
        "read": {},
        "engine": {
            "status": "unreachable",
            "version": "",
            "channel": "production",
            // A port appears when an Engine answers; the default Engine port is
            // not a fact the Manager may state.
            "port": 0,
        },
        "client": { "name": hostname() },
        // The product version is the Engine's to report; the crate's own version
        // never stands in for it.
        "product": { "bundleId": crate::identity::BUNDLE_ID },
        "sync": { "running": false, "incoming": [], "peers": [] },
        // The global hotkey: the Engine's, reported by it, because the Engine is
        // the process that outlives this window.
        "hotkey": {
            "running": false,
            "listenAccess": true,
            "capturing": false,
            "held": [],
        },
        "hex": Value::Null,
        "models": {
            "root": "",
            "totalBytes": 0,
            "totalSize": "",
            "formats": [],
            "models": [],
        },
        "usage": { "todayMinutes": 0, "weekMinutes": 0, "top": [] },
        "storage": { "dataDir": data_directory(), "size": "" },
        "backups": [],
        "connectors": [],
        // Until the Engine answers: nothing to install, nothing installed. The
        // page reads these two as "не удалось получить список".
        "plugins": {
            "catalog": { "available": [], "stale": false, "url": "" },
            "installed": [],
            "current": null,
        },
        "updates": {
            "state": "idle",
            "currentVersion": "",
            "newVersion": "",
            "channel": "",
            "canInstall": false,
            "installSupported": false,
            "percent": 0.0,
            "deferred": false,
        },
        "settings": {
            "autostart": false,
            "telemetry": false,
            "autoCrashReport": true,
            "updateChannel": "stable",
        },
    })
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Этот компьютер".into())
}

/// Where the Engine keeps its data, resolved the way the Engine resolves it, so
/// the storage page names the same directory a running Engine writes to.
pub fn data_directory() -> String {
    crate::engine::data_home()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default()
}
