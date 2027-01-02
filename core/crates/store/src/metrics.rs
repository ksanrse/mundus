//! Compact device-aware time-series storage (`metric_days`) and device registry.
//!
//! Each row stores all samples for `(source, device_id, metric, day_utc)` as a
//! sorted JSON array of `[offset_sec, duration_sec, value]` triples alongside
//! precomputed `(sample_count, min_val, max_val, sum_val)` rollups. Keeping
//! `metric_days` local-first avoids emitting unknown entity types to older P2P
//! peers in this wave.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use domain::metrics::{validate_sample, MetricAppendResult, MetricSampleInput};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

mod devices;
mod query;

pub use devices::{
    list_source_devices, load_device_priorities, touch_source_device, upsert_source_device,
};
pub use query::{list_series, query_metrics};

pub(crate) const DAY_MS: i64 = 86_400_000;
pub(crate) const HOUR_MS: i64 = 3_600_000;
pub(crate) const MINUTE_MS: i64 = 60_000;

pub(crate) fn day_utc_and_offset(start_ms: i64) -> Result<(String, i64), String> {
    let dt = DateTime::<Utc>::from_timestamp_millis(start_ms)
        .ok_or_else(|| format!("startMs out of timestamp range: {start_ms}"))?;
    let day = dt.format("%Y-%m-%d").to_string();
    let day_start_ms = dt
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "invalid UTC midnight".to_string())?
        .and_utc()
        .timestamp_millis();
    Ok((day, (start_ms - day_start_ms) / 1_000))
}

pub(crate) fn day_start_ms(day_utc: &str) -> Result<i64, String> {
    let date = NaiveDate::parse_from_str(day_utc, "%Y-%m-%d")
        .map_err(|error| format!("invalid day_utc {day_utc:?}: {error}"))?;
    Ok(date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| "invalid UTC midnight".to_string())?
        .and_utc()
        .timestamp_millis())
}

pub(crate) fn parse_samples(raw: &str) -> BTreeMap<(i64, u32), f64> {
    let mut out = BTreeMap::new();
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(raw) else {
        return out;
    };
    for item in items {
        let Some(arr) = item.as_array() else {
            continue;
        };
        if arr.len() != 3 {
            continue;
        }
        let (Some(off), Some(dur), Some(val)) = (arr[0].as_i64(), arr[1].as_u64(), arr[2].as_f64())
        else {
            continue;
        };
        if let Ok(dur) = u32::try_from(dur) {
            if val.is_finite() {
                out.insert((off, dur), val);
            }
        }
    }
    out
}

fn row_stats(samples: &BTreeMap<(i64, u32), f64>) -> (i64, Option<f64>, Option<f64>, Option<f64>) {
    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;
    let mut sum_val = 0.0_f64;
    for &v in samples.values() {
        min_val = min_val.min(v);
        max_val = max_val.max(v);
        sum_val += v;
    }
    if samples.is_empty() {
        (0, None, None, None)
    } else {
        (
            samples.len() as i64,
            Some(min_val),
            Some(max_val),
            Some(sum_val),
        )
    }
}

fn check_existing_metric_unit(conn: &Connection, metric: &str, unit: &str) -> Result<(), String> {
    let mut stmt = conn
        .prepare("SELECT DISTINCT unit FROM metric_days WHERE metric = ?1")
        .map_err(|error| error.to_string())?;
    let units = stmt
        .query_map(params![metric], |row| row.get::<_, String>(0))
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    for existing in units {
        if existing != unit {
            return Err(format!(
                "conflicting unit for metric {metric:?}: stored {existing:?} vs incoming {unit:?}"
            ));
        }
    }
    Ok(())
}

/// Idempotently merge a batch of metric samples into `metric_days`.
pub fn append_samples(
    tx: &Transaction<'_>,
    samples: &[MetricSampleInput],
) -> Result<MetricAppendResult, String> {
    if samples.is_empty() {
        return Ok(MetricAppendResult {
            days_updated: 0,
            samples_stored: 0,
        });
    }
    type GroupKey = (String, String, String, String);
    type GroupEntry = (String, Vec<(i64, u32, f64)>);
    let mut grouped: BTreeMap<GroupKey, GroupEntry> = BTreeMap::new();
    let mut metric_units: BTreeMap<String, String> = BTreeMap::new();
    let mut seen_devices: BTreeSet<(String, String)> = BTreeSet::new();

    for sample in samples {
        validate_sample(sample)?;
        if let Some(prev_unit) = metric_units.get(&sample.metric) {
            if prev_unit != &sample.unit {
                return Err(format!(
                    "conflicting unit for metric {:?}: {:?} vs {:?}",
                    sample.metric, prev_unit, sample.unit
                ));
            }
        } else {
            metric_units.insert(sample.metric.clone(), sample.unit.clone());
        }
        let (day_utc, offset_sec) = day_utc_and_offset(sample.start_ms)?;
        if !sample.device_id.is_empty() {
            seen_devices.insert((sample.source.clone(), sample.device_id.clone()));
        }
        let key = (
            sample.source.clone(),
            sample.device_id.clone(),
            sample.metric.clone(),
            day_utc,
        );
        let entry = grouped
            .entry(key)
            .or_insert_with(|| (sample.unit.clone(), Vec::new()));
        entry
            .1
            .push((offset_sec, sample.duration_sec, sample.value));
    }

    for (metric, unit) in &metric_units {
        check_existing_metric_unit(tx, metric, unit)?;
    }

    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    for (source, device_id) in seen_devices {
        touch_source_device(tx, &source, &device_id, &now)?;
    }

    let mut days_updated = 0_usize;
    let mut samples_stored = 0_usize;
    for ((source, device_id, metric, day_utc), (unit, points)) in grouped {
        let id = format!("{source}|{device_id}|{metric}|{day_utc}");
        let existing: Option<String> = tx
            .query_row(
                "SELECT samples_json FROM metric_days WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let mut merged = existing.as_deref().map(parse_samples).unwrap_or_default();
        for (offset_sec, duration_sec, value) in points {
            merged.insert((offset_sec, duration_sec), value);
        }
        let (count, min_val, max_val, sum_val) = row_stats(&merged);
        let encoded = serde_json::to_string(
            &merged
                .iter()
                .map(|(&(off, dur), &val)| json!([off, dur, val]))
                .collect::<Vec<_>>(),
        )
        .map_err(|error| error.to_string())?;
        tx.execute(
            "INSERT INTO metric_days
                (id, source, device_id, metric, unit, day_utc,
                 sample_count, min_val, max_val, sum_val, samples_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(source, device_id, metric, day_utc) DO UPDATE SET
                sample_count = excluded.sample_count,
                min_val = excluded.min_val,
                max_val = excluded.max_val,
                sum_val = excluded.sum_val,
                samples_json = excluded.samples_json,
                updated_at = excluded.updated_at",
            params![
                id, source, device_id, metric, unit, day_utc, count, min_val, max_val, sum_val,
                encoded, now,
            ],
        )
        .map_err(|error| error.to_string())?;
        days_updated += 1;
        samples_stored += count as usize;
    }

    Ok(MetricAppendResult {
        days_updated,
        samples_stored,
    })
}

#[cfg(test)]
#[path = "metrics_tests.rs"]
mod tests;
