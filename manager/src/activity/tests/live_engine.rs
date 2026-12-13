//! The report against a real Engine: a process of its own, a data dir of its
//! own (`engine_process`), and the only usage in it the spans written here.
//!
//! The tests above hand `collect` pages they wrote themselves, so they prove
//! the arithmetic and nothing about the Engine's own totals. This one starts
//! `mundus-engine` in a throwaway dir, records spans through the wire, and
//! compares the page with `get_usage_analytics` over the same interval: two
//! reads of one set of spans must agree, and both must be the numbers those
//! spans add up to.
//!
//! Startup is slow and needs a built Engine, so it is opt-in: `cargo build -p
//! engine`, then `cargo test --bin manager -- --ignored the_report_totals`.

use super::engine_process::RunningEngine;
use super::*;
use std::collections::BTreeMap;

const HOUR_MS: i64 = 3_600_000;
/// The device the fixture is reported from: one device keeps the arithmetic
/// in one place, and no row is summed twice.
const DEVICE: &str = "device-report";
/// One timestamp for the whole fixture: the writes only order against each
/// other, and nothing here compares them.
const STAMP: &str = "2026-05-04T00:00:00.000Z";

/// The two flag bits the tracker writes: idle, private.
const IDLE: i64 = 1;
const PRIVATE: i64 = 2;

/// The apps the fixture writes and the page shows.
const CODE: &str = "app-report-code";
const TERMINAL: &str = "app-report-terminal";
const BANK: &str = "app-report-bank";

/// An instant of the fixture day, which `DAY` puts at 2026-05-04 00:00 UTC.
fn at(hour: i64, minute: i64) -> i64 {
    DAY + hour * HOUR_MS + minute * 60_000
}

/// A real report, a real Engine, and the Engine's own totals for the same
/// interval, in the same units.
#[test]
#[ignore = "starts its own Engine: `cargo build -p engine` first"]
fn the_report_totals_the_same_spans_the_engine_does() {
    let running = RunningEngine::start();
    let engine = running.engine();
    seed(&engine);
    let mut cache = Cache::default();

    // The day as the page asks for it: 08:00 to 20:00. The spans before and
    // after it are what the read has to leave out.
    let day = Range::new(at(8, 0), at(20, 0));
    let report = cache.reload(&engine, "day", &day);
    assert_eq!(
        report["error"],
        Value::Null,
        "the page read the Engine: {report}"
    );
    assert_eq!(
        report["warning"],
        Value::Null,
        "every app is named: {report}"
    );
    assert_eq!(
        report["activeMs"],
        json!(3_300_000),
        "08:10–08:40 and 09:00–09:15, plus 19:50–20:00 clipped at the end"
    );
    assert_eq!(report["idleMs"], json!(600_000), "08:40–08:50 is idle");
    assert_eq!(
        page_rows(&report),
        BTreeMap::from([
            (BANK.to_owned(), (600_000, 0)),
            (TERMINAL.to_owned(), (900_000, 0)),
            (CODE.to_owned(), (1_800_000, 600_000)),
        ]),
        "each row is that app's clipped spans, and no other app's"
    );
    let day_totals = analytics(&engine, &day);
    assert_same_totals(&report, &day_totals, &day);

    // The drilldown is a slice of the last read: two runs, and no title field
    // for the page to render.
    assert_eq!(
        cache.detail(CODE),
        json!({
            "id": CODE,
            "intervals": [
                { "startMs": at(8, 10), "endMs": at(8, 40), "idle": false },
                { "startMs": at(8, 40), "endMs": at(8, 50), "idle": true },
            ],
        })
    );
    let private = cache.detail(BANK).to_string();
    assert!(
        !private.contains("Баланс"),
        "a private window's title reaches no read: {private}"
    );

    // Midnight is not a boundary of the report: one run that crosses it stays
    // one run, and the Engine totals the same two fragments.
    let night = Range::new(at(22, 0), at(26, 0));
    let report = cache.reload(&engine, "night", &night);
    assert_eq!(
        report["activeMs"],
        json!(1_200_000),
        "23:50 to 00:10 is twenty minutes of one app"
    );
    assert_eq!(report["idleMs"], json!(0), "nothing idle at night");
    assert_eq!(
        page_rows(&report),
        BTreeMap::from([(TERMINAL.to_owned(), (1_200_000, 0))]),
        "the night holds one app"
    );
    let night_totals = analytics(&engine, &night);
    assert_same_totals(&report, &night_totals, &night);
    assert_eq!(
        cache.detail(TERMINAL)["intervals"],
        json!([{ "startMs": at(23, 50), "endMs": at(24, 10), "idle": false }])
    );
}

/// Writes the fixture: everything the Engine has recorded, and nothing else.
/// Only `usage.apps.upsert` and `usage.spans.upsert` — no sessions, so every
/// millisecond of the answer comes from a span.
fn seed(engine: &Engine) {
    for (id, display, exe, process) in [
        (CODE, "Code", "C:\\Apps\\Code\\Code.exe", "Code.exe"),
        (
            TERMINAL,
            "Terminal",
            "C:\\Apps\\Terminal\\wt.exe",
            "WindowsTerminal.exe",
        ),
        (BANK, "Bank", "C:\\Apps\\Bank\\bank.exe", "bank.exe"),
    ] {
        engine
            .rpc(
                "usage.apps.upsert",
                json!({
                    "device_id": DEVICE,
                    "tracked_app": {
                        "id": id,
                        "platform": "windows",
                        "exePath": exe,
                        "normalizedExePath": exe,
                        "processName": process,
                        "displayName": display,
                        "publisher": Value::Null,
                        "iconRef": Value::Null,
                        "firstSeenAt": STAMP,
                        "lastSeenAt": STAMP,
                    },
                }),
            )
            .unwrap_or_else(|error| panic!("usage.apps.upsert refused {id}: {error}"));
    }

    // Active work, then idle in the same app.
    span(engine, CODE, at(8, 10), at(8, 40), 0, None);
    span(engine, CODE, at(8, 40), at(8, 50), IDLE, None);
    span(engine, TERMINAL, at(9, 0), at(9, 15), 0, None);
    // Outside the period the page asks for, on either side of it.
    span(engine, CODE, at(7, 0), at(7, 30), 0, None);
    span(engine, CODE, at(20, 30), at(21, 0), 0, None);
    // A private window: its time counts, its title never leaves the Engine.
    span(
        engine,
        BANK,
        at(19, 50),
        at(20, 10),
        PRIVATE,
        Some("Баланс — 42 000 ₽"),
    );
    // One run that starts on one UTC day and ends on the next.
    span(engine, TERMINAL, at(23, 50), at(24, 10), 0, None);
}

/// One recorded span. Instants are minute-aligned, so the second is exact.
fn span(engine: &Engine, app: &str, from: i64, to: i64, flags: i64, title: Option<&str>) {
    engine
        .rpc(
            "usage.spans.upsert",
            json!({
                "usage_span": {
                    "deviceId": DEVICE,
                    "startedAtUnix": from / 1_000,
                    "endedAtUnix": to / 1_000,
                    "trackedAppId": app,
                    "windowTitle": title,
                    "flags": flags,
                    "updatedAt": STAMP,
                },
            }),
        )
        .unwrap_or_else(|error| panic!("usage.spans.upsert refused a span of {app}: {error}"));
}

/// The Engine's own answer for the interval the page just read. The pre-dotted
/// name is what the current Atlas client sends, so the Engine has to answer it
/// with both ends of the interval.
fn analytics(engine: &Engine, range: &Range) -> Value {
    engine
        .rpc(
            "get_usage_analytics",
            json!({
                "from_ms": range.from_ms,
                "to_ms": range.to_ms,
                "top_apps_limit": 50,
                "recent_sessions_limit": 50,
            }),
        )
        .unwrap_or_else(|error| panic!("get_usage_analytics refused {range:?}: {error}"))
}

/// The totals and the rows agree, or the page is telling the person something
/// the Engine never recorded.
fn assert_same_totals(report: &Value, snapshot: &Value, range: &Range) {
    let summary = &snapshot["summary"];
    assert_eq!(
        summary["totalForegroundMs"], report["activeMs"],
        "active time differs from the Engine's summary for {range:?}"
    );
    assert_eq!(
        summary["totalIdleMs"], report["idleMs"],
        "idle time differs from the Engine's summary for {range:?}"
    );
    assert_eq!(
        page_rows(report),
        engine_rows(snapshot),
        "the rows differ from the Engine's top apps for {range:?}"
    );
}

/// The page's rows: `id -> (active, idle)`.
fn page_rows(report: &Value) -> BTreeMap<String, (i64, i64)> {
    rows(report, "apps", "activeMs")
}

/// The Engine's rows, read the same way: `id -> (foreground, idle)`.
fn engine_rows(snapshot: &Value) -> BTreeMap<String, (i64, i64)> {
    rows(snapshot, "topApps", "foregroundMs")
}

fn rows(value: &Value, list: &str, active: &str) -> BTreeMap<String, (i64, i64)> {
    value[list]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|row| {
            let id = row["id"].as_str().unwrap_or_default().to_owned();
            (
                id,
                (
                    row[active].as_i64().unwrap_or_default(),
                    row["idleMs"].as_i64().unwrap_or_default(),
                ),
            )
        })
        .collect()
}
