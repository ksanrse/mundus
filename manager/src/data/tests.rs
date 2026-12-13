//! The mappings above, exercised on the answers a live Engine gave.

use serde_json::json;

use super::rows::size;
use super::{apply, shape, write};

#[test]
fn sizes_read_as_the_page_wants() {
    assert_eq!(size(940), "940 Б");
    assert_eq!(size(1_800_000_000), "1.8 ГБ");
    assert_eq!(size(24_500_000_000), "25 ГБ");
}

/// The Devices page reads its rows from `sync` and nowhere else: one catalog,
/// so an Engine without peers leaves an empty list rather than a second copy of
/// the devices that disagrees with the first.
#[test]
fn a_device_list_survives_an_engine_without_peers() {
    let sync = shape("sync", json!({ "running": false, "peers": [] }));
    assert_eq!(sync["peers"], json!([]));
    assert_eq!(sync["incoming"], json!([]));
}

#[test]
fn the_settings_call_reads_only_what_it_owns() {
    // `engine.settings.get` answers the usage-tracker switch; it says nothing
    // about autostart, so it must not write one.
    let settings = shape(
        "settings",
        json!({ "enabled": true, "usage_tracker": { "enabled": true } }),
    );
    assert_eq!(settings["telemetry"], true);
    assert!(settings.get("autostart").is_none());
}

/// Авто-отчёт о краше — второй флаг того же ответа: Engine присылает его из
/// настроек, и выключенный должен доехать до переключателя как `false`.
#[test]
fn the_settings_call_carries_the_auto_crash_switch() {
    let on = shape(
        "settings",
        json!({ "usage_tracker": { "enabled": true }, "auto_crash_report": true }),
    );
    assert_eq!(on["autoCrashReport"], true);
    let off = shape(
        "settings",
        json!({ "usage_tracker": { "enabled": true }, "auto_crash_report": false }),
    );
    assert_eq!(off["autoCrashReport"], false);
}

/// The route the `settings` page takes: the call lands under `settings.autostart`
/// and the switch reads it there. The Engine answers an object, the state holds
/// the position — an object would be truthy in JavaScript and pin the switch on.
#[test]
fn autostart_reaches_the_switch_as_a_boolean() {
    let mut state = json!({ "settings": { "autostart": false, "telemetry": false } });

    apply(
        &mut state,
        "settings.autostart",
        json!({ "available": true, "enabled": true, "reason": "registry" }),
        None,
    );
    assert_eq!(state["settings"]["autostart"], json!(true));

    apply(
        &mut state,
        "settings.autostart",
        json!({ "available": false, "enabled": false, "reason": "unsupported" }),
        None,
    );
    assert_eq!(state["settings"]["autostart"], json!(false));

    apply(
        &mut state,
        "settings.autostart",
        json!({ "available": true, "reason": "no value yet" }),
        None,
    );
    assert_eq!(state["settings"]["autostart"], json!(false));
}

/// Both calls land on `settings`, in either order: the page asks for the
/// settings object and for the autostart switch together, and neither answer
/// may wipe the other's field.
#[test]
fn the_two_settings_answers_do_not_wipe_each_other() {
    let mut state = json!({ "settings": { "autostart": true, "telemetry": false } });

    apply(
        &mut state,
        "settings",
        json!({ "enabled": true, "usage_tracker": { "enabled": true } }),
        None,
    );
    assert_eq!(state["settings"]["autostart"], json!(true));
    assert_eq!(state["settings"]["telemetry"], json!(true));

    // And a failed autostart call writes nothing: the switch keeps its last
    // known position instead of falling to a `false` from another answer.
    apply(
        &mut state,
        "settings.autostart",
        json!({ "available": true, "enabled": false, "reason": "registry" }),
        None,
    );
    assert_eq!(state["settings"]["autostart"], json!(false));
    assert_eq!(state["settings"]["telemetry"], json!(true));
}

#[test]
fn a_pairing_request_carries_who_is_asking() {
    let snapshot = json!({
        "running": true,
        "incoming_pairing_requests": [{
            "device_id": "d1",
            "device_name": "Мастерская",
            "platform": "windows",
            "app_version": "0.10.26",
        }],
        "peers": [{ "device_id": "d2", "device_name": "Pixel", "status": "online" }],
    });
    let sync = shape("sync", snapshot);
    assert_eq!(sync["incoming"][0]["name"], "Мастерская");
    assert_eq!(sync["incoming"][0]["id"], "d1");
    assert_eq!(sync["peers"][0]["status"], "online");
}

#[test]
fn updates_say_what_the_channel_offers() {
    let status = json!({
        "state": "available",
        "currentVersion": "0.10.26",
        "newVersion": "0.10.27",
        "canInstall": true,
        "percent": 0,
    });
    let updates = shape("updates", status);
    assert_eq!(updates["newVersion"], "0.10.27");
    assert_eq!(updates["canInstall"], true);
    assert_eq!(updates["deferred"], false, "nothing skipped yet");
}

/// «Пропустить» откладывает установку до выхода Engine: строка это говорит, а
/// диалог запуска на этой версии больше не появляется.
#[test]
fn a_skipped_update_says_so() {
    let skipped = shape(
        "updates",
        json!({
            "state": "available",
            "currentVersion": "0.10.26",
            "newVersion": "0.10.27",
            "deferred": true,
        }),
    );
    assert_eq!(skipped["deferred"], true);
    assert_eq!(
        skipped["state"], "available",
        "the update is still on offer"
    );
}

/// `engine.settings.get` carries the update channel; a file that predates it
/// reads as stable, not as an empty switch.
#[test]
fn settings_carry_the_update_channel_and_default_to_stable() {
    let saved = shape("settings", json!({ "update_channel": "nightly" }));
    assert_eq!(saved["updateChannel"], "nightly");
    let older = shape("settings", json!({ "usage_tracker": { "enabled": true } }));
    assert_eq!(older["updateChannel"], "stable");
}

#[test]
fn writing_a_path_creates_the_objects_above_it() {
    let mut state = json!({ "engine": { "status": "running" } });
    write(&mut state, "settings.autostart", json!(true));
    assert_eq!(state["settings"]["autostart"], true);
    assert_eq!(state["engine"]["status"], "running");
}

#[test]
fn storage_parts_keep_the_engines_cleanable_verdict() {
    let storage = shape(
        "storage",
        json!({
            "categories": [
                { "id": "logs", "label": "Журналы", "bytes": 10, "cleanable": true },
                { "id": "database", "label": "База данных", "bytes": 20, "cleanable": false }
            ]
        }),
    );
    let find = |id: &str| {
        storage["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(find("logs")["cleanable"], true);
    assert_eq!(find("database")["cleanable"], false);
}

#[test]
fn settings_carry_the_backup_retention_count() {
    let saved = shape("settings", json!({ "backup_retention_count": 10 }));
    assert_eq!(saved["backupRetentionCount"], 10);
    let older = shape("settings", json!({}));
    assert_eq!(older["backupRetentionCount"], 7);
}
