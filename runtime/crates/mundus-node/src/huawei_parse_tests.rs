use serde_json::json;

use super::*;
use crate::connector_writes::validated_object_write;

#[test]
fn legacy_sports_keeps_dry_facts_and_skips_calories_and_distance() {
    let page = json!({
        "data": {
            "20261225": [{
                "startTime": 1_798_179_300_000_i64,
                "endTime": 1_798_179_360_000_i64,
                "deviceCode": 293816419,
                "sportBasicInfos": [{
                    "steps": 22,
                    "distance": 14,
                    "calorie": 221,
                    "altitude": 3.5,
                    "floor": 1
                }]
            }]
        }
    });
    let parsed = parse_page("legacy-1", &page).expect("parse legacy-1");
    assert_eq!(parsed.record_count, 1);
    let mut names: Vec<&str> = parsed.metrics.iter().map(|m| m.metric.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["altitude_gain_m", "floors", "steps"]);
    assert_eq!(parsed.metrics[0].device_id, "293816419");
}

#[test]
fn legacy_workout_computes_avg_hr_and_drops_raw_track_and_calories() {
    let page = json!({
        "detailInfos": [{
            "startTime": 1_604_928_386_000_i64,
            "endTime": 1_604_931_041_000_i64,
            "deviceCode": 181820173,
            "timeZone": "+0300",
            "sportType": 101,
            "attribute": "HW_EXT_TRACK_DETAIL@istp=h-r;k=1604928391000;v=100;\ntp=h-r;k=1604928396000;v=120;\nHW_EXT_TRACK_SIMPLIFY@is{\"totalDistance\":5200,\"totalCalories\":410000,\"totalTime\":2655000}"
        }]
    });
    let parsed = parse_page("legacy-2", &page).expect("parse legacy-2");
    assert_eq!(parsed.objects.len(), 1);
    let obj = &parsed.objects[0];
    assert_eq!(obj["props"]["avgHeartRate"], json!(110));
    assert_eq!(obj["props"]["calories"], json!(null));
    assert_eq!(obj["props"]["distanceM"], json!(5200.0));
    assert_eq!(obj["props"]["deviceId"], json!("181820173"));
    assert!(obj["content"]["huaweiHealth"].get("raw").is_none());
    validated_object_write(obj).expect("workout validates canonically");
}

#[test]
fn legacy_sleep_splits_sessions_and_merges_contiguous_stages() {
    let t0 = 1_798_146_000_000_i64;
    let page = json!({
        "detailInfos": [{
            "deviceCode": 293816419,
            "timeZone": "+0300",
            "samplePoints": [
                { "startTime": t0, "endTime": t0 + 60_000, "key": "PROFESSIONAL_SLEEP_SHALLOW" },
                { "startTime": t0 + 60_000, "endTime": t0 + 120_000, "key": "PROFESSIONAL_SLEEP_SHALLOW" },
                { "startTime": t0 + 120_000, "endTime": t0 + 180_000, "key": "PROFESSIONAL_SLEEP_DEEP" },
                { "startTime": t0 + 7_200_000, "endTime": t0 + 7_260_000, "key": "PROFESSIONAL_SLEEP_NOON" }
            ]
        }]
    });
    let parsed = parse_page("legacy-9", &page).expect("parse legacy-9");
    assert_eq!(parsed.objects.len(), 2);
    let night = &parsed.objects[0];
    assert_eq!(night["props"]["lightSec"], json!(120));
    assert_eq!(night["props"]["deepSec"], json!(60));
    assert_eq!(night["props"]["isNap"], json!(false));
    assert_eq!(
        night["content"]["stages"].as_array().expect("stages").len(),
        2
    );
    assert_eq!(parsed.objects[1]["props"]["isNap"], json!(true));
    for obj in &parsed.objects {
        validated_object_write(obj).expect("sleep validates canonically");
    }
}

#[test]
fn body_measurement_maps_all_12_impedance_channels_and_nulls_vendor_estimates() {
    let payload = json!({
        "bodyWeight": 98.15,
        "height": 183,
        "heartRate": 85,
        "bodyFatRate": 30.9,
        "muscleMass": 63.0,
        "lfrfImpedance": 524.2, "lfrfHfImpedance": 471.5,
        "lhrhImpedance": 585.8, "lhrhHfImpedance": 535.2,
        "lhlfImpedance": 581.6, "lhlfHfImpedance": 531.8,
        "rhrfImpedance": 584.8, "rhrfHfImpedance": 535.0,
        "lhrfImpedance": 581.2, "lhrfHfImpedance": 532.7,
        "rhlfImpedance": 585.4, "rhlfHfImpedance": 534.7
    });
    let page = json!({
        "detailInfos": [{
            "deviceCode": 217316360,
            "timeZone": "+0300",
            "samplePoints": [{
                "startTime": 1_797_228_724_908_i64,
                "endTime": 1_797_228_724_908_i64,
                "key": "WEIGHT_BODYFAT_BROAD",
                "value": payload.to_string()
            }]
        }]
    });
    let parsed = parse_page("point-10006", &page).expect("parse point-10006");
    let obj = &parsed.objects[0];
    assert_eq!(obj["props"]["method"], json!("bia"));
    assert_eq!(obj["props"]["bodyFatPct"], json!(null));
    assert_eq!(obj["props"]["muscleMassKg"], json!(null));
    assert_eq!(
        obj["content"]["impedance"].as_array().expect("imp").len(),
        12
    );
    validated_object_write(obj).expect("body measurement validates canonically");
}

#[test]
fn hr_stress_spo2_bp_altitude_skin_temp_and_in_bed_parse() {
    let hr = parse_page(
        "legacy-7",
        &json!({ "detailInfos": [{ "deviceCode": 1, "samplePoints": [
            { "startTime": 1_798_157_100_000_i64, "endTime": 1_798_157_160_000_i64, "key": "DATA_POINT_DYNAMIC_HEARTRATE", "value": "53.0" },
            { "startTime": 1_798_157_160_000_i64, "endTime": 1_798_157_220_000_i64, "key": "DATA_POINT_REST_HEARTRATE", "value": "48.0" }
        ]}]}),
    ).expect("hr");
    assert_eq!(hr.metrics.len(), 2);
    assert_eq!(hr.metrics[1].metric, "resting_heart_rate");

    let stress = parse_page(
        "legacy-11",
        &json!({ "detailInfos": [{ "deviceCode": 1, "samplePoints": [
            { "startTime": 1_798_107_638_000_i64, "endTime": 1_798_107_694_000_i64, "key": "STRESS_DATA", "value": "{\"score\":42}" }
        ]}]}),
    ).expect("stress");
    assert_eq!(stress.metrics[0].metric, "stress_score");

    let spo2 = parse_page(
        "legacy-16",
        &json!({ "detailInfos": [{ "deviceCode": 1, "samplePoints": [
            { "startTime": 1_798_106_820_000_i64, "endTime": 1_798_106_880_000_i64, "key": "BLOOD_OXYGEN_SATURATION", "value": "{\"avgSaturation\":98.0}" }
        ]}]}),
    ).expect("spo2");
    assert_eq!(spo2.metrics[0].value, 98.0);

    let bp = parse_page(
        "point-10002",
        &json!({ "detailInfos": [{ "deviceCode": 2, "samplePoints": [
            { "startTime": 1_700_463_938_756_i64, "key": "BLOODPRESSURE", "value": "{\"BLOOD_PRESSURE_SYSTOLIC\":130,\"BLOOD_PRESSURE_DIASTOLIC\":78,\"sphygmus\":76}" }
        ]}]}),
    ).expect("bp");
    validated_object_write(&bp.objects[0]).expect("bp validates");

    let alt = parse_page(
        "point-200003",
        &json!({ "detailInfos": [{ "deviceCode": 1, "samplePoints": [
            { "startTime": 1_719_588_479_000_i64, "key": "ALTITUDE", "value": "{\"altitude\":11}" }
        ]}]}),
    )
    .expect("alt");
    assert_eq!(alt.metrics[0].metric, "altitude_m");

    let temp = parse_page(
        "point-400012",
        &json!({ "detailInfos": [{ "deviceCode": 1, "samplePoints": [
            { "startTime": 1_662_839_760_000_i64, "key": "SKIN_TEMPERATURE", "value": "{\"skinTemperature\":30.7}" }
        ]}]}),
    ).expect("temp");
    assert_eq!(temp.metrics[0].metric, "skin_temp_c");

    let bed = parse_page(
        "point-500010",
        &json!({ "detailInfos": [{ "deviceCode": 1, "samplePoints": [
            { "startTime": 1_664_181_159_000_i64, "key": "SLEEP_ON_OFF_BED_RECORD", "value": "{\"bedTime\":1664146831000,\"risingTime\":1664180559000}" }
        ]}]}),
    ).expect("in_bed");
    assert_eq!(bed.metrics[0].metric, "in_bed");
    assert_eq!(bed.metrics[0].start_ms, 1_664_146_831_000);
    assert!(parse_page("statistics-1", &json!({})).is_err());
}

#[test]
fn legacy_sports_sums_multiple_entries_in_same_minute() {
    let page = json!({
        "data": {
            "20261225": [{
                "startTime": 1_798_179_300_000_i64,
                "endTime": 1_798_179_360_000_i64,
                "deviceCode": 293816419,
                "sportBasicInfos": [
                    { "steps": 22, "floor": 1, "altitude": 2.5 },
                    { "steps": 18, "floor": 2, "altitude": 1.5 }
                ]
            }]
        }
    });
    let parsed = parse_page("legacy-1", &page).expect("parse legacy-1");
    let steps = parsed
        .metrics
        .iter()
        .find(|m| m.metric == "steps")
        .expect("steps");
    let floors = parsed
        .metrics
        .iter()
        .find(|m| m.metric == "floors")
        .expect("floors");
    let alt = parsed
        .metrics
        .iter()
        .find(|m| m.metric == "altitude_gain_m")
        .expect("alt");
    assert_eq!(steps.value, 40.0);
    assert_eq!(floors.value, 3.0);
    assert_eq!(alt.value, 4.0);
}

#[test]
fn sleep_stitching_merges_across_pages_clips_overlaps_and_marks_gaps() {
    let t0 = 1_798_146_000_000_i64;
    let page1 = json!({
        "detailInfos": [{
            "deviceCode": 293816419,
            "timeZone": "+0300",
            "samplePoints": [
                { "startTime": t0, "endTime": t0 + 120_000, "key": "PROFESSIONAL_SLEEP_SHALLOW" },
                { "startTime": t0 + 60_000, "endTime": t0 + 180_000, "key": "PROFESSIONAL_SLEEP_DEEP" }
            ]
        }]
    });
    let (p1_objs, _) = crate::huawei_sleep::parse_legacy_sleep(&page1).expect("p1");
    let stored_p1 = json!({
        "id": p1_objs[0]["id"],
        "typeId": "core.sleep",
        "propsJson": p1_objs[0]["props"],
        "contentJson": p1_objs[0]["content"],
    });
    let page2 = json!({
        "detailInfos": [{
            "deviceCode": 293816419,
            "timeZone": "+0300",
            "samplePoints": [
                { "startTime": t0 - 120_000, "endTime": t0 - 60_000, "key": "PROFESSIONAL_SLEEP_SHALLOW" },
                { "startTime": t0 + 300_000, "endTime": t0 + 360_000, "key": "PROFESSIONAL_SLEEP_DREAM" }
            ]
        }]
    });
    let (by_dev, _) = crate::huawei_sleep::extract_legacy_sleep_points(&page2).expect("p2");
    let (stitched, superseded) = crate::huawei_sleep::stitch_sleep_sessions(
        "293816419",
        &[stored_p1],
        by_dev["293816419"].clone(),
    );
    assert_eq!(stitched.len(), 1);
    assert_eq!(superseded.len(), 1);
    assert_eq!(superseded[0], p1_objs[0]["id"].as_str().expect("id"));
    let s = &stitched[0];
    let p = &s["props"];
    let unknown_sec: i64 = s["content"]["stages"]
        .as_array()
        .expect("stages")
        .iter()
        .filter(|span| span["stage"] == "unknown")
        .map(|span| {
            let a = chrono::DateTime::parse_from_rfc3339(span["startedAt"].as_str().expect("s"))
                .expect("s")
                .timestamp();
            let b = chrono::DateTime::parse_from_rfc3339(span["endedAt"].as_str().expect("e"))
                .expect("e")
                .timestamp();
            b - a
        })
        .sum();
    let total = p["deepSec"].as_i64().expect("deep")
        + p["lightSec"].as_i64().expect("light")
        + p["remSec"].as_i64().expect("rem")
        + p["awakeSec"].as_i64().expect("awake")
        + unknown_sec;
    assert_eq!(total, p["durationSec"].as_i64().expect("duration"));
    assert_eq!(unknown_sec, 180);
    assert_eq!(p["deepSec"], json!(60));
    validated_object_write(s).expect("stitched validates canonically");
}

#[test]
fn workout_id_matches_js_sha256_vector() {
    let page = json!({
        "detailInfos": [{
            "startTime": 1_710_466_320_000_i64,
            "endTime": 1_710_468_960_000_i64,
            "sportType": 4,
            "deviceCode": 1
        }]
    });
    let parsed = parse_page("legacy-2", &page).expect("parse");
    assert_eq!(
        parsed.objects[0]["id"],
        json!("huawei-health-workout-ebd0349711c7b8666482720cadd1c1ac")
    );
}
