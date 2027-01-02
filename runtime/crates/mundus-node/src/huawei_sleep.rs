//! Pure parser and cross-page stitcher for Huawei Health `legacy-9` sleep samples.
//!
//! Converts minute-level vendor stage markers into vendor-neutral `core.sleep`
//! session objects with canonical stage names (`deep`, `light`, `rem`, `awake`,
//! and explicit `unknown` gap spans). Stitching merges points across HTTP page
//! boundaries, clips overlaps so totals are never double-counted, and reports
//! superseded fragment IDs for deletion.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SOURCE: &str = "huawei-health";
const SESSION_GAP_MS: i64 = 5_400_000; // 90 minutes
const DEFAULT_MINUTE_MS: i64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Deep,
    Light,
    Rem,
    Awake,
    Unknown,
}

impl Stage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Deep => "deep",
            Self::Light => "light",
            Self::Rem => "rem",
            Self::Awake => "awake",
            Self::Unknown => "unknown",
        }
    }

    fn parse_stored(raw: &str) -> Option<Self> {
        match raw {
            "deep" => Some(Self::Deep),
            "light" => Some(Self::Light),
            "rem" => Some(Self::Rem),
            "awake" => Some(Self::Awake),
            _ => None, // Recompute `unknown` gaps fresh when stitching.
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SleepPoint {
    pub start_ms: i64,
    pub end_ms: i64,
    pub stage: Stage,
    pub is_nap: bool,
    pub time_zone: Option<String>,
}

#[derive(Clone)]
struct TaggedPoint {
    point: SleepPoint,
    origin_id: Option<String>,
}

fn map_stage_key(key: &str) -> Option<(Stage, bool)> {
    match key {
        "PROFESSIONAL_SLEEP_DEEP" => Some((Stage::Deep, false)),
        "PROFESSIONAL_SLEEP_SHALLOW" => Some((Stage::Light, false)),
        "PROFESSIONAL_SLEEP_DREAM" => Some((Stage::Rem, false)),
        "PROFESSIONAL_SLEEP_WAKE" => Some((Stage::Awake, false)),
        "PROFESSIONAL_SLEEP_NOON" => Some((Stage::Light, true)),
        _ => None, // PROFESSIONAL_SLEEP_ON and unknown keys are markers only.
    }
}

fn device_code_string(entry: &Value) -> String {
    match entry.get("deviceCode").and_then(Value::as_i64) {
        Some(code) if code > 0 => code.to_string(),
        _ => String::new(),
    }
}

fn iso_utc(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

fn parse_ms(iso: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn short_digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))[..32].to_string()
}

/// Extract per-device sleep points from one `legacy-9` HTTP page.
pub(crate) fn extract_legacy_sleep_points(
    page: &Value,
) -> Result<(BTreeMap<String, Vec<SleepPoint>>, usize), String> {
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return Ok((BTreeMap::new(), 0));
    };
    let mut by_device: BTreeMap<String, Vec<SleepPoint>> = BTreeMap::new();
    let mut record_count = 0_usize;
    for info in infos {
        let device = device_code_string(info);
        let tz = info
            .get("timeZone")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let Some(points) = info.get("samplePoints").and_then(Value::as_array) else {
            continue;
        };
        record_count += 1;
        for sp in points {
            let Some(key) = sp.get("key").and_then(Value::as_str) else {
                continue;
            };
            let Some((stage, is_nap)) = map_stage_key(key) else {
                continue;
            };
            let Some(start_ms) = sp
                .get("startTime")
                .or_else(|| info.get("startTime"))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            let raw_end = sp
                .get("endTime")
                .or_else(|| info.get("endTime"))
                .and_then(Value::as_i64)
                .unwrap_or(start_ms + DEFAULT_MINUTE_MS);
            let end_ms = if raw_end > start_ms {
                raw_end
            } else {
                start_ms + DEFAULT_MINUTE_MS
            };
            by_device
                .entry(device.clone())
                .or_default()
                .push(SleepPoint {
                    start_ms,
                    end_ms,
                    stage,
                    is_nap,
                    time_zone: tz.clone(),
                });
        }
    }
    Ok((by_device, record_count))
}

/// Reconstruct observed sleep points from a stored `core.sleep` object.
pub(crate) fn points_from_stored_sleep(object: &Value) -> Option<(String, Vec<SleepPoint>)> {
    let props = object.get("propsJson")?;
    let device = props
        .get("deviceId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let is_nap = props.get("isNap").and_then(Value::as_bool).unwrap_or(false);
    let content = object.get("contentJson")?;
    let time_zone = content
        .get("timeZone")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let stages = content.get("stages").and_then(Value::as_array)?;
    let mut points = Vec::new();
    for span in stages {
        let stage = span
            .get("stage")
            .and_then(Value::as_str)
            .and_then(Stage::parse_stored);
        let Some(stage) = stage else {
            continue;
        };
        let (Some(start_ms), Some(end_ms)) = (
            span.get("startedAt")
                .and_then(Value::as_str)
                .and_then(parse_ms),
            span.get("endedAt")
                .and_then(Value::as_str)
                .and_then(parse_ms),
        ) else {
            continue;
        };
        if end_ms > start_ms {
            points.push(SleepPoint {
                start_ms,
                end_ms,
                stage,
                is_nap,
                time_zone: time_zone.clone(),
            });
        }
    }
    Some((device, points))
}

/// Merge incoming points with neighboring stored `core.sleep` objects for one device.
/// Returns `(objects_to_upsert, superseded_object_ids)`.
pub(crate) fn stitch_sleep_sessions(
    device: &str,
    existing_objects: &[Value],
    incoming_points: Vec<SleepPoint>,
) -> (Vec<Value>, Vec<String>) {
    if incoming_points.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut by_nap: BTreeMap<bool, Vec<TaggedPoint>> = BTreeMap::new();
    for pt in incoming_points {
        by_nap.entry(pt.is_nap).or_default().push(TaggedPoint {
            point: pt,
            origin_id: None,
        });
    }
    for obj in existing_objects {
        let Some(obj_id) = obj.get("id").and_then(Value::as_str) else {
            continue;
        };
        if obj
            .get("propsJson")
            .and_then(|p| p.get("source"))
            .and_then(Value::as_str)
            != Some(SOURCE)
        {
            continue;
        }
        let Some((obj_device, pts)) = points_from_stored_sleep(obj) else {
            continue;
        };
        if obj_device != device {
            continue;
        }
        for pt in pts {
            by_nap.entry(pt.is_nap).or_default().push(TaggedPoint {
                point: pt,
                origin_id: Some(obj_id.to_owned()),
            });
        }
    }

    let mut objects = Vec::new();
    let mut emitted_ids = BTreeSet::new();
    let mut touched_existing = BTreeSet::new();

    for (_, mut tagged) in by_nap {
        tagged.sort_by_key(|t| (t.point.start_ms, t.point.end_ms, t.origin_id.is_none()));
        let mut cluster: Vec<TaggedPoint> = Vec::new();
        let mut cluster_end = i64::MIN;
        let mut flush = |cluster: &mut Vec<TaggedPoint>| {
            if cluster.is_empty() {
                return;
            }
            let has_incoming = cluster.iter().any(|t| t.origin_id.is_none());
            if has_incoming {
                for id in cluster.iter().filter_map(|t| t.origin_id.as_deref()) {
                    touched_existing.insert(id.to_owned());
                }
                let pts: Vec<SleepPoint> = cluster.iter().map(|t| t.point.clone()).collect();
                if let Some(obj) = build_sleep_object(device, &pts) {
                    if let Some(id) = obj.get("id").and_then(Value::as_str) {
                        emitted_ids.insert(id.to_owned());
                    }
                    objects.push(obj);
                }
            }
            cluster.clear();
        };

        for item in tagged {
            if !cluster.is_empty()
                && item.point.start_ms.saturating_sub(cluster_end) > SESSION_GAP_MS
            {
                flush(&mut cluster);
                cluster_end = i64::MIN;
            }
            cluster_end = cluster_end.max(item.point.end_ms);
            cluster.push(item);
        }
        flush(&mut cluster);
    }

    objects.sort_by(|a, b| {
        a["props"]["startedAt"]
            .as_str()
            .cmp(&b["props"]["startedAt"].as_str())
    });
    let superseded_ids: Vec<String> = touched_existing
        .into_iter()
        .filter(|id| !emitted_ids.contains(id))
        .collect();
    (objects, superseded_ids)
}

/// Parse one `legacy-9` page without cross-page state.
pub(crate) fn parse_legacy_sleep(page: &Value) -> Result<(Vec<Value>, usize), String> {
    let (by_device, record_count) = extract_legacy_sleep_points(page)?;
    let mut objects = Vec::new();
    for (device, points) in by_device {
        let (stitched, _) = stitch_sleep_sessions(&device, &[], points);
        objects.extend(stitched);
    }
    Ok((objects, record_count))
}

fn build_sleep_object(device: &str, points: &[SleepPoint]) -> Option<Value> {
    let first = points.first()?;
    let started_ms = first.start_ms;
    let ended_ms = points.iter().map(|p| p.end_ms).max()?;
    let duration_sec = (ended_ms - started_ms) / 1_000;
    if duration_sec <= 0 {
        return None;
    }
    let started_at = iso_utc(started_ms)?;
    let ended_at = iso_utc(ended_ms)?;

    let mut deep_ms = 0_i64;
    let mut light_ms = 0_i64;
    let mut rem_ms = 0_i64;
    let mut awake_ms = 0_i64;
    let mut spans: Vec<(Stage, i64, i64)> = Vec::new();
    let mut cursor_end: Option<i64> = None;

    for pt in points {
        if let Some(prev_end) = cursor_end {
            if pt.start_ms > prev_end {
                spans.push((Stage::Unknown, prev_end, pt.start_ms));
            }
        }
        let seg_start = cursor_end.map_or(pt.start_ms, |e| pt.start_ms.max(e));
        if pt.end_ms <= seg_start {
            continue;
        }
        let seg_ms = pt.end_ms - seg_start;
        match pt.stage {
            Stage::Deep => deep_ms += seg_ms,
            Stage::Light => light_ms += seg_ms,
            Stage::Rem => rem_ms += seg_ms,
            Stage::Awake => awake_ms += seg_ms,
            Stage::Unknown => {}
        }
        if let Some(tail) = spans.last_mut() {
            if tail.0 == pt.stage && seg_start == tail.2 {
                tail.2 = pt.end_ms;
                cursor_end = Some(pt.end_ms);
                continue;
            }
        }
        spans.push((pt.stage, seg_start, pt.end_ms));
        cursor_end = Some(pt.end_ms);
    }

    let stages_json: Vec<Value> = spans
        .into_iter()
        .filter_map(|(stage, s, e)| {
            Some(json!({
                "stage": stage.as_str(),
                "startedAt": iso_utc(s)?,
                "endedAt": iso_utc(e)?,
            }))
        })
        .collect();

    let digest = short_digest(&format!("{device}\0{started_ms}"));
    let source_id = format!("{SOURCE}:sleep:{digest}");
    let day = &ended_at[..10];
    let title = if first.is_nap {
        format!("Дневной сон {day}")
    } else {
        format!("Сон {day}")
    };
    let device_prop = if device.is_empty() {
        Value::Null
    } else {
        Value::String(device.to_owned())
    };
    let mut content = json!({ "stages": stages_json });
    if let Some(tz) = points.iter().find_map(|p| p.time_zone.as_deref()) {
        content["timeZone"] = Value::String(tz.to_owned());
    }

    Some(json!({
        "id": format!("{SOURCE}-sleep-{digest}"),
        "typeId": "core.sleep",
        "title": title,
        "props": {
            "startedAt": started_at,
            "endedAt": ended_at,
            "durationSec": duration_sec,
            "deepSec": deep_ms / 1_000,
            "lightSec": light_ms / 1_000,
            "remSec": rem_ms / 1_000,
            "awakeSec": awake_ms / 1_000,
            "isNap": first.is_nap,
            "source": SOURCE,
            "sourceId": source_id,
            "deviceId": device_prop,
        },
        "content": content,
    }))
}
