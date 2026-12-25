//! Test-only fixture operations behind `/v1/test/ops` (gated by `--test-ops`).
//! The headless acceptance harness uses them to seed and mutate data without
//! a Manager; they write through the kernel's own operations, never SQL.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::mundus_core::MundusCoreHost;

pub(crate) async fn handle(
    mundus_core: &Arc<MundusCoreHost>,
    device_id: &str,
    device_name: &str,
    body: &Value,
) -> Result<Value, String> {
    let operation = body
        .get("op")
        .or_else(|| body.get("operation"))
        .and_then(Value::as_str)
        .ok_or_else(|| "test op requires op".to_string())?;
    match operation {
        "seed" => seed(mundus_core, device_id, device_name, body).await,
        "put" | "upsert" | "upsert_object" => {
            let id = required_id(body)?;
            let title = title(body);
            upsert_object(mundus_core, device_id, &id, &title).await?;
            Ok(json!({ "id": id }))
        }
        "get" => {
            let id = required_id(body)?;
            mundus_core.call("objects.get", json!({ "id": id })).await
        }
        "list" => mundus_core.call("objects.list", json!({})).await,
        _ => Err(format!("unsupported test op: {operation}")),
    }
}

async fn seed(
    mundus_core: &Arc<MundusCoreHost>,
    device_id: &str,
    device_name: &str,
    body: &Value,
) -> Result<Value, String> {
    let id = required_id(body)?;
    let title = title(body);
    let app_id = format!("{id}-app");
    let session_id = format!("{id}-session");
    let event_id = format!("{id}-event");
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    upsert_object(mundus_core, device_id, &id, &title).await?;
    mundus_core
        .call(
            "usage.apps.upsert",
            json!({
                "tracked_app": {
                    "id": app_id,
                    "platform": "linux",
                    "exePath": "/usr/bin/true",
                    "normalizedExePath": "/usr/bin/true",
                    "processName": "mundus-server-fixture",
                    "displayName": "Mundus server fixture",
                    "publisher": null,
                    "iconRef": null,
                    "firstSeenAt": now,
                    "lastSeenAt": now,
                },
                "device_id": device_id,
            }),
        )
        .await?;
    mundus_core
        .call(
            "usage.sessions.upsert",
            json!({
                "usage_session": {
                    "id": session_id,
                    "trackedAppId": app_id,
                    "deviceId": device_id,
                    "deviceName": device_name,
                    "platform": "linux",
                    "startedAt": now,
                    "endedAt": null,
                    "runtimeMs": 1000,
                    "foregroundMs": 1000,
                    "idleMs": 0,
                    "windowTitle": title,
                    "processName": "mundus-server-fixture",
                    "exePath": "/usr/bin/true",
                    "pidStart": null,
                    "pidEnd": null,
                    "metaJson": {},
                },
                "device_id": device_id,
            }),
        )
        .await?;
    mundus_core
        .call(
            "usage.events.upsert",
            json!({
                "usage_event": {
                    "id": event_id,
                    "trackedAppId": app_id,
                    "usageSessionId": session_id,
                    "deviceId": device_id,
                    "deviceName": device_name,
                    "platform": "linux",
                    "occurredAt": now,
                    "kind": "foreground",
                    "windowTitle": title,
                    "processName": "mundus-server-fixture",
                    "exePath": "/usr/bin/true",
                    "pid": null,
                    "isForeground": true,
                    "isIdle": false,
                    "metaJson": {},
                },
                "device_id": device_id,
            }),
        )
        .await?;
    Ok(json!({
        "object_id": id,
        "tracked_app_id": app_id,
        "usage_session_id": session_id,
        "usage_event_id": event_id,
    }))
}

async fn upsert_object(
    mundus_core: &Arc<MundusCoreHost>,
    device_id: &str,
    id: &str,
    title: &str,
) -> Result<(), String> {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    mundus_core
        .call(
            "objects.upsert",
            json!({
                "object": {
                    "id": id,
                    "typeId": "core.note",
                    "typeVersion": "0.2.0",
                    "title": title,
                    "contentJson": {
                        "type": "doc",
                        "content": [{
                            "type": "paragraph",
                            "content": [{"type": "text", "text": title}],
                        }],
                    },
                    "propsJson": {"description": title, "kind": "note", "voice": null},
                    "createdAt": "2026-01-01T00:00:00.000Z",
                    "updatedAt": now,
                    "deletedAt": null,
                },
                "device_id": device_id,
            }),
        )
        .await?;
    Ok(())
}

fn required_id(body: &Value) -> Result<String, String> {
    body.get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .map(|id| id.trim().to_string())
        .ok_or_else(|| "test op requires a non-empty id".to_string())
}

fn title(body: &Value) -> String {
    body.get("title")
        .and_then(Value::as_str)
        .filter(|title| !title.is_empty())
        .unwrap_or("Headless fixture")
        .to_string()
}
