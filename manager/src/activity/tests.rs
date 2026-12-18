use super::*;
mod engine_process;
mod live_engine;

/// 2026-05-04 00:00:00Z, a Monday: the day the doc's examples use.
const DAY: i64 = 20_577 * MS_PER_DAY;

fn span_at(start_second: i64, seconds: i64, idle: bool) -> Value {
    json!({
        "deviceId": "device-laptop",
        "appId": "app-vscode",
        "startSecond": start_second,
        "durationSeconds": seconds,
        "idle": idle,
        "private": false,
    })
}

/// A one-day fetch that answers every item in one page.
fn one_page(
    items: Vec<Value>,
) -> impl FnMut(&str, i64) -> Result<(Vec<Value>, Option<i64>), String> {
    move |_day, _offset| Ok((items.clone(), None))
}

#[test]
fn a_day_is_named_the_way_the_operation_expects_it() {
    assert_eq!(civil_date(20_577), "2026-05-04");
    assert_eq!(civil_date(0), "1970-01-01");
    assert_eq!(civil_date(19_723), "2024-01-01");
}

/// A range that starts and ends inside one UTC day touches one day; one
/// that crosses midnight touches two, and both are read.
#[test]
fn the_days_read_are_the_utc_days_the_range_touches() {
    let inside = Range::new(DAY + 10 * 3_600_000, DAY + 11 * 3_600_000);
    assert_eq!(utc_days(&inside).len(), 1);

    let across = Range::new(DAY + 22 * 3_600_000, DAY + 26 * 3_600_000);
    assert_eq!(
        utc_days(&across),
        vec![
            ("2026-05-04".to_owned(), DAY),
            ("2026-05-05".to_owned(), DAY + MS_PER_DAY),
        ]
    );

    // A range that ends exactly at midnight does not touch the next day.
    let to_midnight = Range::new(DAY + 23 * 3_600_000, DAY + MS_PER_DAY);
    assert_eq!(utc_days(&to_midnight).len(), 1);
}

/// A span that began before the range did counts for the part inside it —
/// never for its whole length.
#[test]
fn a_span_is_clipped_to_the_range_it_crosses() {
    let range = Range::new(DAY + 3_600_000, DAY + 2 * 3_600_000);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut one_page(vec![span_at(0, 7_200, false)]),
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");

    let time = &times["app-vscode"];
    assert_eq!(time.active_ms, 3_600_000, "only the part after 01:00");
    assert_eq!(
        time.blocks,
        vec![Block {
            start_ms: range.from_ms,
            end_ms: DAY + 2 * 3_600_000,
            idle: false,
        }]
    );
}

/// A span that ends before the range starts, or begins after it ends, is
/// not part of the period.
#[test]
fn a_span_outside_the_range_is_not_counted() {
    let range = Range::new(DAY + 3_600_000, DAY + 2 * 3_600_000);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut one_page(vec![span_at(0, 3_600, false), span_at(7_200, 600, false)]),
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");
    assert!(times.is_empty(), "neither span is inside the hour");
}

/// Idle is the flag bit, and the page shows it apart from active time.
#[test]
fn idle_time_is_counted_apart_from_active_time() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut one_page(vec![span_at(600, 300, false), span_at(900, 120, true)]),
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");

    let time = &times["app-vscode"];
    assert_eq!(time.active_ms, 300_000);
    assert_eq!(time.idle_ms, 120_000);
    assert_eq!(time.blocks.len(), 2, "active and idle stay two runs");
}

/// A day is read page by page until the operation says there is no next
/// page, and the offsets it asks for are the ones the answer named.
#[test]
fn paging_walks_every_page_of_a_day() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut asked = Vec::new();
    let mut times = HashMap::new();
    let mut fetch = |_day: &str, offset: i64| {
        asked.push(offset);
        match offset {
            0 => Ok((vec![span_at(0, 60, false), span_at(60, 60, true)], Some(2))),
            2 => Ok((vec![span_at(120, 60, false)], None)),
            other => panic!("asked for an offset the answer never named: {other}"),
        }
    };
    collect(
        &range,
        &utc_days(&range),
        &mut fetch,
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("two pages read");

    assert_eq!(asked, vec![0, 2]);
    let time = &times["app-vscode"];
    assert_eq!(time.active_ms, 120_000);
    assert_eq!(time.idle_ms, 60_000);
}

/// A page that fails is not a quiet empty day: the range read fails, and
/// the day it failed on is in the message.
#[test]
fn a_failed_page_names_the_day_and_stops_the_read() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut times = HashMap::new();
    let mut fetch = |_day: &str, _offset: i64| Err("no reply from the Engine".to_owned());
    let error = collect(
        &range,
        &utc_days(&range),
        &mut fetch,
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect_err("a failed page is a failed read");
    assert!(error.starts_with("2026-05-04: "), "got: {error}");
    assert!(error.contains("no reply"), "got: {error}");
}

/// Spans that touch become one run, so a month of minute-long spans reads
/// as the few stretches it was; an idle stretch stays its own run.
#[test]
fn runs_merge_where_they_touch_and_split_where_idle_changes() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut one_page(vec![
            span_at(0, 60, false),
            span_at(60, 60, false),
            span_at(120, 60, true),
            span_at(180, 60, true),
            // A gap: another app held the foreground for a minute.
            span_at(300, 60, false),
        ]),
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");

    let blocks = &times["app-vscode"].blocks;
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].end_ms - blocks[0].start_ms, 120_000);
    assert!(blocks[1].idle);
    assert_eq!(blocks[1].end_ms - blocks[1].start_ms, 120_000);
    assert_eq!(blocks[2].start_ms, DAY + 300_000);
}

#[test]
fn a_range_that_is_empty_or_backwards_is_refused() {
    let empty = Range::new(DAY, DAY);
    assert!(validate(&empty).is_err());
    let backwards = Range::new(DAY + 1_000, DAY);
    assert!(validate(&backwards).is_err());
}

#[test]
fn a_range_longer_than_the_page_offers_is_refused() {
    let too_long = Range::new(DAY, DAY + (MAX_RANGE_DAYS + 1) * MS_PER_DAY);
    let error = validate(&too_long).expect_err("a too-long range is not read");
    assert!(error.contains("1100"), "got: {error}");
    assert!(validate(&Range::new(DAY, DAY + MAX_RANGE_DAYS * MS_PER_DAY)).is_ok());
}

/// An app the labels response does not name is still one row, and says it
/// has no name instead of inventing one — the tracked app id is a hash.
#[test]
fn an_unnamed_app_keeps_a_short_id_and_no_made_up_name() {
    let mut times = HashMap::new();
    times.entry("a3f9c1e2b7".to_owned()).or_default();
    let mut names = HashMap::new();
    names.insert("a3f9c1e2b7".to_owned(), "Visual Studio Code".to_owned());
    let named = report(times, &names, Vec::new(), Vec::new(), None);
    assert_eq!(named.apps[0].name, "Visual Studio Code");

    let mut times = HashMap::new();
    times.entry("a3f9c1e2b7".to_owned()).or_default();
    let unnamed = report(times, &HashMap::new(), Vec::new(), Vec::new(), None);
    assert_eq!(unnamed.apps[0].name, "Приложение без имени (a3f9c1e2…)");
}

/// The rows lead with the app that held the foreground longest, and the
/// totals are the rows, so a page that draws both cannot disagree.
#[test]
fn rows_lead_with_the_app_that_was_in_front_longest() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut |_day, _offset| {
            Ok((
                vec![
                    json!({ "appId": "app-terminal", "startSecond": 0, "durationSeconds": 60 }),
                    json!({ "appId": "app-vscode", "startSecond": 60, "durationSeconds": 600 }),
                ],
                None,
            ))
        },
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");

    let report = report(times, &HashMap::new(), Vec::new(), Vec::new(), None);
    assert_eq!(report.apps[0].id, "app-vscode");
    assert_eq!(report.active_ms, 660_000);
    assert_eq!(report.idle_ms, 0);
}

/// The state the page reads for a failed read is the shape it reads for a
/// good one, with the Engine's words where the numbers were.
#[test]
fn a_failed_read_keeps_the_shape_and_carries_the_error() {
    let value = failure("week", &Range::new(DAY, DAY + 1_000), "no reply");
    assert_eq!(value["error"], "no reply");
    assert_eq!(value["apps"], json!([]));
    assert_eq!(value["buckets"], json!([]));
    assert_eq!(value["activeMs"], 0);
    assert_eq!(value["period"], "week");
}

/// The chart's columns: one per day for a short range, quiet days included,
/// and one per UTC month for a long one, oldest first.
#[test]
fn buckets_are_per_day_for_a_short_range_and_per_month_for_a_long_one() {
    let range = Range::new(DAY, DAY + 3 * MS_PER_DAY);
    let days = utc_days(&range);
    let mut day_totals = HashMap::new();
    day_totals.insert(DAY, (3_600_000, 600_000));
    day_totals.insert(DAY + 2 * MS_PER_DAY, (1_800_000, 0));
    let mut day_apps = HashMap::new();
    day_apps.insert((DAY, "app-vscode".to_owned()), 2_400_000);
    day_apps.insert((DAY, "app-browser".to_owned()), 1_200_000);
    let cols = buckets(&range, &days, &day_totals, &day_apps);
    assert_eq!(cols.len(), 3);
    assert_eq!(cols[0].start_ms, DAY);
    assert_eq!(cols[0].active_ms, 3_600_000);
    assert_eq!(cols[0].idle_ms, 600_000);
    assert_eq!(cols[1].active_ms, 0, "a quiet day is still a column");
    assert_eq!(cols[2].start_ms, DAY + 2 * MS_PER_DAY);
    // The column names its apps, longest first.
    assert_eq!(cols[0].apps.len(), 2);
    assert_eq!(cols[0].apps[0].id, "app-vscode");
    assert_eq!(cols[0].apps[0].active_ms, 2_400_000);
    assert!(cols[1].apps.is_empty());

    // 2026-05-04 plus 400 days spans 2026-05 through 2027-06: fourteen months.
    let long = Range::new(DAY, DAY + 400 * MS_PER_DAY);
    let cols = buckets(&long, &utc_days(&long), &HashMap::new(), &day_apps);
    assert_eq!(cols.len(), 14);
    assert_eq!(cols[0].start_ms, days_from_civil(2026, 5, 1) * MS_PER_DAY);
    assert!(cols
        .windows(2)
        .all(|pair| pair[0].start_ms < pair[1].start_ms));
}

/// The drilldown is a slice of the last read: no Engine call, and an app
/// that is not in it answers an empty list rather than an error.
#[test]
fn a_drilldown_slices_the_last_read() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut one_page(vec![span_at(0, 60, false), span_at(60, 60, true)]),
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");
    let mut cache = Cache {
        report: Some(report(times, &HashMap::new(), Vec::new(), Vec::new(), None)),
    };

    let detail = cache.detail("app-vscode");
    assert_eq!(detail["intervals"].as_array().unwrap().len(), 2);
    assert_eq!(detail["intervals"][1]["idle"], true);

    let missing = cache.detail("app-unknown");
    assert_eq!(missing["intervals"], json!([]));

    // A failed read empties the cache: an old month is not this period.
    cache.report = None;
    assert_eq!(cache.detail("app-vscode")["intervals"], json!([]));
}

/// The doc's own example, end to end: two spans of one UTC day, one idle
/// and one not.
#[test]
fn the_docs_example_reads_as_two_runs() {
    let range = Range::new(DAY, DAY + MS_PER_DAY);
    let mut times = HashMap::new();
    collect(
        &range,
        &utc_days(&range),
        &mut one_page(vec![
            span_at(32_100, 900, false),
            span_at(33_000, 300, true),
        ]),
        &mut times,
        &mut HashMap::new(),
        &mut HashMap::new(),
        &mut Vec::new(),
    )
    .expect("one page reads");

    let report = report(times, &HashMap::new(), Vec::new(), Vec::new(), None);
    assert_eq!(report.active_ms, 900_000);
    assert_eq!(report.idle_ms, 300_000);
}
