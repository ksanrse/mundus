//! The period one answer covers: a half-open range of unix milliseconds.
//!
//! Every number in `usage.analytics` is clipped to this range, so a span that
//! began before it counts only for the part inside, and one that runs past its
//! end stops there. The store keeps usage in UTC days; a request arrives as
//! instants, and the two are reconciled here.

use chrono::{DateTime, Datelike, Duration, NaiveDate, Timelike, Utc};

pub(super) const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_SECOND: i64 = 1_000;

/// The longest period one answer covers: the widest history Atlas asks for.
/// A wider one is refused rather than cut down, because a silent truncation
/// would read as missing activity.
pub(super) const MAX_WINDOW_DAYS: i64 = 3_650;
const MAX_WINDOW_MS: i64 = MAX_WINDOW_DAYS * MS_PER_DAY;

/// `from_ms` is inside the period, `to_ms` is not: a span ending exactly at the
/// end of the period belongs to it, one starting there does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Window {
    pub(super) from_ms: i64,
    pub(super) to_ms: i64,
}

impl Window {
    pub(super) fn new(from_ms: i64, to_ms: i64) -> Result<Self, String> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(format!(
                "usage analytics period must be a non-empty range of unix milliseconds \
                 from 1970, got [{from_ms}, {to_ms})"
            ));
        }
        if to_ms - from_ms > MAX_WINDOW_MS {
            return Err(format!(
                "usage analytics period must not cover more than {MAX_WINDOW_DAYS} days, \
                 got [{from_ms}, {to_ms})"
            ));
        }
        Ok(Self { from_ms, to_ms })
    }

    /// Whole UTC days ending with today: the calendar answer to `range_days`,
    /// so a fixture dated inside today reads the same whatever the hour is.
    pub(super) fn trailing_utc_days(range_days: i64) -> Self {
        let today = Utc::now().date_naive();
        let first = today - Duration::days(range_days.clamp(1, MAX_WINDOW_DAYS) - 1);
        Self {
            from_ms: day_start_ms(first),
            to_ms: day_start_ms(today).saturating_add(MS_PER_DAY),
        }
    }

    /// First UTC day the period touches, as `YYYY-MM-DD`.
    pub(super) fn first_day(&self) -> String {
        date_label(self.from_ms)
    }

    /// Last UTC day the period touches, as `YYYY-MM-DD`.
    pub(super) fn last_day(&self) -> String {
        date_label(self.to_ms - 1)
    }

    /// Every UTC day the period touches, oldest first.
    pub(super) fn days(&self) -> impl Iterator<Item = String> + '_ {
        let first = self.from_ms.div_euclid(MS_PER_DAY);
        let last = (self.to_ms - 1).div_euclid(MS_PER_DAY);
        (first..=last).map(|index| date_label(index.saturating_mul(MS_PER_DAY)))
    }

    /// The part of `[start_ms, end_ms)` that lies inside the period.
    pub(super) fn clip(&self, start_ms: i64, end_ms: i64) -> Option<(i64, i64)> {
        let start = start_ms.max(self.from_ms);
        let end = end_ms.min(self.to_ms);
        (end > start).then_some((start, end))
    }
}

/// `YYYY-MM-DD` of an instant; the empty string marks an instant the calendar
/// cannot name, which only a period outside chrono's range could produce.
pub(super) fn date_label(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|instant| instant.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// The RFC3339 shape the stored session rows use, so the two sources of one
/// answer read alike.
pub(super) fn iso_timestamp(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|instant| instant.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default()
}

/// Start of a UTC day, in unix milliseconds.
pub(super) fn day_start_ms(day: NaiveDate) -> i64 {
    day.and_hms_opt(0, 0, 0)
        .map(|midnight| midnight.and_utc().timestamp_millis())
        .unwrap_or_default()
}

/// Start of the UTC day a stored `usage_days.day` names.
pub(super) fn parse_day_start_ms(day: &str) -> Option<i64> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .ok()
        .filter(|date| date.format("%Y-%m-%d").to_string() == day)
        .map(day_start_ms)
}

/// The weekday (`0` is Sunday, as SQLite's `%w` and the response contract read
/// it) and hour an instant falls in.
pub(super) fn weekday_hour(ms: i64) -> Option<(i64, i64)> {
    DateTime::from_timestamp_millis(ms).map(|instant| {
        (
            i64::from(instant.weekday().num_days_from_sunday()),
            i64::from(instant.hour()),
        )
    })
}

/// Unix milliseconds as the compact payloads count them: whole seconds.
pub(super) fn ms_from_seconds(seconds: i64) -> i64 {
    seconds.saturating_mul(MS_PER_SECOND)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        Utc::now().date_naive()
    }

    #[test]
    fn a_period_is_half_open_and_cannot_be_empty() {
        for (from_ms, to_ms) in [(10, 10), (10, 5), (-1, 5)] {
            let error = Window::new(from_ms, to_ms).expect_err("an impossible period is refused");
            assert!(
                error.contains("non-empty range"),
                "{from_ms}..{to_ms}: {error}"
            );
        }
        let window = Window::new(0, 1).expect("one millisecond is a period");
        assert_eq!(window.clip(0, 1), Some((0, 1)));
    }

    #[test]
    fn a_period_wider_than_the_widest_history_is_refused() {
        let error = Window::new(0, MAX_WINDOW_MS + 1).expect_err("a longer period is refused");
        assert!(error.contains("must not cover more than"), "{error}");
        assert!(Window::new(0, MAX_WINDOW_MS).is_ok());
    }

    #[test]
    fn trailing_days_cover_whole_utc_days_ending_with_today() {
        let window = Window::trailing_utc_days(3);
        assert_eq!(window.from_ms, day_start_ms(today() - Duration::days(2)));
        assert_eq!(window.to_ms, day_start_ms(today()) + MS_PER_DAY);
        assert_eq!(window.days().count(), 3);

        let days = window.days().collect::<Vec<_>>();
        assert_eq!(
            days.first().map(String::as_str),
            Some(window.first_day().as_str())
        );
        assert_eq!(
            days.last().map(String::as_str),
            Some(today().format("%Y-%m-%d").to_string().as_str())
        );
        assert_eq!(Window::trailing_utc_days(0).days().count(), 1);
    }

    #[test]
    fn clip_keeps_only_the_part_inside_the_period() {
        let window = Window::new(50, 200).expect("a period");
        assert_eq!(window.clip(0, 100), Some((50, 100)));
        assert_eq!(window.clip(150, 400), Some((150, 200)));
        assert_eq!(window.clip(60, 90), Some((60, 90)));
        assert_eq!(window.clip(0, 40), None);
        assert_eq!(window.clip(200, 300), None);
    }

    #[test]
    fn weekday_and_hour_follow_the_response_contract() {
        // 2026-05-04 is a Monday and SQLite counts Sunday as zero.
        assert_eq!(
            weekday_hour(
                day_start_ms(NaiveDate::from_ymd_opt(2026, 5, 4).expect("a date")) + 10 * 3_600_000
            ),
            Some((1, 10))
        );
        assert_eq!(parse_day_start_ms("2026-5-4"), None);
        assert_eq!(date_label(0), "1970-01-01");
        assert_eq!(iso_timestamp(0), "1970-01-01T00:00:00.000Z");
    }
}
