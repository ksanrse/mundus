//! What an untitled fragment may still add to a usage day.
//!
//! Engine recovery replays wall clock from `usage-timeline/tail-<token>.log`,
//! and that file carries no window titles on purpose (`docs/usage-timeline.md`,
//! "Recovery on Windows"). A replayed range therefore reaches
//! `usage.spans.upsert` as a fragment with no title that describes time the
//! store may already hold: the same heartbeat can be stored titled and come
//! back untitled, and a range the store accepted just before the crash can be
//! re-sent whole, possibly already joined with the interval before it.
//!
//! Treated like a fresh observation it loses data either way. At equal start it
//! replaces a titled span with a shorter untitled one; at any other start it
//! adds a second span over seconds that already count.
//!
//! So an untitled fragment is a claim on wall clock, not a new span. It adds
//! only the seconds the day does not already cover through any span of that
//! device, split into the ranges that are still free, and it never rewrites a
//! stored span, its title or its flags. Replaying the same range again finds
//! nothing free and changes nothing.

/// The seconds of `[start_second, end_second)` that no stored span of the same
/// day covers yet, as half-open ranges ordered by start.
pub(super) fn uncovered_seconds(
    spans: &[Vec<i64>],
    start_second: i64,
    end_second: i64,
) -> Vec<(i64, i64)> {
    if end_second <= start_second {
        return Vec::new();
    }
    let mut covered = Vec::new();
    for span in spans {
        let [from, duration_seconds, ..] = span[..] else {
            continue;
        };
        if duration_seconds <= 0 {
            continue;
        }
        let to = from.saturating_add(duration_seconds);
        if to > start_second && from < end_second {
            covered.push((from.max(start_second), to.min(end_second)));
        }
    }
    covered.sort_unstable();
    let mut gaps = Vec::new();
    let mut cursor = start_second;
    for (from, to) in covered {
        if from > cursor {
            gaps.push((cursor, from));
        }
        cursor = cursor.max(to);
    }
    if cursor < end_second {
        gaps.push((cursor, end_second));
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::uncovered_seconds;
    use domain::types::{UsageSpanWrite, UsageTimelineItem, UsageTitleTotal};
    use rusqlite::Connection;

    /// A fixed UTC day, so every offset below reads as wall clock.
    const DAY: &str = "2026-05-04";
    const NEXT_DAY: &str = "2026-05-05";
    /// Flag bit 0 — the span is idle, not time the user spent in the app.
    const IDLE: i64 = 1;
    /// Flag bit 1 — the span is private; its title is never reported.
    const PRIVATE: i64 = 1 << 1;

    fn usage_db() -> Connection {
        let conn = Connection::open_in_memory().expect("in-memory database opens");
        crate::open::init_schema(&conn).expect("schema initializes");
        conn
    }

    fn day_start(day: &str) -> i64 {
        chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .expect("test day parses")
            .and_hms_opt(0, 0, 0)
            .expect("midnight exists")
            .and_utc()
            .timestamp()
    }

    /// One `usage.spans.upsert` as the tracker sends it: second offsets inside
    /// `day`, one device, title present only for a live observation.
    fn upsert(
        conn: &Connection,
        day: &str,
        from_second: i64,
        to_second: i64,
        app: &str,
        window_title: Option<&str>,
        flags: i64,
    ) {
        let start = day_start(day);
        crate::usage_queries::upsert_usage_span(
            conn,
            &UsageSpanWrite {
                device_id: "pc".to_string(),
                started_at_unix: start + from_second,
                ended_at_unix: start + to_second,
                tracked_app_id: app.to_string(),
                window_title: window_title.map(str::to_string),
                flags,
                updated_at: "2026-05-04T00:00:00.000Z".to_string(),
            },
        )
        .expect("span upserts");
    }

    fn item(
        app: &str,
        start_second: i64,
        duration_seconds: i64,
        idle: bool,
        private: bool,
        title: Option<&str>,
    ) -> UsageTimelineItem {
        UsageTimelineItem {
            device_id: "pc".to_string(),
            app_id: app.to_string(),
            start_second,
            duration_seconds,
            idle,
            private,
            collection_down: false,
            title: title.map(str::to_string),
        }
    }

    /// The day as `usage.timeline` reports it, with titles.
    fn timeline(conn: &Connection, day: &str) -> Vec<UsageTimelineItem> {
        crate::usage_queries::load_usage_timeline(conn, day, Some("pc"), 0, 200, true)
            .expect("timeline reads")
            .items
    }

    fn title_total(conn: &Connection, query: &str) -> UsageTitleTotal {
        crate::usage_queries::get_usage_title_total(conn, query).expect("title total reads")
    }

    fn totals(active_seconds: i64, idle_seconds: i64) -> UsageTitleTotal {
        UsageTitleTotal {
            active_seconds,
            idle_seconds,
        }
    }

    fn stored_payload(conn: &Connection, day: &str) -> serde_json::Value {
        crate::usage::load_usage_day(conn, &format!("usage-day:pc:{day}"))
            .expect("usage day reads")
            .expect("usage day exists")
            .payload_json
    }

    #[test]
    fn uncovered_seconds_splits_a_fragment_around_every_stored_span() {
        // Stored [10, 20) and [30, 40): a fragment over [0, 50) is missing both
        // ends and the middle.
        let spans = vec![vec![10, 10, 0, 0, 0], vec![30, 10, 0, 0, 0]];
        assert_eq!(
            uncovered_seconds(&spans, 0, 50),
            vec![(0, 10), (20, 30), (40, 50)]
        );
    }

    #[test]
    fn uncovered_seconds_ignores_spans_that_do_not_overlap_the_fragment() {
        // Touching at both edges, plus a zero-length span no reader counts.
        let spans = vec![
            vec![0, 10, 0, 0, 0],
            vec![40, 10, 0, 0, 0],
            vec![20, 0, 0, 0, 0],
        ];
        assert_eq!(uncovered_seconds(&spans, 10, 40), vec![(10, 40)]);
        assert_eq!(uncovered_seconds(&spans, 10, 20), vec![(10, 20)]);
        assert_eq!(uncovered_seconds(&spans, 25, 25), Vec::<(i64, i64)>::new());
    }

    #[test]
    fn untitled_replay_keeps_the_stored_title_and_its_tail() {
        let conn = usage_db();
        upsert(&conn, DAY, 0, 90, "editor", Some("Docs"), 0);
        // Recovery replays the last heartbeat without its title.
        upsert(&conn, DAY, 0, 30, "editor", None, 0);

        assert_eq!(
            timeline(&conn, DAY),
            vec![item("editor", 0, 90, false, false, Some("Docs"))]
        );
        assert_eq!(title_total(&conn, "docs"), totals(90, 0));
    }

    #[test]
    fn untitled_replay_past_stored_time_adds_only_its_tail() {
        let conn = usage_db();
        upsert(&conn, DAY, 0, 30, "editor", Some("Docs"), 0);
        upsert(&conn, DAY, 0, 90, "editor", None, 0);

        assert_eq!(
            timeline(&conn, DAY),
            vec![
                item("editor", 0, 30, false, false, Some("Docs")),
                item("editor", 30, 60, false, false, None),
            ]
        );
        assert_eq!(title_total(&conn, "docs"), totals(30, 0));
    }

    #[test]
    fn untitled_replay_fills_only_the_gaps_between_stored_spans() {
        let conn = usage_db();
        upsert(&conn, DAY, 0, 10, "editor", Some("Docs"), 0);
        upsert(&conn, DAY, 20, 30, "browser", Some("News"), 0);
        upsert(&conn, DAY, 0, 40, "editor", None, 0);

        assert_eq!(
            timeline(&conn, DAY),
            vec![
                item("editor", 0, 10, false, false, Some("Docs")),
                item("editor", 10, 10, false, false, None),
                item("browser", 20, 10, false, false, Some("News")),
                item("editor", 30, 10, false, false, None),
            ]
        );
        assert_eq!(title_total(&conn, "docs"), totals(10, 0));
    }

    #[test]
    fn the_same_untitled_replay_twice_changes_nothing() {
        let conn = usage_db();
        upsert(&conn, DAY, 0, 60, "editor", Some("Docs"), 0);
        upsert(&conn, DAY, 20, 80, "editor", None, 0);
        let once = stored_payload(&conn, DAY);
        upsert(&conn, DAY, 20, 80, "editor", None, 0);
        upsert(&conn, DAY, 20, 80, "editor", None, 0);

        assert_eq!(stored_payload(&conn, DAY), once);
        assert_eq!(
            timeline(&conn, DAY),
            vec![
                item("editor", 0, 60, false, false, Some("Docs")),
                item("editor", 60, 20, false, false, None),
            ]
        );
        assert_eq!(title_total(&conn, "docs"), totals(60, 0));
    }

    #[test]
    fn untitled_replay_across_midnight_fills_each_day_once() {
        let conn = usage_db();
        upsert(&conn, DAY, 86_390, 86_400, "reader", Some("Night"), 0);
        upsert(&conn, NEXT_DAY, 0, 20, "reader", Some("Night"), 0);
        // One recovered range spanning the UTC midnight, untitled.
        let start = day_start(DAY) + 86_380;
        crate::usage_queries::upsert_usage_span(
            &conn,
            &UsageSpanWrite {
                device_id: "pc".to_string(),
                started_at_unix: start,
                ended_at_unix: day_start(NEXT_DAY) + 30,
                tracked_app_id: "reader".to_string(),
                window_title: None,
                flags: 0,
                updated_at: "2026-05-05T00:00:30.000Z".to_string(),
            },
        )
        .expect("recovered span upserts");

        assert_eq!(
            timeline(&conn, DAY),
            vec![
                item("reader", 86_380, 10, false, false, None),
                item("reader", 86_390, 10, false, false, Some("Night")),
            ]
        );
        assert_eq!(
            timeline(&conn, NEXT_DAY),
            vec![
                item("reader", 0, 20, false, false, Some("Night")),
                item("reader", 20, 10, false, false, None),
            ]
        );
        assert_eq!(title_total(&conn, "night"), totals(30, 0));
    }

    #[test]
    fn untitled_replay_leaves_stored_flags_alone() {
        let conn = usage_db();
        upsert(&conn, DAY, 0, 60, "media", Some("Film"), IDLE);
        upsert(&conn, DAY, 0, 60, "media", None, 0);

        assert_eq!(
            timeline(&conn, DAY),
            vec![item("media", 0, 60, true, false, Some("Film"))]
        );
        assert_eq!(title_total(&conn, "film"), totals(0, 60));
    }

    #[test]
    fn untitled_private_replay_never_gains_a_title() {
        let conn = usage_db();
        upsert(&conn, DAY, 0, 60, "editor", Some("Docs"), 0);
        upsert(&conn, DAY, 60, 120, "bank", None, PRIVATE);

        assert_eq!(
            timeline(&conn, DAY),
            vec![
                item("editor", 0, 60, false, false, Some("Docs")),
                item("bank", 60, 60, false, true, None),
            ]
        );
        // The private span carries no title, so no query can measure it by
        // name or read its text back.
        assert_eq!(title_total(&conn, "bank"), totals(0, 0));
    }
}
