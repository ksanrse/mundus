use serde::{Deserialize, Serialize};

use crate::health::{
    is_canonical_device_kind, CANONICAL_DEVICE_KINDS, CANONICAL_WORKOUT_ACTIVITIES,
};

/// Maximum number of samples accepted in a single internal actor write batch.
pub const MAX_METRICS_APPEND_BATCH: usize = 2_000;

/// Maximum duration of a single interval metric sample (24 hours in seconds).
pub const MAX_SAMPLE_DURATION_SEC: u32 = 86_400;

/// Maximum allowed priority value for source-device deduplication ordering.
pub const MAX_DEVICE_PRIORITY: i32 = 10_000;

/// How samples of one metric combine across time and overlapping devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricAggregation {
    Cumulative,
    Gauge,
}

/// Canonical definition of one built-in metric in `metric_days`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSpec {
    pub metric: &'static str,
    pub unit: &'static str,
    pub aggregation: MetricAggregation,
    pub min_valid: Option<f64>,
    pub max_valid: Option<f64>,
}

const fn spec(
    metric: &'static str,
    unit: &'static str,
    aggregation: MetricAggregation,
    min_valid: Option<f64>,
    max_valid: Option<f64>,
) -> MetricSpec {
    MetricSpec {
        metric,
        unit,
        aggregation,
        min_valid,
        max_valid,
    }
}

/// Built-in vendor-neutral health metric catalog.
pub const CANONICAL_METRICS: &[MetricSpec] = &[
    spec(
        "steps",
        "count",
        MetricAggregation::Cumulative,
        Some(0.0),
        None,
    ),
    spec(
        "floors",
        "count",
        MetricAggregation::Cumulative,
        Some(0.0),
        None,
    ),
    spec(
        "altitude_gain_m",
        "m",
        MetricAggregation::Cumulative,
        Some(0.0),
        None,
    ),
    spec(
        "active_time_sec",
        "sec",
        MetricAggregation::Cumulative,
        Some(0.0),
        Some(86_400.0),
    ),
    spec(
        "in_bed",
        "sec",
        MetricAggregation::Cumulative,
        Some(1.0),
        Some(86_400.0),
    ),
    spec(
        "heart_rate",
        "bpm",
        MetricAggregation::Gauge,
        Some(20.0),
        Some(260.0),
    ),
    spec(
        "resting_heart_rate",
        "bpm",
        MetricAggregation::Gauge,
        Some(20.0),
        Some(200.0),
    ),
    spec(
        "hrv_rmssd_ms",
        "ms",
        MetricAggregation::Gauge,
        Some(0.0),
        Some(1_000.0),
    ),
    spec(
        "hrv_sdnn_ms",
        "ms",
        MetricAggregation::Gauge,
        Some(0.0),
        Some(1_000.0),
    ),
    spec(
        "spo2",
        "pct",
        MetricAggregation::Gauge,
        Some(50.0),
        Some(100.0),
    ),
    spec(
        "respiratory_rate",
        "brpm",
        MetricAggregation::Gauge,
        Some(2.0),
        Some(120.0),
    ),
    spec(
        "skin_temp_c",
        "c",
        MetricAggregation::Gauge,
        Some(20.0),
        Some(45.0),
    ),
    spec(
        "body_temp_c",
        "c",
        MetricAggregation::Gauge,
        Some(30.0),
        Some(45.0),
    ),
    spec(
        "wrist_temp_delta_c",
        "c",
        MetricAggregation::Gauge,
        Some(-10.0),
        Some(10.0),
    ),
    spec(
        "altitude_m",
        "m",
        MetricAggregation::Gauge,
        Some(-500.0),
        Some(10_000.0),
    ),
    spec(
        "stress_score",
        "score",
        MetricAggregation::Gauge,
        Some(0.0),
        Some(100.0),
    ),
    spec(
        "vo2_max",
        "ml_kg_min",
        MetricAggregation::Gauge,
        Some(5.0),
        Some(120.0),
    ),
    spec(
        "blood_glucose_mmol",
        "mmol_l",
        MetricAggregation::Gauge,
        Some(0.5),
        Some(60.0),
    ),
];

/// Look up a built-in metric specification by canonical name.
pub fn canonical_metric(name: &str) -> Option<&'static MetricSpec> {
    CANONICAL_METRICS.iter().find(|s| s.metric == name)
}

/// Returns true for namespaced custom metrics formatted as `vendor.metric`.
pub fn is_valid_custom_metric_name(name: &str) -> bool {
    if name.len() > 64 {
        return false;
    }
    let Some((vendor, metric)) = name.split_once('.') else {
        return false;
    };
    is_snake_segment(vendor) && is_snake_segment(metric)
}

fn is_snake_segment(seg: &str) -> bool {
    let mut bytes = seg.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_valid_custom_unit(unit: &str) -> bool {
    !unit.is_empty()
        && unit.len() <= 32
        && unit.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'/' | b'-')
        })
}

/// Self-describing health catalog returned by `metrics.catalog`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthCatalog {
    pub metrics: &'static [MetricSpec],
    pub workout_activities: &'static [&'static str],
    pub device_kinds: &'static [&'static str],
}

/// Build the static health catalog for Atlas and connectors.
pub fn health_catalog() -> HealthCatalog {
    HealthCatalog {
        metrics: CANONICAL_METRICS,
        workout_activities: CANONICAL_WORKOUT_ACTIVITIES,
        device_kinds: CANONICAL_DEVICE_KINDS,
    }
}

/// One physical measurement sample routed into `metric_days`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSampleInput {
    pub source: String,
    #[serde(default)]
    pub device_id: String,
    pub metric: String,
    pub unit: String,
    pub start_ms: i64,
    #[serde(default)]
    pub duration_sec: u32,
    pub value: f64,
}

/// Summary returned by `metrics.append`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricAppendResult {
    pub days_updated: usize,
    pub samples_stored: usize,
}

/// Read query parameters for `metrics.query`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricQueryParams {
    pub metric: String,
    pub from_ms: i64,
    pub to_ms: i64,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub bucket: Option<String>,
    #[serde(default)]
    pub tz_offset_min: Option<i32>,
    #[serde(default)]
    pub dedupe: Option<String>,
}

/// One raw sample returned by `metrics.query`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSampleOut {
    pub start_ms: i64,
    pub duration_sec: u32,
    pub value: f64,
    pub source: String,
    pub device_id: String,
}

/// One aggregated time bucket returned by `metrics.query`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricBucketOut {
    pub start_ms: i64,
    pub end_ms: i64,
    pub count: u64,
    pub min: f64,
    pub max: f64,
    pub sum: f64,
    pub avg: f64,
}

/// Inventory row returned by `metrics.series`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricSeriesSummary {
    pub metric: String,
    pub unit: String,
    pub source: String,
    pub device_id: String,
    pub first_day_utc: String,
    pub last_day_utc: String,
    pub total_samples: u64,
    pub day_count: u64,
}

/// Device metadata row stored in `source_devices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDevice {
    pub source: String,
    pub device_id: String,
    pub display_name: String,
    pub vendor_model: String,
    pub device_kind: String,
    pub priority: i32,
    pub first_seen_at: String,
    pub last_seen_at: String,
    pub updated_at: String,
}

/// Patch payload accepted by `metrics.devices.upsert`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDeviceUpsert {
    pub source: String,
    pub device_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub vendor_model: Option<String>,
    #[serde(default)]
    pub device_kind: Option<String>,
    #[serde(default)]
    pub priority: Option<i32>,
    #[serde(default)]
    pub preserve_user_fields: bool,
}

/// Validate a `source_devices` upsert payload at the boundary.
pub fn validate_source_device_upsert(input: &SourceDeviceUpsert) -> Result<(), String> {
    if input.source.trim().is_empty() || input.source.contains('|') {
        return Err("source device source must be non-empty and must not contain '|'".into());
    }
    if input.device_id.trim().is_empty() || input.device_id.contains('|') {
        return Err("source device deviceId must be non-empty and must not contain '|'".into());
    }
    if let Some(kind) = input.device_kind.as_deref() {
        if !is_canonical_device_kind(kind) {
            return Err(format!("unsupported source deviceKind {kind:?}"));
        }
    }
    if let Some(priority) = input.priority {
        if !(0..=MAX_DEVICE_PRIORITY).contains(&priority) {
            return Err(format!(
                "source device priority must be in 0..={MAX_DEVICE_PRIORITY}"
            ));
        }
    }
    Ok(())
}

/// Validate one sample at the boundary before entering storage.
pub fn validate_sample(sample: &MetricSampleInput) -> Result<(), String> {
    if sample.source.trim().is_empty() || sample.source.contains('|') {
        return Err("metric sample source must be non-empty and must not contain '|'".into());
    }
    if sample.device_id.contains('|') {
        return Err("metric sample deviceId must not contain '|'".into());
    }
    if sample.metric.trim().is_empty() || sample.metric.contains('|') {
        return Err("metric sample metric must be non-empty and must not contain '|'".into());
    }
    if sample.start_ms < 0 {
        return Err("metric sample startMs must be >= 0".into());
    }
    if sample.duration_sec > MAX_SAMPLE_DURATION_SEC {
        return Err(format!(
            "metric sample durationSec must be <= {MAX_SAMPLE_DURATION_SEC}"
        ));
    }
    if !sample.value.is_finite() {
        return Err("metric sample value must be a finite number".into());
    }
    if let Some(spec) = canonical_metric(&sample.metric) {
        if sample.unit != spec.unit {
            return Err(format!(
                "metric {:?} requires canonical unit {:?}, got {:?}",
                sample.metric, spec.unit, sample.unit
            ));
        }
        if let Some(min) = spec.min_valid {
            if sample.value < min {
                return Err(format!(
                    "metric {:?} value {} is below minimum {}",
                    sample.metric, sample.value, min
                ));
            }
        }
        if let Some(max) = spec.max_valid {
            if sample.value > max {
                return Err(format!(
                    "metric {:?} value {} exceeds maximum {}",
                    sample.metric, sample.value, max
                ));
            }
        }
    } else {
        if !is_valid_custom_metric_name(&sample.metric) {
            return Err(format!(
                "unknown metric {:?}; use a canonical metric or vendor.metric format",
                sample.metric
            ));
        }
        if !is_valid_custom_unit(&sample.unit) {
            return Err(format!(
                "custom metric {:?} unit {:?} must be non-empty lowercase ASCII (<= 32 chars)",
                sample.metric, sample.unit
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(metric: &str, unit: &str, value: f64) -> MetricSampleInput {
        MetricSampleInput {
            source: "huawei-health".into(),
            device_id: "watch-1".into(),
            metric: metric.into(),
            unit: unit.into(),
            start_ms: 1_700_000_000_000,
            duration_sec: 60,
            value,
        }
    }

    #[test]
    fn canonical_and_namespaced_metrics_validate_units_and_ranges() {
        assert!(validate_sample(&sample("steps", "count", 42.0)).is_ok());
        assert!(validate_sample(&sample("spo2", "pct", 98.0)).is_ok());
        assert!(validate_sample(&sample("garmin.body_battery", "score", 75.0)).is_ok());

        assert!(validate_sample(&sample("spo2", "ratio", 0.98))
            .expect_err("wrong unit")
            .contains("canonical unit"));
        assert!(validate_sample(&sample("heart_rate", "bpm", 300.0))
            .expect_err("out of range")
            .contains("exceeds maximum"));
        assert!(validate_sample(&sample("steps", "count", -1.0))
            .expect_err("negative steps")
            .contains("below minimum"));
        assert!(validate_sample(&sample("heartRate", "bpm", 70.0))
            .expect_err("unnamespaced unknown")
            .contains("vendor.metric"));
        assert!(
            validate_sample(&sample("garmin.body_battery", "Score", 50.0))
                .expect_err("uppercase custom unit")
                .contains("lowercase")
        );
    }

    #[test]
    fn source_device_validation_bounds_kind_and_priority() {
        let ok = SourceDeviceUpsert {
            source: "huawei-health".into(),
            device_id: "293816419".into(),
            display_name: Some("Watch GT".into()),
            vendor_model: None,
            device_kind: Some("watch".into()),
            priority: Some(10),
            preserve_user_fields: false,
        };
        assert!(validate_source_device_upsert(&ok).is_ok());
        assert!(validate_source_device_upsert(&SourceDeviceUpsert {
            device_kind: Some("toaster".into()),
            ..ok.clone()
        })
        .is_err());
        assert!(validate_source_device_upsert(&SourceDeviceUpsert {
            priority: Some(10_001),
            ..ok
        })
        .is_err());
    }
}
