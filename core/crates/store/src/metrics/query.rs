use std::collections::{BTreeMap, BTreeSet, HashMap};

use domain::metrics::{
    canonical_metric, MetricAggregation, MetricBucketOut, MetricQueryParams, MetricSampleOut,
    MetricSeriesSummary,
};
use rusqlite::Connection;
use serde_json::{json, Value};

use super::devices::load_device_priorities;
use super::{day_start_ms, day_utc_and_offset, parse_samples, DAY_MS, HOUR_MS, MINUTE_MS};

#[derive(Clone, Copy, PartialEq, Eq)]
enum DedupeMode {
    None,
    Priority,
}

impl DedupeMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Priority => "priority",
        }
    }
}

struct StoredRow {
    source: String,
    device_id: String,
    unit: String,
    day_utc: String,
    sample_count: i64,
    min_val: Option<f64>,
    max_val: Option<f64>,
    sum_val: Option<f64>,
    samples_json: String,
}

fn load_rows(conn: &Connection, params: &MetricQueryParams) -> Result<Vec<StoredRow>, String> {
    let (from_day, _) = day_utc_and_offset(params.from_ms)?;
    let (to_day, _) = day_utc_and_offset(params.to_ms.saturating_sub(1))?;
    let mut sql = String::from(
        "SELECT source, device_id, unit, day_utc, sample_count, min_val, max_val, sum_val, samples_json
         FROM metric_days
         WHERE metric = ?1 AND day_utc >= ?2 AND day_utc <= ?3",
    );
    let mut values: Vec<rusqlite::types::Value> =
        vec![params.metric.clone().into(), from_day.into(), to_day.into()];
    if let Some(source) = params.source.as_deref() {
        values.push(source.to_string().into());
        sql.push_str(&format!(" AND source = ?{}", values.len()));
    }
    if let Some(device_id) = params.device_id.as_deref() {
        values.push(device_id.to_string().into());
        sql.push_str(&format!(" AND device_id = ?{}", values.len()));
    }
    sql.push_str(" ORDER BY day_utc ASC, source ASC, device_id ASC");
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), |row| {
            Ok(StoredRow {
                source: row.get(0)?,
                device_id: row.get(1)?,
                unit: row.get(2)?,
                day_utc: row.get(3)?,
                sample_count: row.get(4)?,
                min_val: row.get(5)?,
                max_val: row.get(6)?,
                sum_val: row.get(7)?,
                samples_json: row.get(8)?,
            })
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(rows)
}

#[derive(Default)]
struct BucketAcc {
    count: u64,
    min: f64,
    max: f64,
    sum: f64,
}

impl BucketAcc {
    fn push_value(&mut self, value: f64) {
        if self.count == 0 {
            self.min = value;
            self.max = value;
        } else {
            self.min = self.min.min(value);
            self.max = self.max.max(value);
        }
        self.count += 1;
        self.sum += value;
    }

    fn push_rollup(&mut self, count: u64, min: f64, max: f64, sum: f64) {
        if count == 0 {
            return;
        }
        if self.count == 0 {
            self.min = min;
            self.max = max;
        } else {
            self.min = self.min.min(min);
            self.max = self.max.max(max);
        }
        self.count += count;
        self.sum += sum;
    }
}

fn resolve_unit(metric: &str, rows: &[StoredRow]) -> Result<String, String> {
    let mut found: Option<&str> = None;
    for row in rows {
        match found {
            None => found = Some(row.unit.as_str()),
            Some(prev) if prev != row.unit => {
                return Err(format!(
                    "conflicting units stored for metric {metric:?}: {prev:?} vs {:?}",
                    row.unit
                ));
            }
            Some(_) => {}
        }
    }
    Ok(found
        .map(str::to_owned)
        .or_else(|| canonical_metric(metric).map(|spec| spec.unit.to_owned()))
        .unwrap_or_default())
}

fn collect_deduped_samples(
    conn: &Connection,
    rows: &[StoredRow],
    from_ms: i64,
    to_ms: i64,
) -> Result<Vec<MetricSampleOut>, String> {
    let priorities = load_device_priorities(conn)?;
    type Rank = (i32, String, String);
    let mut winners: BTreeMap<i64, (Rank, Vec<MetricSampleOut>)> = BTreeMap::new();
    for row in rows {
        let base_ms = day_start_ms(&row.day_utc)?;
        let priority = priorities
            .get(&(row.source.clone(), row.device_id.clone()))
            .copied()
            .unwrap_or(100);
        let rank = (priority, row.source.clone(), row.device_id.clone());
        for ((offset_sec, duration_sec), value) in parse_samples(&row.samples_json) {
            let ts = base_ms + offset_sec * 1_000;
            if ts < from_ms || ts >= to_ms {
                continue;
            }
            let minute = ts.div_euclid(MINUTE_MS);
            let sample = MetricSampleOut {
                start_ms: ts,
                duration_sec,
                value,
                source: row.source.clone(),
                device_id: row.device_id.clone(),
            };
            match winners.get_mut(&minute) {
                None => {
                    winners.insert(minute, (rank.clone(), vec![sample]));
                }
                Some((best_rank, list)) if rank < *best_rank => {
                    *best_rank = rank.clone();
                    list.clear();
                    list.push(sample);
                }
                Some((best_rank, list)) if rank == *best_rank => {
                    list.push(sample);
                }
                Some(_) => {}
            }
        }
    }
    let mut samples: Vec<MetricSampleOut> =
        winners.into_values().flat_map(|(_, list)| list).collect();
    samples.sort_by(|a, b| {
        a.start_ms
            .cmp(&b.start_ms)
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.device_id.cmp(&b.device_id))
    });
    Ok(samples)
}

/// Query raw samples or hour/day buckets over `[from_ms, to_ms)`.
pub fn query_metrics(conn: &Connection, params: &MetricQueryParams) -> Result<Value, String> {
    if params.metric.trim().is_empty() {
        return Err("metrics.query requires non-empty metric".into());
    }
    if params.from_ms >= params.to_ms {
        return Err("metrics.query requires fromMs < toMs".into());
    }
    let tz_offset_min = params.tz_offset_min.unwrap_or(0);
    if !(-840..=840).contains(&tz_offset_min) {
        return Err("metrics.query tzOffsetMin must be in -840..=840".into());
    }
    let bucket_mode = match params.bucket.as_deref() {
        None | Some("raw") => None,
        Some("hour") => Some(("hour", HOUR_MS)),
        Some("day") => Some(("day", DAY_MS)),
        Some(other) => {
            return Err(format!(
                "metrics.query unsupported bucket {other:?}; expected raw, hour, or day"
            ));
        }
    };
    let dedupe = match params.dedupe.as_deref() {
        None | Some("none") => DedupeMode::None,
        Some("priority") => DedupeMode::Priority,
        Some(other) => {
            return Err(format!(
                "metrics.query unsupported dedupe {other:?}; expected none or priority"
            ));
        }
    };
    let aggregation = canonical_metric(&params.metric)
        .map(|spec| spec.aggregation)
        .unwrap_or(MetricAggregation::Gauge);

    let rows = load_rows(conn, params)?;
    let unit = resolve_unit(&params.metric, &rows)?;
    let distinct_devices: BTreeSet<(&str, &str)> = rows
        .iter()
        .map(|r| (r.source.as_str(), r.device_id.as_str()))
        .collect();
    let apply_dedupe = dedupe == DedupeMode::Priority && distinct_devices.len() > 1;

    let Some((bucket_name, bucket_ms)) = bucket_mode else {
        let samples = if apply_dedupe {
            collect_deduped_samples(conn, &rows, params.from_ms, params.to_ms)?
        } else {
            let mut list = Vec::new();
            for row in rows {
                let base_ms = day_start_ms(&row.day_utc)?;
                for ((offset_sec, duration_sec), value) in parse_samples(&row.samples_json) {
                    let ts = base_ms + offset_sec * 1_000;
                    if ts >= params.from_ms && ts < params.to_ms {
                        list.push(MetricSampleOut {
                            start_ms: ts,
                            duration_sec,
                            value,
                            source: row.source.clone(),
                            device_id: row.device_id.clone(),
                        });
                    }
                }
            }
            list.sort_by(|a, b| {
                a.start_ms
                    .cmp(&b.start_ms)
                    .then_with(|| a.source.cmp(&b.source))
                    .then_with(|| a.device_id.cmp(&b.device_id))
            });
            list
        };
        return Ok(json!({
            "metric": params.metric,
            "unit": unit,
            "aggregation": aggregation,
            "dedupe": dedupe.as_str(),
            "samples": samples,
        }));
    };

    let tz_offset_ms = i64::from(tz_offset_min) * 60_000;
    let mut buckets: HashMap<i64, BucketAcc> = HashMap::new();
    if apply_dedupe {
        for sample in collect_deduped_samples(conn, &rows, params.from_ms, params.to_ms)? {
            let idx = (sample.start_ms + tz_offset_ms).div_euclid(bucket_ms);
            buckets.entry(idx).or_default().push_value(sample.value);
        }
    } else {
        for row in rows {
            let base_ms = day_start_ms(&row.day_utc)?;
            let full_day_utc = bucket_name == "day"
                && tz_offset_min == 0
                && base_ms >= params.from_ms
                && base_ms + DAY_MS <= params.to_ms;
            if full_day_utc {
                if let (Some(min), Some(max), Some(sum)) = (row.min_val, row.max_val, row.sum_val) {
                    let idx = base_ms.div_euclid(bucket_ms);
                    buckets.entry(idx).or_default().push_rollup(
                        row.sample_count.max(0) as u64,
                        min,
                        max,
                        sum,
                    );
                    continue;
                }
            }
            for ((offset_sec, _), value) in parse_samples(&row.samples_json) {
                let ts = base_ms + offset_sec * 1_000;
                if ts >= params.from_ms && ts < params.to_ms {
                    let idx = (ts + tz_offset_ms).div_euclid(bucket_ms);
                    buckets.entry(idx).or_default().push_value(value);
                }
            }
        }
    }
    let mut sorted_keys: Vec<i64> = buckets.keys().copied().collect();
    sorted_keys.sort_unstable();
    let out: Vec<MetricBucketOut> = sorted_keys
        .into_iter()
        .filter_map(|idx| {
            let acc = buckets.remove(&idx)?;
            let start_ms = idx * bucket_ms - tz_offset_ms;
            Some(MetricBucketOut {
                start_ms,
                end_ms: start_ms + bucket_ms,
                count: acc.count,
                min: acc.min,
                max: acc.max,
                sum: acc.sum,
                avg: acc.sum / (acc.count as f64),
            })
        })
        .collect();
    Ok(json!({
        "metric": params.metric,
        "unit": unit,
        "aggregation": aggregation,
        "dedupe": dedupe.as_str(),
        "bucket": bucket_name,
        "buckets": out,
    }))
}

/// Summarize stored metric series grouped by metric, unit, source, and device.
pub fn list_series(
    conn: &Connection,
    source: Option<&str>,
    device_id: Option<&str>,
) -> Result<Vec<MetricSeriesSummary>, String> {
    let mut sql = String::from(
        "SELECT metric, unit, source, device_id, MIN(day_utc), MAX(day_utc),
                COALESCE(SUM(sample_count), 0), COUNT(*)
         FROM metric_days WHERE 1 = 1",
    );
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(source) = source {
        values.push(source.to_string().into());
        sql.push_str(&format!(" AND source = ?{}", values.len()));
    }
    if let Some(device_id) = device_id {
        values.push(device_id.to_string().into());
        sql.push_str(&format!(" AND device_id = ?{}", values.len()));
    }
    sql.push_str(" GROUP BY metric, unit, source, device_id ORDER BY metric, source, device_id");
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), |row| {
            Ok(MetricSeriesSummary {
                metric: row.get(0)?,
                unit: row.get(1)?,
                source: row.get(2)?,
                device_id: row.get(3)?,
                first_day_utc: row.get(4)?,
                last_day_utc: row.get(5)?,
                total_samples: row.get::<_, i64>(6)?.max(0) as u64,
                day_count: row.get::<_, i64>(7)?.max(0) as u64,
            })
        })
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(rows)
}
