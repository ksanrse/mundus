#![allow(clippy::unwrap_used)]

pub(super) fn setup_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
    )
    .unwrap();
    crate::open::init_schema(&conn).unwrap();
    conn
}

pub(super) fn make_tracked_app(id: &str) -> TrackedApp {
    TrackedApp {
        id: id.to_string(),
        platform: "windows".to_string(),
        exe_path: r"C:\\Apps\\Demo\\demo.exe".to_string(),
        normalized_exe_path: r"c:\\apps\\demo\\demo.exe".to_string(),
        process_name: "demo.exe".to_string(),
        display_name: Some("Demo App".to_string()),
        publisher: Some("Demo Corp".to_string()),
        icon_ref: None,
        first_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
        last_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
    }
}

/// Keep session fixtures inside the requested UTC analytics window.
pub(super) fn stamp_session_days_ago(session: &mut UsageSession, days: i64) {
    let day = Utc::now().date_naive() - chrono::Duration::days(days);
    session.started_at = day.format("%Y-%m-%dT00:00:00.000Z").to_string();
    session.ended_at = Some(day.format("%Y-%m-%dT00:10:00.000Z").to_string());
}

pub(super) fn make_usage_session(id: &str, tracked_app_id: &str) -> UsageSession {
    UsageSession {
        id: id.to_string(),
        tracked_app_id: tracked_app_id.to_string(),
        device_id: "device-1".to_string(),
        device_name: "Test Device".to_string(),
        platform: "windows".to_string(),
        started_at: "2026-01-01T00:00:00.000Z".to_string(),
        ended_at: Some("2026-01-01T00:10:00.000Z".to_string()),
        runtime_ms: 600_000,
        foreground_ms: 600_000,
        idle_ms: 0,
        window_title: Some("Demo Window".to_string()),
        process_name: "demo.exe".to_string(),
        exe_path: r"C:\\Apps\\Demo\\demo.exe".to_string(),
        pid_start: Some(1234),
        pid_end: Some(1234),
        meta_json: json!({"note": "session"}),
    }
}

pub(super) fn make_usage_event(
    id: &str,
    tracked_app_id: &str,
    session_id: Option<&str>,
) -> UsageEvent {
    UsageEvent {
        id: id.to_string(),
        tracked_app_id: tracked_app_id.to_string(),
        usage_session_id: session_id.map(|value| value.to_string()),
        device_id: "device-1".to_string(),
        device_name: "Test Device".to_string(),
        platform: "windows".to_string(),
        occurred_at: "2026-01-01T00:05:00.000Z".to_string(),
        kind: "foreground".to_string(),
        window_title: Some("Demo Window".to_string()),
        process_name: "demo.exe".to_string(),
        exe_path: r"C:\\Apps\\Demo\\demo.exe".to_string(),
        pid: Some(1234),
        is_foreground: true,
        is_idle: false,
        meta_json: json!({"note": "event"}),
    }
}

pub(super) fn make_object(id: &str, type_id: &str, title: &str) -> MundusCoreObject {
    MundusCoreObject {
        id: id.to_string(),
        type_id: type_id.to_string(),
        type_version: domain::r#type::definitions::current_canonical_version(type_id)
            .expect("canonical registry loads")
            .unwrap_or_else(|| "0.0.0-legacy".to_string()),
        title: title.to_string(),
        content_json: json!({
            "type": "doc",
            "content": [{ "type": "paragraph" }]
        }),
        props_json: if type_id == "core.note" {
            json!({
                "description": format!("Description for {title}"),
                "kind": "note",
                "voice": null
            })
        } else {
            json!({"description": format!("Description for {title}")})
        },
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        deleted_at: None,
    }
}

pub(super) fn make_object_type(id: &str, name: &str) -> ObjectType {
    ObjectType {
        id: id.to_string(),
        name: name.to_string(),
        schema_json: json!({
            "fields": [
                {
                    "id": "description",
                    "label": "РћРїРёСЃР°РЅРёРµ",
                    "kind": "long_text",
                    "required": false,
                    "visible": true,
                    "read_only": false,
                }
            ]
        })
        .to_string(),
        ui_schema_json: json!({
            "visible_fields": ["description"],
            "hidden_fields": ["created_at", "updated_at", "deleted_at"],
            "read_only_fields": [],
        })
        .to_string(),
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
        updated_at: "2026-01-01T00:00:00.000Z".to_string(),
        system_locked: false,
    }
}

pub(super) fn make_object_link(
    id: &str,
    source_object_id: &str,
    target_object_id: &str,
) -> ObjectLink {
    ObjectLink {
        id: id.to_string(),
        source_object_id: source_object_id.to_string(),
        target_object_id: target_object_id.to_string(),
        link_type: "related".to_string(),
        created_at: "2026-01-01T00:00:00.000Z".to_string(),
    }
}
use super::*;
