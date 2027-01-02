//! Pure parsers turning Huawei Health `dataQuery/*` JSON pages directly into
//! vendor-neutral Mundus Core `metric_days` samples and canonical objects.
//!
//! Derived vendor streams (`calorie`, step-estimated `distance`, `legacy-12`,
//! `legacy-13`, `legacy-19`, `point-500002`, `point-600002`, `statistics`,
//! `personal-report`) are intentionally skipped.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Utc};
use domain::metrics::{validate_sample, MetricSampleInput, MAX_SAMPLE_DURATION_SEC};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::huawei_objects::{parse_blood_pressure, parse_body_measurement, parse_legacy_workouts};

pub(crate) const SOURCE: &str = "huawei-health";

pub(crate) struct ParsedHuaweiPage {
    pub metrics: Vec<MetricSampleInput>,
    pub objects: Vec<Value>,
    pub record_count: usize,
}

/// Dispatch one dry-fact Huawei Health stream page.
pub(crate) fn parse_page(stream: &str, page: &Value) -> Result<ParsedHuaweiPage, String> {
    match stream {
        "legacy-1" => Ok(parse_legacy_sports(page)),
        "legacy-2" => Ok(parse_legacy_workouts(page)),
        "legacy-7" => Ok(parse_legacy_heart_rate(page)),
        "legacy-9" => {
            let (objects, record_count) = crate::huawei_sleep::parse_legacy_sleep(page)?;
            Ok(ParsedHuaweiPage {
                metrics: Vec::new(),
                objects,
                record_count,
            })
        }
        "legacy-11" => Ok(parse_json_point_metric(
            page,
            "STRESS_DATA",
            "score",
            "stress_score",
            "score",
            Some((1.0, 100.0)),
        )),
        "legacy-16" => Ok(parse_json_point_metric(
            page,
            "BLOOD_OXYGEN_SATURATION",
            "avgSaturation",
            "spo2",
            "pct",
            Some((50.0, 100.0)),
        )),
        "point-10002" => Ok(parse_blood_pressure(page)),
        "point-10006" => Ok(parse_body_measurement(page)),
        "point-200003" => Ok(parse_json_point_metric(
            page,
            "ALTITUDE",
            "altitude",
            "altitude_m",
            "m",
            None,
        )),
        "point-400012" => Ok(parse_json_point_metric(
            page,
            "SKIN_TEMPERATURE",
            "skinTemperature",
            "skin_temp_c",
            "c",
            Some((20.0, 45.0)),
        )),
        "point-500010" => Ok(parse_in_bed(page)),
        other => Err(format!("unsupported Huawei ingest stream {other:?}")),
    }
}

pub(crate) fn device_code(entry: &Value) -> String {
    match entry.get("deviceCode").and_then(Value::as_i64) {
        Some(code) if code > 0 => code.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn device_prop(device: &str) -> Value {
    if device.is_empty() {
        Value::Null
    } else {
        Value::String(device.to_owned())
    }
}

fn duration_sec_between(start_ms: i64, end_ms: Option<i64>) -> u32 {
    let Some(end) = end_ms else {
        return 0;
    };
    if end <= start_ms {
        return 0;
    }
    ((end - start_ms) / 1_000).min(i64::from(MAX_SAMPLE_DURATION_SEC)) as u32
}

pub(crate) fn number_of(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

pub(crate) fn parse_embedded_json(sp: &Value) -> Option<Value> {
    match sp.get("value")? {
        Value::String(s) => serde_json::from_str(s).ok(),
        obj @ Value::Object(_) => Some(obj.clone()),
        _ => None,
    }
}

pub(crate) fn iso_utc(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .filter(|dt| (2000..=2100).contains(&dt.year()))
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

pub(crate) fn short_digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))[..32].to_string()
}

fn push_metric(
    out: &mut Vec<MetricSampleInput>,
    device: &str,
    metric: &str,
    unit: &str,
    start_ms: i64,
    duration_sec: u32,
    value: f64,
) {
    let sample = MetricSampleInput {
        source: SOURCE.to_owned(),
        device_id: device.to_owned(),
        metric: metric.to_owned(),
        unit: unit.to_owned(),
        start_ms,
        duration_sec,
        value,
    };
    // Drop vendor outliers instead of aborting the whole page.
    if validate_sample(&sample).is_ok() {
        out.push(sample);
    }
}

fn parse_legacy_sports(page: &Value) -> ParsedHuaweiPage {
    let mut metrics = Vec::new();
    let mut record_count = 0_usize;
    let Some(data) = page.get("data").and_then(Value::as_object) else {
        return ParsedHuaweiPage {
            metrics,
            objects: Vec::new(),
            record_count,
        };
    };
    // Sum multiple sportBasicInfos rows sharing the same (device, metric, start_ms, dur).
    type MinuteKey = (String, &'static str, &'static str, i64, u32);
    let mut summed: BTreeMap<MinuteKey, f64> = BTreeMap::new();
    for entries in data.values() {
        let Some(list) = entries.as_array() else {
            continue;
        };
        for entry in list {
            record_count += 1;
            let Some(start_ms) = entry.get("startTime").and_then(Value::as_i64) else {
                continue;
            };
            let dur = duration_sec_between(start_ms, entry.get("endTime").and_then(Value::as_i64));
            let device = device_code(entry);
            let Some(basics) = entry.get("sportBasicInfos").and_then(Value::as_array) else {
                continue;
            };
            // Skip vendor-estimated calorie and step-based distance.
            for sb in basics {
                for (field, metric, unit) in [
                    ("steps", "steps", "count"),
                    ("floor", "floors", "count"),
                    ("altitude", "altitude_gain_m", "m"),
                ] {
                    if let Some(val) = number_of(sb.get(field)).filter(|&v| v > 0.0) {
                        *summed
                            .entry((device.clone(), metric, unit, start_ms, dur))
                            .or_insert(0.0) += val;
                    }
                }
            }
        }
    }
    for ((device, metric, unit, start_ms, dur), val) in summed {
        push_metric(&mut metrics, &device, metric, unit, start_ms, dur, val);
    }
    ParsedHuaweiPage {
        metrics,
        objects: Vec::new(),
        record_count,
    }
}

fn parse_legacy_heart_rate(page: &Value) -> ParsedHuaweiPage {
    let mut metrics = Vec::new();
    let mut record_count = 0_usize;
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return ParsedHuaweiPage {
            metrics,
            objects: Vec::new(),
            record_count,
        };
    };
    for info in infos {
        record_count += 1;
        let device = device_code(info);
        let Some(points) = info.get("samplePoints").and_then(Value::as_array) else {
            continue;
        };
        for sp in points {
            let metric = match sp.get("key").and_then(Value::as_str) {
                Some("DATA_POINT_DYNAMIC_HEARTRATE") => "heart_rate",
                Some("DATA_POINT_REST_HEARTRATE" | "DATA_POINT_NEW_REST_HEARTRATE") => {
                    "resting_heart_rate"
                }
                _ => continue,
            };
            let Some(val) = number_of(sp.get("value")).filter(|v| (20.0..=260.0).contains(v))
            else {
                continue;
            };
            let Some(start_ms) = sp
                .get("startTime")
                .or_else(|| info.get("startTime"))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            let dur = duration_sec_between(start_ms, sp.get("endTime").and_then(Value::as_i64));
            push_metric(&mut metrics, &device, metric, "bpm", start_ms, dur, val);
        }
    }
    ParsedHuaweiPage {
        metrics,
        objects: Vec::new(),
        record_count,
    }
}

fn parse_json_point_metric(
    page: &Value,
    sample_key: &str,
    json_field: &str,
    metric: &str,
    unit: &str,
    range: Option<(f64, f64)>,
) -> ParsedHuaweiPage {
    let mut metrics = Vec::new();
    let mut record_count = 0_usize;
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return ParsedHuaweiPage {
            metrics,
            objects: Vec::new(),
            record_count,
        };
    };
    for info in infos {
        record_count += 1;
        let device = device_code(info);
        let Some(points) = info.get("samplePoints").and_then(Value::as_array) else {
            continue;
        };
        for sp in points {
            if sp.get("key").and_then(Value::as_str) != Some(sample_key) {
                continue;
            }
            let Some(payload) = parse_embedded_json(sp) else {
                continue;
            };
            let Some(val) = number_of(payload.get(json_field)) else {
                continue;
            };
            if let Some((lo, hi)) = range {
                if val < lo || val > hi {
                    continue;
                }
            }
            let Some(start_ms) = sp
                .get("startTime")
                .or_else(|| info.get("startTime"))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            let dur = duration_sec_between(start_ms, sp.get("endTime").and_then(Value::as_i64));
            push_metric(&mut metrics, &device, metric, unit, start_ms, dur, val);
        }
    }
    ParsedHuaweiPage {
        metrics,
        objects: Vec::new(),
        record_count,
    }
}

fn parse_in_bed(page: &Value) -> ParsedHuaweiPage {
    let mut metrics = Vec::new();
    let mut record_count = 0_usize;
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return ParsedHuaweiPage {
            metrics,
            objects: Vec::new(),
            record_count,
        };
    };
    for info in infos {
        record_count += 1;
        let device = device_code(info);
        let Some(points) = info.get("samplePoints").and_then(Value::as_array) else {
            continue;
        };
        for sp in points {
            if sp.get("key").and_then(Value::as_str) != Some("SLEEP_ON_OFF_BED_RECORD") {
                continue;
            }
            let Some(payload) = parse_embedded_json(sp) else {
                continue;
            };
            let (Some(bed), Some(rise)) = (
                payload.get("bedTime").and_then(Value::as_i64),
                payload.get("risingTime").and_then(Value::as_i64),
            ) else {
                continue;
            };
            let span_ms = rise.saturating_sub(bed);
            if span_ms <= 0 || span_ms > 86_400_000 {
                continue;
            }
            let dur = (span_ms / 1_000) as u32;
            push_metric(
                &mut metrics,
                &device,
                "in_bed",
                "sec",
                bed,
                dur,
                f64::from(dur),
            );
        }
    }
    ParsedHuaweiPage {
        metrics,
        objects: Vec::new(),
        record_count,
    }
}

#[cfg(test)]
#[path = "huawei_parse_tests.rs"]
mod tests;
