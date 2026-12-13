//! The chart's columns on the Activity page: what one day — or one month, for
//! a long range — of the read range holds. The store only answers per UTC day,
//! so a year is folded into twelve columns here, and every day the range
//! touches leaves a column even when nothing was recorded in it.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

use super::{Range, MS_PER_DAY, MAX_DAY_BUCKETS};

/// One column of the page's chart: the time a day (or a month, for a long
/// range) holds. Days with nothing recorded are still columns — a week is
/// seven of them, quiet ones included.
pub(crate) struct Bucket {
    pub start_ms: i64,
    pub active_ms: i64,
    pub idle_ms: i64,
}

impl Bucket {
    pub fn to_json(&self) -> Value {
        json!({ "startMs": self.start_ms, "activeMs": self.active_ms, "idleMs": self.idle_ms })
    }
}

/// The chart's columns: one per UTC day for a short range, one per UTC month
/// for a long one, so a year is twelve columns and «всё время» a mountain of
/// months. Every day the range touches leaves a column, quiet ones included.
pub(crate) fn buckets(
    range: &Range,
    days: &[(String, i64)],
    day_totals: &HashMap<i64, (i64, i64)>,
) -> Vec<Bucket> {
    let per_day = (range.to_ms - range.from_ms) <= MAX_DAY_BUCKETS * MS_PER_DAY;
    if per_day {
        return days
            .iter()
            .map(|(_, day_start_ms)| {
                let (active_ms, idle_ms) =
                    day_totals.get(day_start_ms).copied().unwrap_or((0, 0));
                Bucket {
                    start_ms: *day_start_ms,
                    active_ms,
                    idle_ms,
                }
            })
            .collect();
    }
    // One column per UTC month, oldest first: the key orders them, and the
    // first day seen sets the column's instant.
    let mut months: BTreeMap<i64, Bucket> = BTreeMap::new();
    for (_, day_start_ms) in days {
        let (year, month, _) = civil_parts(day_start_ms / MS_PER_DAY);
        let key = year * 12 + month;
        let (active_ms, idle_ms) = day_totals.get(day_start_ms).copied().unwrap_or((0, 0));
        months
            .entry(key)
            .and_modify(|bucket| {
                bucket.active_ms += active_ms;
                bucket.idle_ms += idle_ms;
            })
            .or_insert_with(|| Bucket {
                start_ms: days_from_civil(year, month, 1) * MS_PER_DAY,
                active_ms,
                idle_ms,
            });
    }
    months.into_values().collect()
}

/// `(year, month, day)` of a count of days since the epoch — the parts of
/// `civil_date`, kept apart for month keys (Howard Hinnant's `civil_from_days`).
pub(crate) fn civil_parts(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

/// Days since the epoch of a proleptic Gregorian date (Hinnant's
/// `days_from_civil`), the inverse of `civil_date`.
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
