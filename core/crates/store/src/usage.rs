// ---------------------------------------------------------------------------
// Usage tracking CRUD
// ---------------------------------------------------------------------------

use crate::usage_mutation::SqliteUsageWriteSession;
use domain::types::{TrackedApp, UsageDay, UsageEvent, UsageSession};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;

pub fn upsert_tracked_app(conn: &Connection, tracked_app: &TrackedApp) -> Result<(), String> {
    conn.execute(
        "INSERT INTO tracked_apps
            (id, platform, exe_path, normalized_exe_path, process_name,
             display_name, publisher, icon_ref, first_seen_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(id) DO UPDATE SET
            platform = excluded.platform,
            exe_path = excluded.exe_path,
            normalized_exe_path = excluded.normalized_exe_path,
            process_name = excluded.process_name,
            display_name = excluded.display_name,
            publisher = excluded.publisher,
            icon_ref = excluded.icon_ref,
            first_seen_at = excluded.first_seen_at,
            last_seen_at = excluded.last_seen_at",
        params![
            tracked_app.id,
            tracked_app.platform,
            tracked_app.exe_path,
            tracked_app.normalized_exe_path,
            tracked_app.process_name,
            tracked_app.display_name,
            tracked_app.publisher,
            tracked_app.icon_ref,
            tracked_app.first_seen_at,
            tracked_app.last_seen_at,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_tracked_app(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM tracked_apps WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn upsert_usage_session(conn: &Connection, session: &UsageSession) -> Result<(), String> {
    let meta_json = serde_json::to_string(&session.meta_json).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO usage_sessions
            (id, tracked_app_id, device_id, device_name, platform, started_at, ended_at,
             runtime_ms, foreground_ms, idle_ms, window_title, process_name, exe_path,
             pid_start, pid_end, meta_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7,
                 ?8, ?9, ?10, ?11, ?12, ?13,
                 ?14, ?15, ?16)
         ON CONFLICT(id) DO UPDATE SET
            tracked_app_id = excluded.tracked_app_id,
            device_id = excluded.device_id,
            device_name = excluded.device_name,
            platform = excluded.platform,
            started_at = excluded.started_at,
            ended_at = excluded.ended_at,
            runtime_ms = excluded.runtime_ms,
            foreground_ms = excluded.foreground_ms,
            idle_ms = excluded.idle_ms,
            window_title = excluded.window_title,
            process_name = excluded.process_name,
            exe_path = excluded.exe_path,
            pid_start = excluded.pid_start,
            pid_end = excluded.pid_end,
            meta_json = excluded.meta_json",
        params![
            session.id,
            session.tracked_app_id,
            session.device_id,
            session.device_name,
            session.platform,
            session.started_at,
            session.ended_at,
            session.runtime_ms,
            session.foreground_ms,
            session.idle_ms,
            session.window_title,
            session.process_name,
            session.exe_path,
            session.pid_start,
            session.pid_end,
            meta_json,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_usage_session(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM usage_sessions WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn upsert_usage_event(conn: &Connection, event: &UsageEvent) -> Result<(), String> {
    let meta_json = serde_json::to_string(&event.meta_json).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO usage_events
            (id, tracked_app_id, usage_session_id, device_id, device_name, platform,
             occurred_at, kind, window_title, process_name, exe_path, pid,
             is_foreground, is_idle, meta_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6,
                 ?7, ?8, ?9, ?10, ?11, ?12,
                 ?13, ?14, ?15)
         ON CONFLICT(id) DO UPDATE SET
            tracked_app_id = excluded.tracked_app_id,
            usage_session_id = excluded.usage_session_id,
            device_id = excluded.device_id,
            device_name = excluded.device_name,
            platform = excluded.platform,
            occurred_at = excluded.occurred_at,
            kind = excluded.kind,
            window_title = excluded.window_title,
            process_name = excluded.process_name,
            exe_path = excluded.exe_path,
            pid = excluded.pid,
            is_foreground = excluded.is_foreground,
            is_idle = excluded.is_idle,
            meta_json = excluded.meta_json",
        params![
            event.id,
            event.tracked_app_id,
            event.usage_session_id,
            event.device_id,
            event.device_name,
            event.platform,
            event.occurred_at,
            event.kind,
            event.window_title,
            event.process_name,
            event.exe_path,
            event.pid,
            event.is_foreground as i64,
            event.is_idle as i64,
            meta_json,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_usage_event(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM usage_events WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn upsert_usage_day(conn: &Connection, day: &UsageDay) -> Result<(), String> {
    let payload_json = serde_json::to_string(&day.payload_json).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO usage_days (id, device_id, day, payload_json, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET
            device_id = excluded.device_id,
            day = excluded.day,
            payload_json = excluded.payload_json,
            updated_at = excluded.updated_at",
        params![day.id, day.device_id, day.day, payload_json, day.updated_at,],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn delete_usage_day(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute("DELETE FROM usage_days WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn load_usage_day(conn: &Connection, id: &str) -> Result<Option<UsageDay>, String> {
    conn.query_row(
        "SELECT id, device_id, day, payload_json, updated_at
         FROM usage_days WHERE id = ?1",
        params![id],
        |row| {
            let payload: String = row.get(3)?;
            Ok(UsageDay {
                id: row.get(0)?,
                device_id: row.get(1)?,
                day: row.get(2)?,
                payload_json: serde_json::from_str(&payload)
                    .unwrap_or_else(|_| json!({ "a": [], "t": [], "s": [] })),
                updated_at: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

pub fn load_all_tracked_apps(conn: &Connection) -> Result<Vec<TrackedApp>, String> {
    let mut statement = conn
        .prepare(
            "SELECT id, platform, exe_path, normalized_exe_path, process_name,
                    display_name, publisher, icon_ref, first_seen_at, last_seen_at
             FROM tracked_apps
             ORDER BY last_seen_at DESC, id ASC",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok(TrackedApp {
                id: row.get(0)?,
                platform: row.get(1)?,
                exe_path: row.get(2)?,
                normalized_exe_path: row.get(3)?,
                process_name: row.get(4)?,
                display_name: row.get(5)?,
                publisher: row.get(6)?,
                icon_ref: row.get(7)?,
                first_seen_at: row.get(8)?,
                last_seen_at: row.get(9)?,
            })
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|error| error.to_string())
}

use domain::types::UsageSpanWrite;
use serde_json::Value;
#[derive(Debug, Clone, serde::Serialize)]
pub enum LocalUsageWrite {
    UpsertSession(UsageSession),
    DeleteSession(String),
    UpsertEvent(UsageEvent),
    DeleteEvent(String),
    UpsertSpan(UsageSpanWrite),
    /// Many spans in one transaction: seeding a year of demo data as 3 700
    /// single-span writes cost 90 seconds of commits, and every importer pays
    /// the same per-row toll.
    UpsertSpans(Vec<UsageSpanWrite>),
}

#[derive(Debug, Clone)]
pub struct UsageMutation {
    pub entity_type: &'static str,
    pub id: String,
    pub data: Value,
    pub hlc: String,
    pub deleted: Option<bool>,
}

pub fn apply_local_usage_write(
    session: &SqliteUsageWriteSession<'_, '_>,
    write_device_id: &str,
    write: LocalUsageWrite,
) -> Result<Vec<UsageMutation>, String> {
    let sequence_device_id = match &write {
        LocalUsageWrite::UpsertSpan(span) => span.device_id.as_str(),
        LocalUsageWrite::UpsertSpans(spans) => spans
            .first()
            .map(|span| span.device_id.as_str())
            .unwrap_or(write_device_id),
        _ => write_device_id,
    };
    session.ensure_sequence_migrated(sequence_device_id)?;

    match write {
        LocalUsageWrite::UpsertSession(value) => {
            session.upsert_session(&value)?;
            let id = value.id.clone();
            let hlc = session.record_revision("usage_session", &id, write_device_id, false)?;
            Ok(vec![mutation("usage_session", &id, value, hlc, None)?])
        }
        LocalUsageWrite::DeleteSession(id) => {
            session.delete_session(&id)?;
            let hlc = session.record_revision("usage_session", &id, write_device_id, true)?;
            Ok(vec![deleted_mutation("usage_session", id, hlc)])
        }
        LocalUsageWrite::UpsertEvent(value) => {
            session.upsert_event(&value)?;
            let id = value.id.clone();
            let hlc = session.record_revision("usage_event", &id, write_device_id, false)?;
            Ok(vec![mutation("usage_event", &id, value, hlc, None)?])
        }
        LocalUsageWrite::DeleteEvent(id) => {
            session.delete_event(&id)?;
            let hlc = session.record_revision("usage_event", &id, write_device_id, true)?;
            Ok(vec![deleted_mutation("usage_event", id, hlc)])
        }
        LocalUsageWrite::UpsertSpan(span) => session
            .upsert_span(&span)?
            .into_iter()
            .map(|day| {
                let id = day.id.clone();
                let hlc = session.record_revision("usage_day", &id, &span.device_id, false)?;
                mutation("usage_day", &id, day, hlc, None)
            })
            .collect(),
        LocalUsageWrite::UpsertSpans(spans) => {
            // A day is written once per span but reported once: the last write
            // of a day carries every span of it, so the mutations are kept by
            // id and the sync log gets one revision bump, not one per row.
            let mut by_day: std::collections::BTreeMap<String, (domain::types::UsageDay, String)> =
                std::collections::BTreeMap::new();
            for span in &spans {
                for day in session.upsert_span(span)? {
                    by_day.insert(day.id.clone(), (day, span.device_id.clone()));
                }
            }
            by_day
                .into_iter()
                .map(|(id, (day, device_id))| {
                    let hlc = session.record_revision("usage_day", &id, &device_id, false)?;
                    mutation("usage_day", &id, day, hlc, None)
                })
                .collect()
        }
    }
}

fn mutation<T: serde::Serialize>(
    entity_type: &'static str,
    id: &str,
    value: T,
    hlc: String,
    deleted: Option<bool>,
) -> Result<UsageMutation, String> {
    Ok(UsageMutation {
        entity_type,
        id: id.to_owned(),
        data: serde_json::to_value(value).map_err(|error| error.to_string())?,
        hlc,
        deleted,
    })
}

fn deleted_mutation(entity_type: &'static str, id: String, hlc: String) -> UsageMutation {
    UsageMutation {
        entity_type,
        id,
        data: serde_json::json!({}),
        hlc,
        deleted: Some(true),
    }
}
