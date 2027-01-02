//! Pure parsers turning Huawei Health workout, blood-pressure, and
//! smart-scale payloads into canonical Mundus Core objects.

use serde_json::{json, Value};

use crate::huawei_parse::{
    device_code, device_prop, iso_utc, number_of, parse_embedded_json, short_digest,
    ParsedHuaweiPage, SOURCE,
};

const IMPEDANCE_CHANNELS: &[(&str, &str, u32)] = &[
    ("lfrfImpedance", "foot_l_foot_r", 50),
    ("lfrfHfImpedance", "foot_l_foot_r", 250),
    ("lhrhImpedance", "hand_l_hand_r", 50),
    ("lhrhHfImpedance", "hand_l_hand_r", 250),
    ("lhlfImpedance", "hand_l_foot_l", 50),
    ("lhlfHfImpedance", "hand_l_foot_l", 250),
    ("rhrfImpedance", "hand_r_foot_r", 50),
    ("rhrfHfImpedance", "hand_r_foot_r", 250),
    ("lhrfImpedance", "hand_l_foot_r", 50),
    ("lhrfHfImpedance", "hand_l_foot_r", 250),
    ("rhlfImpedance", "hand_r_foot_l", 50),
    ("rhlfHfImpedance", "hand_r_foot_l", 250),
];

fn sport_info(code: i64) -> (&'static str, &'static str, bool) {
    match code {
        2 => ("hike", "Mountain hike", true),
        3 => ("cycle", "Cycle", true),
        4 => ("run", "Run", true),
        5 => ("walk", "Walk", true),
        101 => ("run", "Indoor run", true),
        102 | 262 => ("swim", "Pool swim", true),
        103 => ("cycle", "Indoor cycle", true),
        104 => ("swim", "Open water swim", true),
        111 => ("cross-trainer", "Cross trainer", true),
        113 => ("strength", "Strength", true),
        116 => ("walk", "Indoor walk", true),
        117 => ("other", "Other", true),
        118 => ("run", "Cross-country run", true),
        145 => ("crossfit", "Crossfit", true),
        146 => ("hiit", "HIIT", true),
        257 => ("walk", "Outdoor walk", true),
        258 => ("run", "Outdoor run", true),
        259 => ("cycle", "Outdoor cycle", true),
        281 => ("walk", "Outdoor walk", true),
        282 => ("hike", "Hike", true),
        _ => ("other", "Other", false),
    }
}

fn extract_simplify_summary(entry: &Value) -> Value {
    if let Some(raw) = entry.get("summaryData").and_then(Value::as_str) {
        if let Ok(parsed) = serde_json::from_str::<Value>(raw) {
            return parsed;
        }
    }
    if let Some(attr) = entry.get("attribute").and_then(Value::as_str) {
        let marker = "HW_EXT_TRACK_SIMPLIFY@is";
        if let Some(pos) = attr.find(marker) {
            let tail = &attr[pos + marker.len()..];
            let end = tail
                .find("&&")
                .or_else(|| tail.find('\n'))
                .unwrap_or(tail.len());
            if let Ok(parsed) = serde_json::from_str::<Value>(tail[..end].trim()) {
                return parsed;
            }
        }
    }
    json!({})
}

fn avg_heart_rate_from_attr(attr: &str) -> Option<i64> {
    let mut sum = 0_i64;
    let mut count = 0_i64;
    for chunk in attr.split("tp=h-r;") {
        let Some(v_pos) = chunk.find(";v=") else {
            continue;
        };
        let rest = &chunk[v_pos + 3..];
        let end = rest.find(';').unwrap_or(rest.len());
        if let Ok(bpm) = rest[..end].trim().parse::<f64>() {
            if (20.0..=250.0).contains(&bpm) {
                sum += bpm.round() as i64;
                count += 1;
            }
        }
    }
    (count > 0).then(|| (sum as f64 / count as f64).round() as i64)
}

pub(crate) fn parse_legacy_workouts(page: &Value) -> ParsedHuaweiPage {
    let mut objects = Vec::new();
    let mut record_count = 0_usize;
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return ParsedHuaweiPage {
            metrics: Vec::new(),
            objects,
            record_count,
        };
    };
    for info in infos {
        record_count += 1;
        let summary = extract_simplify_summary(info);
        let Some(start_ms) = info
            .get("startTime")
            .or_else(|| summary.get("startTime"))
            .and_then(Value::as_i64)
        else {
            continue;
        };
        let Some(started_at) = iso_utc(start_ms) else {
            continue;
        };
        let sport_code = info
            .get("sportType")
            .or_else(|| summary.get("sportType"))
            .and_then(Value::as_i64)
            .unwrap_or(117);
        let (activity, sport_name, known) = sport_info(sport_code);
        let end_ms = info.get("endTime").and_then(Value::as_i64);
        let duration_ms = summary
            .get("totalTime")
            .and_then(|v| number_of(Some(v)))
            .filter(|&v| v > 0.0)
            .map(|v| v.round() as i64)
            .or_else(|| end_ms.map(|e| (e - start_ms).max(0)))
            .unwrap_or(0);
        let duration_sec = (duration_ms / 1_000).max(0);
        let distance_m = summary
            .get("totalDistance")
            .or_else(|| info.get("totalDistance"))
            .and_then(|v| number_of(Some(v)))
            .filter(|&v| v > 0.0)
            .map(|v| (v * 100.0).round() / 100.0);
        let avg_hr = info
            .get("attribute")
            .and_then(Value::as_str)
            .and_then(avg_heart_rate_from_attr);
        let device = device_code(info);
        let digest = short_digest(&format!("{start_ms}\0{sport_code}"));
        let source_id = format!("{SOURCE}:{digest}");
        let time_zone = info.get("timeZone").and_then(Value::as_str);

        objects.push(json!({
            "id": format!("{SOURCE}-workout-{digest}"),
            "typeId": "core.workout",
            "title": format!("{sport_name} {}", &started_at[..10]),
            "props": {
                "activity": activity,
                "startedAt": started_at,
                "durationSec": duration_sec,
                "distanceM": distance_m,
                "avgHeartRate": avg_hr,
                "calories": null,
                "exercises": [],
                "source": SOURCE,
                "sourceId": source_id,
                "deviceId": device_prop(&device),
            },
            "content": {
                "huaweiHealth": {
                    "version": 2,
                    "sport": {
                        "code": sport_code,
                        "name": sport_name,
                        "activity": activity,
                        "known": known,
                    },
                    "timeZone": time_zone,
                    "startTimeMs": start_ms,
                    "durationMs": duration_ms,
                }
            },
        }));
    }
    ParsedHuaweiPage {
        metrics: Vec::new(),
        objects,
        record_count,
    }
}

pub(crate) fn parse_blood_pressure(page: &Value) -> ParsedHuaweiPage {
    let mut objects = Vec::new();
    let mut record_count = 0_usize;
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return ParsedHuaweiPage {
            metrics: Vec::new(),
            objects,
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
            if sp.get("key").and_then(Value::as_str) != Some("BLOODPRESSURE") {
                continue;
            }
            let Some(payload) = parse_embedded_json(sp) else {
                continue;
            };
            let (Some(sys), Some(dia)) = (
                number_of(payload.get("BLOOD_PRESSURE_SYSTOLIC")),
                number_of(payload.get("BLOOD_PRESSURE_DIASTOLIC")),
            ) else {
                continue;
            };
            let Some(start_ms) = sp
                .get("startTime")
                .or_else(|| info.get("startTime"))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            let Some(measured_at) = iso_utc(start_ms) else {
                continue;
            };
            let pulse = number_of(payload.get("sphygmus")).map(|v| v.round() as i64);
            let digest = short_digest(&format!("{device}\0{start_ms}"));
            let source_id = format!("{SOURCE}:bp:{digest}");
            let mut content = json!({});
            if let Some(tz) = info.get("timeZone").and_then(Value::as_str) {
                content["timeZone"] = Value::String(tz.to_owned());
            }
            objects.push(json!({
                "id": format!("{SOURCE}-bp-{digest}"),
                "typeId": "core.blood-pressure",
                "title": format!("Давление {}", &measured_at[..10]),
                "props": {
                    "measuredAt": measured_at,
                    "systolicMmHg": sys.round() as i64,
                    "diastolicMmHg": dia.round() as i64,
                    "pulseBpm": pulse,
                    "source": SOURCE,
                    "sourceId": source_id,
                    "deviceId": device_prop(&device),
                },
                "content": content,
            }));
        }
    }
    ParsedHuaweiPage {
        metrics: Vec::new(),
        objects,
        record_count,
    }
}

pub(crate) fn parse_body_measurement(page: &Value) -> ParsedHuaweiPage {
    let mut objects = Vec::new();
    let mut record_count = 0_usize;
    let Some(infos) = page.get("detailInfos").and_then(Value::as_array) else {
        return ParsedHuaweiPage {
            metrics: Vec::new(),
            objects,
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
            if sp.get("key").and_then(Value::as_str) != Some("WEIGHT_BODYFAT_BROAD") {
                continue;
            }
            let Some(payload) = parse_embedded_json(sp) else {
                continue;
            };
            let Some(start_ms) = sp
                .get("startTime")
                .or_else(|| info.get("startTime"))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            let Some(measured_at) = iso_utc(start_ms) else {
                continue;
            };
            let impedance: Vec<Value> = IMPEDANCE_CHANNELS
                .iter()
                .filter_map(|&(key, path, freq)| {
                    let ohm = number_of(payload.get(key)).filter(|&v| v > 0.0)?;
                    Some(json!({ "path": path, "freqKhz": freq, "ohm": ohm }))
                })
                .collect();
            let method = if impedance.is_empty() {
                "manual"
            } else {
                "bia"
            };
            let digest = short_digest(&format!("{device}\0{start_ms}"));
            let source_id = format!("{SOURCE}:body:{digest}");
            let mut content = json!({ "impedance": impedance });
            if let Some(tz) = info.get("timeZone").and_then(Value::as_str) {
                content["timeZone"] = Value::String(tz.to_owned());
            }
            // Keep vendor-computed composition estimates null; store raw weight and impedance.
            objects.push(json!({
                "id": format!("{SOURCE}-body-{digest}"),
                "typeId": "core.body-measurement",
                "title": format!("Замер тела {}", &measured_at[..10]),
                "props": {
                    "measuredAt": measured_at,
                    "weightKg": number_of(payload.get("bodyWeight")).filter(|&v| v > 0.0),
                    "heightCm": number_of(payload.get("height")).filter(|&v| v > 0.0),
                    "heartRateBpm": number_of(payload.get("heartRate"))
                        .filter(|&v| (20.0..=260.0).contains(&v))
                        .map(|v| v.round() as i64),
                    "method": method,
                    "bodyFatPct": null,
                    "muscleMassKg": null,
                    "skeletalMuscleKg": null,
                    "waterKg": null,
                    "boneMassKg": null,
                    "source": SOURCE,
                    "sourceId": source_id,
                    "deviceId": device_prop(&device),
                },
                "content": content,
            }));
        }
    }
    ParsedHuaweiPage {
        metrics: Vec::new(),
        objects,
        record_count,
    }
}

/// Extract deterministic object IDs from `deleteInfos` on workout, BP, and scale pages.
pub(crate) fn deleted_object_ids(stream: &str, page: &Value) -> Vec<String> {
    let Some(deleted) = page.get("deleteInfos").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in deleted {
        match stream {
            "legacy-2" => {
                if let (Some(start_ms), Some(sport_code)) = (
                    entry.get("startTime").and_then(Value::as_i64),
                    entry.get("sportType").and_then(Value::as_i64),
                ) {
                    let digest = short_digest(&format!("{start_ms}\0{sport_code}"));
                    ids.push(format!("{SOURCE}-workout-{digest}"));
                }
            }
            "point-10002" | "point-10006" => {
                let prefix = if stream == "point-10002" {
                    "bp"
                } else {
                    "body"
                };
                let device = device_code(entry);
                if let Some(start_ms) = entry.get("startTime").and_then(Value::as_i64) {
                    let digest = short_digest(&format!("{device}\0{start_ms}"));
                    ids.push(format!("{SOURCE}-{prefix}-{digest}"));
                }
            }
            _ => {}
        }
    }
    ids
}
