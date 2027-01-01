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
        "syncPolicy": { "profileId": "", "revision": 0, "name": "", "active": false, "rules": [] },
        "registry": { "localDeviceId": "", "devices": [] },
        // The Activity page asks for its period itself, so this is a shape and
        // not a number: the page draws its skeleton until `read.activity`
        // arrives, and the bounds are the ones the read replaced.
        "activity": {
            "period": "today",
            "fromMs": 0,
            "toMs": 0,
            "activeMs": 0,
            "idleMs": 0,
            "apps": [],
            "warning": Value::Null,
            "error": Value::Null,
        },
        "storage": { "size": "" },
        "backups": [],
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
            "backupRetentionCount": 7,
            "appIcon": crate::icon::saved_app_icon(),
        },
        "obsidianImport": crate::obsidian_import::initial_state(),
    })
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Этот компьютер".into())
}
