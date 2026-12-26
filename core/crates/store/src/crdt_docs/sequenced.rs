use super::CrdtStoreError;
use crdt::{
    CanonicalPayload, CrdtTypeAdapter, DocKey, USAGE_DAY_TYPE_ID, USAGE_EVENT_TYPE_ID,
    USAGE_SESSION_TYPE_ID,
};
use domain::types::{UsageDay, UsageEvent, UsageSession};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn load_sequenced_payload(
    conn: &Connection,
    key: &DocKey,
) -> Result<CanonicalPayload, CrdtStoreError> {
    match key.entity_type.as_str() {
        USAGE_DAY_TYPE_ID => {
            let day = crate::usage::load_usage_day(conn, &key.entity_id)
                .map_err(CrdtStoreError::Sql)?
                .ok_or_else(|| CrdtStoreError::ObjectNotFound(key.entity_id.clone()))?;
            Ok(CanonicalPayload {
                id: day.id,
                type_id: USAGE_DAY_TYPE_ID.to_string(),
                type_version: "1.0.0".to_string(),
                title: format!("usage_day {} {}", day.device_id, day.day),
                content_json: json!({}),
                props_json: json!({
                    "deviceId": day.device_id,
                    "day": day.day,
                    "originDeviceId": day.device_id,
                    "originSeq": 1,
                    "hlc": day.updated_at,
                    "payload": day.payload_json,
                }),
                links: BTreeMap::new(),
                created_at: day.updated_at.clone(),
                updated_at: day.updated_at,
                deleted_at: None,
            })
        }
        USAGE_SESSION_TYPE_ID => {
            let row = conn
                .query_row(
                    concat!(
                        "SELECT id, tracked_app_id, device_id, device_name, platform, ",
                        "started_at, ended_at, runtime_ms, foreground_ms, idle_ms, ",
                        "window_title, process_name, exe_path, pid_start, pid_end, ",
                        "meta_json FROM usage_sessions WHERE id = ?1"
                    ),
                    params![key.entity_id],
                    |r| {
                        let meta_str: String = r.get(15)?;
                        let meta_json: Value =
                            serde_json::from_str(&meta_str).unwrap_or_else(|_| json!({}));
                        Ok(UsageSession {
                            id: r.get(0)?,
                            tracked_app_id: r.get(1)?,
                            device_id: r.get(2)?,
                            device_name: r.get(3)?,
                            platform: r.get(4)?,
                            started_at: r.get(5)?,
                            ended_at: r.get(6)?,
                            runtime_ms: r.get(7)?,
                            foreground_ms: r.get(8)?,
                            idle_ms: r.get(9)?,
                            window_title: r.get(10)?,
                            process_name: r.get(11)?,
                            exe_path: r.get(12)?,
                            pid_start: r.get(13)?,
                            pid_end: r.get(14)?,
                            meta_json,
                        })
                    },
                )
                .optional()?
                .ok_or_else(|| CrdtStoreError::ObjectNotFound(key.entity_id.clone()))?;
            let props = serde_json::to_value(&row)
                .map_err(|e| CrdtStoreError::Codec(format!("serialize usage_session: {e}")))?;
            Ok(CanonicalPayload {
                id: row.id,
                type_id: USAGE_SESSION_TYPE_ID.to_string(),
                type_version: "1.0.0".to_string(),
                title: format!("usage_session {}", key.entity_id),
                content_json: json!({}),
                props_json: props,
                links: BTreeMap::new(),
                created_at: row.started_at.clone(),
                updated_at: row.ended_at.unwrap_or(row.started_at),
                deleted_at: None,
            })
        }
        USAGE_EVENT_TYPE_ID => {
            let row = conn
                .query_row(
                    "SELECT id, tracked_app_id, usage_session_id, device_id, device_name, platform,
                            occurred_at, kind, window_title, process_name, exe_path, pid,
                            is_foreground, is_idle, meta_json
                     FROM usage_events WHERE id = ?1",
                    params![key.entity_id],
                    |r| {
                        let meta_str: String = r.get(14)?;
                        let meta_json: Value =
                            serde_json::from_str(&meta_str).unwrap_or_else(|_| json!({}));
                        Ok(UsageEvent {
                            id: r.get(0)?,
                            tracked_app_id: r.get(1)?,
                            usage_session_id: r.get(2)?,
                            device_id: r.get(3)?,
                            device_name: r.get(4)?,
                            platform: r.get(5)?,
                            occurred_at: r.get(6)?,
                            kind: r.get(7)?,
                            window_title: r.get(8)?,
                            process_name: r.get(9)?,
                            exe_path: r.get(10)?,
                            pid: r.get(11)?,
                            is_foreground: r.get::<_, i64>(12)? != 0,
                            is_idle: r.get::<_, i64>(13)? != 0,
                            meta_json,
                        })
                    },
                )
                .optional()?
                .ok_or_else(|| CrdtStoreError::ObjectNotFound(key.entity_id.clone()))?;
            let props = serde_json::to_value(&row)
                .map_err(|e| CrdtStoreError::Codec(format!("serialize usage_event: {e}")))?;
            Ok(CanonicalPayload {
                id: row.id,
                type_id: USAGE_EVENT_TYPE_ID.to_string(),
                type_version: "1.0.0".to_string(),
                title: format!("usage_event {}", key.entity_id),
                content_json: json!({}),
                props_json: props,
                links: BTreeMap::new(),
                created_at: row.occurred_at.clone(),
                updated_at: row.occurred_at,
                deleted_at: None,
            })
        }
        other => Err(CrdtStoreError::ObjectNotFound(format!(
            "unsupported sequenced type {other}"
        ))),
    }
}

pub(crate) fn project_sequenced_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    key: &DocKey,
    doc_bytes: &[u8],
    updated_at: &str,
) -> Result<(), CrdtStoreError> {
    let payload = adapter.project(doc_bytes, &key.entity_id)?;
    match key.entity_type.as_str() {
        USAGE_DAY_TYPE_ID => {
            let props = payload.props_json.as_object();
            let device_id = props
                .and_then(|m| m.get("deviceId"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let day = props
                .and_then(|m| m.get("day"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let day_payload = props
                .and_then(|m| m.get("payload"))
                .cloned()
                .unwrap_or_else(|| json!({ "a": [], "t": [], "s": [] }));
            let ts = if payload.updated_at.is_empty() {
                updated_at.to_string()
            } else {
                payload.updated_at
            };
            crate::usage::upsert_usage_day(
                conn,
                &UsageDay {
                    id: payload.id,
                    device_id,
                    day,
                    payload_json: day_payload,
                    updated_at: ts,
                },
            )
            .map_err(CrdtStoreError::Sql)?;
        }
        USAGE_SESSION_TYPE_ID => {
            let session: UsageSession = serde_json::from_value(payload.props_json)
                .map_err(|e| CrdtStoreError::Codec(format!("decode usage_session: {e}")))?;
            crate::usage::upsert_usage_session(conn, &session).map_err(CrdtStoreError::Sql)?;
        }
        USAGE_EVENT_TYPE_ID => {
            let event: UsageEvent = serde_json::from_value(payload.props_json)
                .map_err(|e| CrdtStoreError::Codec(format!("decode usage_event: {e}")))?;
            crate::usage::upsert_usage_event(conn, &event).map_err(CrdtStoreError::Sql)?;
        }
        other => {
            return Err(CrdtStoreError::ObjectNotFound(format!(
                "unsupported sequenced type {other}"
            )));
        }
    }
    Ok(())
}
