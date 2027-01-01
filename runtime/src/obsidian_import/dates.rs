//! Multilingual journal folder dictionary, tag classification, and timestamp resolution.

use std::path::Path;

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat, TimeZone, Utc};

use super::date_parsers::parse_common_daily;
pub use super::date_parsers::{parse_date_from_stem, ParsedDate};
use super::types::{PeriodKind, PeriodPlacement};

/// Folder names recognized as journal directories across languages (lowercase).
const JOURNAL_FOLDER_NAMES: &[&str] = &[
    "дневник",
    "ежедневник",
    "ежедневные",
    "ежедневные заметки",
    "щоденник",
    "journal",
    "journals",
    "daily",
    "daily notes",
    "dailies",
    "diary",
    "logbook",
    "tagebuch",
    "tägliche notizen",
    "journal intime",
    "notes quotidiennes",
    "diario",
    "diário",
    "notas diarias",
    "dziennik",
    "diario personale",
    "日記",
    "日记",
    "日志",
];

const DEFAULT_TEMPLATE_FOLDERS: &[&str] = &["templates", "шаблоны", "template", "_templates"];

pub fn is_known_journal_folder_name(name: &str) -> bool {
    JOURNAL_FOLDER_NAMES.contains(&name.trim().to_lowercase().as_str())
}

pub fn is_default_template_folder(rel_path: &str) -> bool {
    rel_path
        .split('/')
        .any(|seg| DEFAULT_TEMPLATE_FOLDERS.contains(&seg.trim().to_lowercase().as_str()))
}

pub fn folder_matches_prefix(rel_folder: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let f = rel_folder.to_lowercase();
    let p = prefix.to_lowercase();
    f == p || f.starts_with(&format!("{p}/"))
}

pub fn period_from_tags(tags: &[String]) -> Option<PeriodKind> {
    for tag in tags {
        let lower = tag.trim_start_matches('#').to_lowercase();
        if lower.contains("dailynote") || lower == "daily" || lower == "journal/daily" {
            return Some(PeriodKind::Daily);
        }
        if lower.contains("weeklynote") || lower == "weekly" || lower == "journal/weekly" {
            return Some(PeriodKind::Weekly);
        }
        if lower.contains("monthlynote") || lower == "monthly" || lower == "journal/monthly" {
            return Some(PeriodKind::Monthly);
        }
        if lower.contains("quarterlynote") || lower == "quarterly" || lower == "journal/quarterly" {
            return Some(PeriodKind::Quarterly);
        }
        if lower.contains("yearlynote") || lower == "yearly" || lower == "journal/yearly" {
            return Some(PeriodKind::Yearly);
        }
    }
    None
}

pub fn has_journal_tag(tags: &[String]) -> bool {
    tags.iter().any(|t| {
        let lower = t.trim_start_matches('#').to_lowercase();
        lower == "journal"
            || lower.starts_with("journal/")
            || lower == "diary"
            || lower == "дневник"
            || lower.starts_with("дневник/")
    })
}

pub fn parse_frontmatter_datetime(raw: &str) -> Option<DateTime<Utc>> {
    let s = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%d.%m.%Y %H:%M:%S",
        "%d.%m.%Y %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(s, fmt) {
            return Some(local_naive_to_utc(ndt));
        }
    }
    parse_common_daily(s).map(noon_local_utc)
}

pub fn resolve_timestamps(
    parsed_stem: Option<&ParsedDate>,
    placement: PeriodPlacement,
    fm_created: Option<DateTime<Utc>>,
    fm_updated: Option<DateTime<Utc>>,
    file_path: &Path,
) -> (String, String, &'static str) {
    let (fs_created, fs_modified) = file_fs_times(file_path);
    let updated_utc = fm_updated
        .or(fs_modified)
        .or(fs_created)
        .unwrap_or_else(Utc::now);

    let (created_utc, source) = if let Some(parsed) = parsed_stem {
        let dt = match parsed.period {
            PeriodKind::Daily => {
                let same_day = fm_created
                    .or(fs_created)
                    .filter(|dt| dt.with_timezone(&Local).date_naive() == parsed.start_date);
                same_day.unwrap_or_else(|| noon_local_utc(parsed.start_date))
            }
            _ => match placement {
                PeriodPlacement::Start => local_date_time_utc(parsed.start_date, 0, 0),
                PeriodPlacement::End => local_date_time_utc(parsed.end_date, 23, 59),
            },
        };
        (dt, parsed.source)
    } else if let Some(dt) = fm_created {
        (dt, "frontmatter")
    } else if let Some(dt) = fs_created {
        (dt, "file_created")
    } else if let Some(dt) = fs_modified {
        (dt, "file_modified")
    } else {
        (Utc::now(), "import_time")
    };

    (
        created_utc.to_rfc3339_opts(SecondsFormat::Millis, true),
        updated_utc.to_rfc3339_opts(SecondsFormat::Millis, true),
        source,
    )
}

pub fn format_period_boundary(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

fn file_fs_times(path: &Path) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (None, None);
    };
    (
        meta.created().ok().map(DateTime::<Utc>::from),
        meta.modified().ok().map(DateTime::<Utc>::from),
    )
}

fn noon_local_utc(date: NaiveDate) -> DateTime<Utc> {
    local_date_time_utc(date, 12, 0)
}

fn local_date_time_utc(date: NaiveDate, hour: u32, min: u32) -> DateTime<Utc> {
    let time = NaiveTime::from_hms_opt(hour, min, 0).unwrap_or_default();
    local_naive_to_utc(NaiveDateTime::new(date, time))
}

fn local_naive_to_utc(ndt: NaiveDateTime) -> DateTime<Utc> {
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|| DateTime::<Utc>::from_naive_utc_and_offset(ndt, Utc))
}
