use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::{json, Value};

use crate::connector_writes::validated_object_write_with_created_at;
use crate::host::MundusCoreHost;
use crate::huawei_parse::{self, SOURCE};
use crate::huawei_sleep;

const OBJECT_BATCH_SIZE: usize = 200;
const SLEEP_LOOKUP_PAD_MS: i64 = 86_400_000;

fn stream_device_kind(stream: &str) -> Option<&'static str> {
    match stream {
        "point-10006" => Some("scale"),
        "point-10002" => Some("bp_monitor"),
        "legacy-7" | "legacy-9" | "legacy-16" | "point-400012" => Some("watch"),
        _ => None,
    }
}

fn iso_utc(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

fn event_time_of(object: &Value) -> Option<&str> {
    let props = object.get("props")?;
    props
        .get("startedAt")
        .or_else(|| props.get("measuredAt"))
        .and_then(Value::as_str)
}

pub(super) async fn extract_stream_payload(
    mundus_core: &Arc<MundusCoreHost>,
    stream: &str,
    parsed: &Value,
) -> Result<
    (
        Vec<domain::metrics::MetricSampleInput>,
        Vec<Value>,
        Vec<String>,
        usize,
    ),
    String,
> {
    if stream == "legacy-9" {
        let (by_device, record_count) = huawei_sleep::extract_legacy_sleep_points(parsed)?;
        let mut objects = Vec::new();
        let mut superseded = Vec::new();
        for (device, points) in by_device {
            let Some(min_ms) = points.iter().map(|p| p.start_ms).min() else {
                continue;
            };
            let Some(max_ms) = points.iter().map(|p| p.end_ms).max() else {
                continue;
            };
            let (Some(from), Some(to)) = (
                iso_utc(min_ms - SLEEP_LOOKUP_PAD_MS),
                iso_utc(max_ms + SLEEP_LOOKUP_PAD_MS),
            ) else {
                continue;
            };
            let mut query = json!({
                "typeId": "core.sleep",
                "source": SOURCE,
                "from": from,
                "to": to,
                "limit": 1000,
            });
            if !device.is_empty() {
                query["deviceId"] = Value::String(device.clone());
            }
            let existing_val = mundus_core.call("objects.list", query).await?;
            let existing: Vec<Value> = existing_val
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|obj| {
                    if device.is_empty() {
                        obj["propsJson"]["deviceId"].is_null()
                    } else {
                        true
                    }
                })
                .collect();
            let (stitched, removed) =
                huawei_sleep::stitch_sleep_sessions(&device, &existing, points);
            objects.extend(stitched);
            superseded.extend(removed);
        }
        return Ok((Vec::new(), objects, superseded, record_count));
    }
    let extracted = huawei_parse::parse_page(stream, parsed)?;
    Ok((
        extracted.metrics,
        extracted.objects,
        Vec::new(),
        extracted.record_count,
    ))
}

pub(super) async fn register_device_kinds(
    mundus_core: &Arc<MundusCoreHost>,
    stream: &str,
    device_ids: &BTreeSet<String>,
) -> Result<(), String> {
    let Some(kind) = stream_device_kind(stream) else {
        return Ok(());
    };
    for device_id in device_ids {
        mundus_core
            .call(
                "metrics.devices.upsert",
                json!({
                    "source": SOURCE,
                    "deviceId": device_id,
                    "deviceKind": kind,
                    "preserveUserFields": true,
                }),
            )
            .await?;
    }
    Ok(())
}

async fn load_existing_map(
    mundus_core: &Arc<MundusCoreHost>,
    ids: &[String],
) -> Result<HashMap<String, Value>, String> {
    let mut map = HashMap::new();
    for chunk in ids.chunks(OBJECT_BATCH_SIZE) {
        let listed = mundus_core
            .call("objects.list", json!({ "ids": chunk }))
            .await?;
        if let Some(items) = listed.as_array() {
            for item in items {
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    map.insert(id.to_owned(), item.clone());
                }
            }
        }
    }
    Ok(map)
}

pub(super) async fn upsert_preserving_user_edits(
    mundus_core: &Arc<MundusCoreHost>,
    candidates: &[Value],
) -> Result<usize, String> {
    if candidates.is_empty() {
        return Ok(0);
    }
    let ids: Vec<String> = candidates
        .iter()
        .filter_map(|o| o.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let existing = load_existing_map(mundus_core, &ids).await?;
    let mut validated = Vec::new();
    for candidate in candidates {
        let Some(id) = candidate.get("id").and_then(Value::as_str) else {
            continue;
        };
        let mut to_write = candidate.clone();
        let created_at_override = match existing.get(id) {
            Some(prev) => {
                if prev["typeId"] != candidate["typeId"]
                    || prev["propsJson"]["source"].as_str() != Some(SOURCE)
                {
                    continue;
                }
                if prev["propsJson"] == candidate["props"]
                    && prev["contentJson"] == candidate["content"]
                {
                    continue;
                }
                if let Some(prev_title) = prev["title"].as_str().filter(|t| !t.trim().is_empty()) {
                    to_write["title"] = Value::String(prev_title.to_owned());
                }
                prev["createdAt"].as_str().map(str::to_owned)
            }
            None => event_time_of(candidate).map(str::to_owned),
        };
        validated.push(validated_object_write_with_created_at(
            &to_write,
            created_at_override.as_deref(),
        )?);
    }
    let written = validated.len();
    for chunk in validated.chunks(OBJECT_BATCH_SIZE) {
        mundus_core
            .call("objects.batch", json!({ "objects": chunk }))
            .await?;
    }
    Ok(written)
}

pub(super) async fn delete_owned_objects(
    mundus_core: &Arc<MundusCoreHost>,
    ids: &[String],
) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let existing = load_existing_map(mundus_core, ids).await?;
    for id in ids {
        if existing
            .get(id)
            .is_some_and(|obj| obj["propsJson"]["source"].as_str() == Some(SOURCE))
        {
            mundus_core
                .call("objects.delete", json!({ "id": id }))
                .await?;
        }
    }
    Ok(())
}
