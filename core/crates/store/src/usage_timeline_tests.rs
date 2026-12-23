use domain::types::{UsageDay, UsageTimeline, UsageTimelineItem};
use rusqlite::Connection;
use serde_json::{json, Value};

fn setup_db() -> Connection {
    let connection = Connection::open_in_memory().expect("in-memory database opens");
    connection
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .expect("pragmas apply");
    crate::open::init_schema(&connection).expect("schema initializes");
    connection
}

fn store_day(connection: &Connection, device: &str, payload: Value) {
    let day = UsageDay {
        id: format!("usage-day:{device}:2026-05-04"),
        device_id: device.to_string(),
        day: "2026-05-04".to_string(),
        payload_json: payload,
        updated_at: "2026-05-04T00:00:00.000Z".to_string(),
    };
    crate::usage::upsert_usage_day(connection, &day).expect("day is stored");
}

fn timeline(
    connection: &Connection,
    device_id: Option<&str>,
    offset: i64,
    limit: i64,
    include_titles: bool,
) -> Result<UsageTimeline, String> {
    crate::usage_queries::load_usage_timeline(
        connection,
        "2026-05-04",
        device_id,
        offset,
        limit,
        include_titles,
    )
}

fn item(
    device_id: &str,
    app_id: &str,
    start_second: i64,
    duration_seconds: i64,
    idle: bool,
    private: bool,
    title: Option<&str>,
) -> UsageTimelineItem {
    UsageTimelineItem {
        device_id: device_id.to_string(),
        app_id: app_id.to_string(),
        start_second,
        duration_seconds,
        idle,
        private,
        collection_down: false,
        title: title.map(str::to_string),
    }
}

#[test]
fn timeline_invalid_dictionary_slots_do_not_shift_neighboring_values() {
    let connection = setup_db();
    store_day(
        &connection,
        "pc",
        json!({
            "a": [null, "editor"],
            "t": [null, "document"],
            "s": [[0, 5, 0, 1, 0], [5, 5, 1, 0, 0], [10, 5, 1, 1, 0]]
        }),
    );
    let page = timeline(&connection, None, 0, 10, true).expect("timeline");
    assert_eq!(
        page.items,
        vec![
            item("pc", "editor", 5, 5, false, false, None),
            item("pc", "editor", 10, 5, false, false, Some("document")),
        ]
    );
}

#[test]
fn timeline_skips_malformed_spans_instead_of_failing() {
    let connection = setup_db();
    store_day(
        &connection,
        "device-a",
        json!({
            "a": ["app-a", ""],
            "t": ["Title A"],
            "s": [
                [0, 60, 0, 0, 0],
                [10, 20, 0],
                ["x", 1, 0, 0, 0],
                [70, 0, 0, 0, 0],
                [-5, 10, 0, 0, 0],
                [86_400, 10, 0, 0, 0],
                [100, 10, 5, 0, 0],
                [200, 10, 1, 0, 0],
                [400, 10, 0, 0, 3],
                [500, 10, 0, 0, 1],
                [300, 10, 0, 0, 0],
                [i64::MAX, 10, 0, 0, 0],
            ]
        }),
    );

    let timeline = timeline(&connection, None, 0, 200, true).expect("the read survives bad spans");
    assert_eq!(timeline.day, "2026-05-04");
    assert_eq!(
        timeline.items,
        vec![
            item("device-a", "app-a", 0, 60, false, false, Some("Title A")),
            item("device-a", "app-a", 300, 10, false, false, Some("Title A")),
            item("device-a", "app-a", 400, 10, true, true, None),
            item("device-a", "app-a", 500, 10, true, false, Some("Title A")),
        ]
    );
    assert_eq!(timeline.next_offset, None);
}

#[test]
fn timeline_resolves_each_device_dictionary_separately() {
    let connection = setup_db();
    store_day(
        &connection,
        "device-a",
        json!({ "a": ["app-a"], "t": ["Title A"], "s": [[0, 10, 0, 0, 0]] }),
    );
    store_day(
        &connection,
        "device-b",
        json!({ "a": ["app-b"], "t": ["Title B"], "s": [[0, 10, 0, 0, 0]] }),
    );

    let all = timeline(&connection, None, 0, 200, true).expect("both devices read");
    assert_eq!(
        all.items,
        vec![
            item("device-a", "app-a", 0, 10, false, false, Some("Title A")),
            item("device-b", "app-b", 0, 10, false, false, Some("Title B")),
        ]
    );

    let one = timeline(&connection, Some("device-b"), 0, 200, false).expect("filtered read");
    assert_eq!(
        one.items,
        vec![item("device-b", "app-b", 0, 10, false, false, None)]
    );
}

#[test]
fn timeline_rejects_an_unexact_day_and_an_out_of_range_page() {
    let connection = setup_db();
    for day in ["2026-5-4", "2026-05-04T00:00:00Z", "2025-02-30", ""] {
        let error =
            crate::usage_queries::load_usage_timeline(&connection, day, None, 0, 200, false)
                .expect_err("a day that is not an exact UTC date is rejected");
        assert!(error.contains("exact UTC date"), "{day}: {error}");
    }
    let negative =
        timeline(&connection, None, -1, 200, false).expect_err("a negative offset is rejected");
    assert!(
        negative.contains("offset must be zero or greater"),
        "{negative}"
    );
    for limit in [0, -5, 1_001] {
        let error = timeline(&connection, None, 0, limit, false)
            .expect_err("a limit outside 1..=1000 is rejected");
        assert!(
            error.contains("limit must be between 1 and 1000"),
            "{limit}: {error}"
        );
    }
}

#[test]
fn timeline_pages_by_offset_and_stops_at_the_end() {
    let connection = setup_db();
    store_day(
        &connection,
        "device-a",
        json!({ "a": ["app-a"], "t": [], "s": [[0, 10, 0, -1, 0], [100, 10, 0, -1, 0]] }),
    );

    let first = timeline(&connection, None, 0, 1, false).expect("first page");
    assert_eq!(first.items.len(), 1);
    assert_eq!(first.next_offset, Some(1));

    let last = timeline(&connection, None, 1, 1, false).expect("last page");
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.next_offset, None);

    let beyond = timeline(&connection, None, 2, 1, false).expect("a page past the end is empty");
    assert!(beyond.items.is_empty());
    assert_eq!(beyond.next_offset, None);
}
