//! What the Activity page shows: time per application, clipped to the exact
//! range the page asked for.
//!
//! The store keeps usage as compact spans of one UTC day, and `usage.timeline`
//! reads one such day, paged (`docs/usage-timeline.md`). The page asks in
//! calendar terms — «сегодня», «7 дней», «30 дней» — so it arrives as two
//! instants, and this module does the two things the wire cannot:
//!
//!   * it reads every UTC day the range touches and clips each span to the
//!     range, so a span that began before the range started counts only for the
//!     part inside it, and one that runs past its end stops there;
//!   * it turns the spans into one row per application, active and idle apart,
//!     with the merged runs the drilldown draws.
//!
//! Where the range comes from is the page's business: the local calendar —
//! including a DST change inside the range — lives with `Date`, and the Engine
//! keeps UTC days. Titles are never asked for: the page has no use for a window
//! title, and a private span would not carry one anyway.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::engine::Engine;

/// The spans of one UTC day, and the offset a second page would start at
/// (`None` when the day came whole).
type Page = (Vec<Value>, Option<i64>);
/// Reads one page of one UTC day. Production answers from the range read it
/// already made; the seam stays so the tests can hand a day over by hand.
type Fetch<'a> = &'a mut dyn FnMut(&str, i64) -> Result<Page, String>;

/// Pages one UTC day may cost before the read is called off: a day that needs
/// more than this is not a timeline, and a loop that never ends would hang the
/// page's thread.
const MAX_PAGES_PER_DAY: usize = 200;
mod buckets;
mod labels;
mod span;

use span::{clip, span, Span};

#[cfg(test)]
pub(crate) use buckets::days_from_civil;
use buckets::{buckets, Bucket};
/// Runs one app's drilldown may carry. A month of minute-long spans is tens of
/// thousands of them; the blocks below merge them, and this bounds an app that
/// alternates idle and active faster than that.
const MAX_BLOCKS: usize = 400;
/// The longest range the page can ask for: three years plus a margin, so «год»
/// and «всё время» (the page sends the whole span it has and this caps it)
/// still read, while a broken instant cannot walk the store forever.
const MAX_RANGE_DAYS: i64 = 1100;
/// Ranges up to this many days are bucketed per day; longer ones per month,
/// so a year is twelve columns and not 365 of them.
const MAX_DAY_BUCKETS: i64 = 62;
const MS_PER_DAY: i64 = 86_400_000;

/// The instants the page asked for, in unix milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub from_ms: i64,
    pub to_ms: i64,
}

impl Range {
    pub fn new(from_ms: i64, to_ms: i64) -> Self {
        Self { from_ms, to_ms }
    }
}

/// A refused range says which rule it broke: the page renders the Engine's
/// words, so this one has to be a sentence too.
fn validate(range: &Range) -> Result<(), String> {
    if range.from_ms <= 0 || range.to_ms <= 0 {
        return Err("Начало периода раньше 1970 года — такой период не читается".to_owned());
    }
    if range.to_ms <= range.from_ms {
        return Err("Период заканчивается раньше, чем начинается".to_owned());
    }
    if range.to_ms - range.from_ms > MAX_RANGE_DAYS * MS_PER_DAY {
        return Err(format!(
            "Период длиннее {MAX_RANGE_DAYS} дней — столько активности страница не читает"
        ));
    }
    Ok(())
}

/// Every UTC day the range touches, oldest first, each with the instant that
/// day started at: a range that begins at 02:00 local and ends at 01:00 the
/// next day touches two UTC days, and both have to be read.
fn utc_days(range: &Range) -> Vec<(String, i64)> {
    let first = range.from_ms.div_euclid(MS_PER_DAY);
    let last = (range.to_ms - 1).div_euclid(MS_PER_DAY);
    (first..=last)
        .map(|index| (civil_date(index), index * MS_PER_DAY))
        .collect()
}

/// `YYYY-MM-DD` of a count of days since the epoch, in the proleptic Gregorian
/// calendar (Howard Hinnant's `civil_from_days`).
fn civil_date(days_since_epoch: i64) -> String {
    let (year, month, day) = buckets::civil_parts(days_since_epoch);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A run of one app's time that the drilldown shows: a stretch the app was in
/// the foreground, active or idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Block {
    pub start_ms: i64,
    pub end_ms: i64,
    pub idle: bool,
}

impl Block {
    fn to_json(self) -> Value {
        json!({ "startMs": self.start_ms, "endMs": self.end_ms, "idle": self.idle })
    }
}

/// One application's time inside the range.
#[derive(Default)]
struct AppTime {
    active_ms: i64,
    idle_ms: i64,
    blocks: Vec<Block>,
}

impl AppTime {
    /// Takes one already-clipped span. Spans arrive oldest first, so a span
    /// that touches the last block of the same kind extends it instead of
    /// opening another one — that is what turns a month of minute-long spans
    /// into the handful of runs a person actually reads.
    fn push(&mut self, span: Span) {
        if span.idle {
            self.idle_ms += span.end_ms - span.start_ms;
        } else {
            self.active_ms += span.end_ms - span.start_ms;
        }
        if let Some(last) = self.blocks.last_mut() {
            if last.idle == span.idle && span.start_ms <= last.end_ms {
                last.end_ms = last.end_ms.max(span.end_ms);
                return;
            }
        }
        if self.blocks.len() < MAX_BLOCKS {
            self.blocks.push(Block {
                start_ms: span.start_ms,
                end_ms: span.end_ms,
                idle: span.idle,
            });
        }
    }
}

/// One application in the report, named and totalled.
struct App {
    id: String,
    name: String,
    active_ms: i64,
    idle_ms: i64,
    blocks: Vec<Block>,
}

/// Everything the page shows for one range, plus what could not be read.
struct Report {
    apps: Vec<App>,
    active_ms: i64,
    idle_ms: i64,
    buckets: Vec<Bucket>,
    /// Periods when collection was not running, marked by the tracker. They
    /// carry no usage time; the page renders them as "collection was down
    /// here" instead of an unexplained gap.
    gaps: Vec<Block>,
    /// A read that partly failed says so on the page: totals that silently miss
    /// a piece of the range are worse than a total with a caveat.
    warning: Option<String>,
}

impl Report {
    fn to_json(&self, period: &str, range: &Range) -> Value {
        json!({
            "period": period,
            "fromMs": range.from_ms,
            "toMs": range.to_ms,
            "activeMs": self.active_ms,
            "idleMs": self.idle_ms,
            "buckets": self.buckets.iter().map(Bucket::to_json).collect::<Vec<_>>(),
            "apps": self
                .apps
                .iter()
                .map(|app| {
                    json!({
                        "id": app.id,
                        "name": app.name,
                        "activeMs": app.active_ms,
                        "idleMs": app.idle_ms,
                    })
                })
                .collect::<Vec<_>>(),
            "gaps": self.gaps.iter().map(|gap| gap.to_json()).collect::<Vec<_>>(),
            "warning": self.warning,
            "error": Value::Null,
        })
    }
}

/// The page shows this instead of numbers, with the same shape: a read that
/// failed must not read as «за этот период ничего не было».
fn failure(period: &str, range: &Range, error: &str) -> Value {
    json!({
        "period": period,
        "fromMs": range.from_ms,
        "toMs": range.to_ms,
        "activeMs": 0,
        "idleMs": 0,
        "buckets": [],
        "apps": [],
        "gaps": [],
        "warning": Value::Null,
        "error": error,
    })
}

/// The last read, kept so a drilldown is a slice of memory and not a second
/// walk of the month.
#[derive(Default)]
pub struct Cache {
    report: Option<Report>,
}

impl Cache {
    /// Reads the range and replaces what the cache holds.
    pub fn reload(&mut self, engine: &Engine, period: &str, range: &Range) -> Value {
        match read(engine, range) {
            Ok(report) => {
                let value = report.to_json(period, range);
                self.report = Some(report);
                value
            }
            Err(error) => {
                self.report = None;
                failure(period, range, &error)
            }
        }
    }

    /// The runs of one application from the last read. No Engine call: the
    /// spans are already here, and one call per app would be a conversation
    /// with the Engine per row the person opens.
    pub fn detail(&self, id: &str) -> Value {
        let blocks = self
            .report
            .as_ref()
            .and_then(|report| report.apps.iter().find(|app| app.id == id))
            .map(|app| app.blocks.as_slice())
            .unwrap_or_default();
        json!({
            "id": id,
            "intervals": blocks.iter().map(|block| block.to_json()).collect::<Vec<_>>(),
        })
    }
}

fn read(engine: &Engine, range: &Range) -> Result<Report, String> {
    validate(range)?;
    let mut times: HashMap<String, AppTime> = HashMap::new();
    let mut day_totals: HashMap<i64, (i64, i64)> = HashMap::new();
    let mut day_apps: HashMap<(i64, String), i64> = HashMap::new();
    let mut gaps: Vec<Block> = Vec::new();
    let days = utc_days(range);
    let mut by_day = range_days(engine, &days)?;
    collect(
        range,
        &days,
        &mut |day, _offset| Ok((by_day.remove(day).unwrap_or_default(), None)),
        &mut times,
        &mut day_totals,
        &mut day_apps,
        &mut gaps,
    )?;
    let columns = buckets(range, &days, &day_totals, &day_apps);
    let mut warning = None;
    let names = match labels::resolve(engine, &mut times) {
        Ok(names) => names,
        Err(error) => {
            // The timeline still answers; only the labels are missing. Named
            // rows matter enough to say so, not enough to blank the page.
            warning = Some(format!("Имена приложений не прочитаны: {error}"));
            HashMap::new()
        }
    };
    Ok(report(times, &names, columns, gaps, warning))
}

/// Every day of the range in one call. `include_titles` stays false: the page
/// never shows a title, and asking for one would carry the person's window
/// titles into this process for nothing.
///
/// One call, not one per day: a year of single-day reads cost ten seconds of
/// waiting per range switch, which is what a slow button felt like.
fn range_days(
    engine: &Engine,
    days: &[(String, i64)],
) -> Result<HashMap<String, Vec<Value>>, String> {
    let (Some((from_day, _)), Some((to_day, _))) = (days.first(), days.last()) else {
        return Ok(HashMap::new());
    };
    let answer = engine.rpc(
        "usage.timeline.range",
        json!({
            "from_day": from_day,
            "to_day": to_day,
            "include_titles": false,
        }),
    )?;
    let mut by_day: HashMap<String, Vec<Value>> = HashMap::new();
    for day in answer
        .get("days")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let Some(name) = day.get("day").and_then(Value::as_str) else {
            continue;
        };
        let items = day
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        by_day.insert(name.to_owned(), items);
    }
    Ok(by_day)
}

/// Reads every day of the range, page by page, and clips what comes back.
/// Every touched day is also totalled here, so the page's chart has a column
/// even for a day with nothing in it.
fn collect(
    range: &Range,
    days: &[(String, i64)],
    fetch: Fetch<'_>,
    times: &mut HashMap<String, AppTime>,
    day_totals: &mut HashMap<i64, (i64, i64)>,
    day_apps: &mut HashMap<(i64, String), i64>,
    gaps: &mut Vec<Block>,
) -> Result<(), String> {
    for (day, day_start_ms) in days {
        let mut offset = 0;
        let mut pages = 0;
        let mut day_active = 0;
        let mut day_idle = 0;
        loop {
            let (items, next) = fetch(day, offset).map_err(|error| format!("{day}: {error}"))?;
            for item in &items {
                let Some(app_id) = item.get("appId").and_then(Value::as_str) else {
                    continue;
                };
                let Some(span) = span(*day_start_ms, item).and_then(|span| clip(span, range))
                else {
                    continue;
                };
                // Gap markers carry no usage time: they are surfaced for the
                // page but never counted as active or idle.
                if span.collection_down {
                    if let Some(last) = gaps.last_mut() {
                        if span.start_ms <= last.end_ms {
                            last.end_ms = last.end_ms.max(span.end_ms);
                            continue;
                        }
                    }
                    gaps.push(Block {
                        start_ms: span.start_ms,
                        end_ms: span.end_ms,
                        idle: false,
                    });
                    continue;
                }
                if span.idle {
                    day_idle += span.end_ms - span.start_ms;
                } else {
                    day_active += span.end_ms - span.start_ms;
                    *day_apps
                        .entry((*day_start_ms, app_id.to_owned()))
                        .or_default() += span.end_ms - span.start_ms;
                }
                times.entry(app_id.to_owned()).or_default().push(span);
            }
            pages += 1;
            match next {
                // `nextOffset` past the end is `null`, and a page that does not
                // move forward would loop forever on a stale answer.
                Some(next) if next > offset => {
                    if pages >= MAX_PAGES_PER_DAY {
                        return Err(format!(
                            "{day}: больше {MAX_PAGES_PER_DAY} страниц — \
                             столько активности за день не показывается"
                        ));
                    }
                    offset = next;
                }
                Some(_) => return Err(format!("{day}: некорректное смещение страницы")),
                None => break,
            }
        }
        day_totals.insert(*day_start_ms, (day_active, day_idle));
    }
    Ok(())
}

fn report(
    times: HashMap<String, AppTime>,
    names: &HashMap<String, String>,
    buckets: Vec<Bucket>,
    gaps: Vec<Block>,
    warning: Option<String>,
) -> Report {
    let mut apps: Vec<App> = times
        .into_iter()
        .map(|(id, time)| App {
            name: label(&id, names),
            id,
            active_ms: time.active_ms,
            idle_ms: time.idle_ms,
            blocks: time.blocks,
        })
        .collect();
    // The page reads top down: the app that held the foreground longest leads,
    // and the id breaks a tie so two reads of one range agree.
    apps.sort_by(|left, right| {
        right
            .active_ms
            .cmp(&left.active_ms)
            .then(right.idle_ms.cmp(&left.idle_ms))
            .then(left.id.cmp(&right.id))
    });
    Report {
        active_ms: apps.iter().map(|app| app.active_ms).sum(),
        idle_ms: apps.iter().map(|app| app.idle_ms).sum(),
        apps,
        buckets,
        gaps,
        warning,
    }
}

/// The name a row wears. The tracked app id is a hash, so it is no name: an app
/// the labels response does not cover keeps its id short enough to tell rows
/// apart and reads as unnamed, instead of pretending to be something it is not.
fn label(id: &str, names: &HashMap<String, String>) -> String {
    match names.get(id) {
        Some(name) => name.clone(),
        None => {
            let short: String = id.chars().take(8).collect();
            if short.is_empty() {
                "Приложение без имени".to_owned()
            } else {
                format!("Приложение без имени ({short}…)")
            }
        }
    }
}

#[cfg(test)]
mod tests;
