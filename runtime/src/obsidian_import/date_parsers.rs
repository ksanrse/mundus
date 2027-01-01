//! Pure filename & calendar date parsers (ISO, Russian/European, ISO weeks,
//! quarters, multilingual months, and years).

use chrono::{Datelike, NaiveDate};

use super::types::PeriodKind;

#[derive(Debug, Clone)]
pub struct ParsedDate {
    pub period: PeriodKind,
    pub start_date: NaiveDate,
    pub end_date: NaiveDate,
    pub source: &'static str,
}

/// Parses a date or periodic identifier from a filename stem (without `.md`).
pub fn parse_date_from_stem(stem: &str, configured_format: Option<&str>) -> Option<ParsedDate> {
    let trimmed = stem.trim();
    if let Some(fmt) = configured_format {
        let leaf_fmt = fmt.rsplit('/').next().unwrap_or(fmt);
        if let Some(date) = parse_with_moment_format(trimmed, leaf_fmt) {
            return Some(ParsedDate {
                period: PeriodKind::Daily,
                start_date: date,
                end_date: date,
                source: "config_format",
            });
        }
    }
    if let Some(date) = parse_common_daily(trimmed) {
        return Some(ParsedDate {
            period: PeriodKind::Daily,
            start_date: date,
            end_date: date,
            source: "filename_date",
        });
    }
    if let Some((start, end)) = parse_iso_week(trimmed) {
        return Some(ParsedDate {
            period: PeriodKind::Weekly,
            start_date: start,
            end_date: end,
            source: "filename_week",
        });
    }
    if let Some((start, end)) = parse_quarter(trimmed) {
        return Some(ParsedDate {
            period: PeriodKind::Quarterly,
            start_date: start,
            end_date: end,
            source: "filename_quarter",
        });
    }
    if let Some((start, end)) = parse_month(trimmed) {
        return Some(ParsedDate {
            period: PeriodKind::Monthly,
            start_date: start,
            end_date: end,
            source: "filename_month",
        });
    }
    if let Some((start, end)) = parse_year(trimmed) {
        return Some(ParsedDate {
            period: PeriodKind::Yearly,
            start_date: start,
            end_date: end,
            source: "filename_year",
        });
    }
    None
}

pub fn parse_common_daily(stem: &str) -> Option<NaiveDate> {
    let prefix = stem.split_whitespace().next().unwrap_or(stem);
    for fmt in ["%Y-%m-%d", "%d.%m.%Y", "%Y.%m.%d", "%Y%m%d", "%d-%m-%Y"] {
        if let Ok(d) = NaiveDate::parse_from_str(prefix, fmt) {
            if (1970..=2100).contains(&d.year()) {
                return Some(d);
            }
        }
    }
    None
}

fn parse_with_moment_format(stem: &str, moment_fmt: &str) -> Option<NaiveDate> {
    let chrono_fmt = moment_fmt
        .replace("YYYY", "%Y")
        .replace("DD", "%d")
        .replace("MM", "%m");
    NaiveDate::parse_from_str(stem, &chrono_fmt).ok()
}

fn parse_iso_week(stem: &str) -> Option<(NaiveDate, NaiveDate)> {
    let upper = stem.to_uppercase();
    let (year_s, week_s) = upper.split_once("-W").or_else(|| upper.split_once(" W"))?;
    let year: i32 = year_s.trim().parse().ok()?;
    let week: u32 = week_s.trim().parse().ok()?;
    let start = NaiveDate::from_isoywd_opt(year, week, chrono::Weekday::Mon)?;
    let end = NaiveDate::from_isoywd_opt(year, week, chrono::Weekday::Sun)?;
    Some((start, end))
}

fn parse_quarter(stem: &str) -> Option<(NaiveDate, NaiveDate)> {
    let upper = stem.to_uppercase();
    let (year_s, q_s) = upper.split_once("-Q").or_else(|| upper.split_once(" Q"))?;
    let year: i32 = year_s.trim().parse().ok()?;
    let q: u32 = q_s.trim().parse().ok()?;
    if !(1..=4).contains(&q) || !(1970..=2100).contains(&year) {
        return None;
    }
    let start_month = (q - 1) * 3 + 1;
    let end_month = start_month + 2;
    let start = NaiveDate::from_ymd_opt(year, start_month, 1)?;
    let end = last_day_of_month(year, end_month)?;
    Some((start, end))
}

fn parse_month(stem: &str) -> Option<(NaiveDate, NaiveDate)> {
    if stem.len() == 7 && (stem.as_bytes()[4] == b'-' || stem.as_bytes()[4] == b'.') {
        let year: i32 = stem[..4].parse().ok()?;
        let month: u32 = stem[5..7].parse().ok()?;
        if (1970..=2100).contains(&year) && (1..=12).contains(&month) {
            return Some((
                NaiveDate::from_ymd_opt(year, month, 1)?,
                last_day_of_month(year, month)?,
            ));
        }
    }
    let cleaned = stem.replace(',', " ");
    let parts: Vec<&str> = cleaned.split_whitespace().collect();
    if parts.len() == 2 {
        if let (Some(month), Ok(year)) = (month_name_to_num(parts[0]), parts[1].parse::<i32>()) {
            if (1970..=2100).contains(&year) {
                return Some((
                    NaiveDate::from_ymd_opt(year, month, 1)?,
                    last_day_of_month(year, month)?,
                ));
            }
        }
    }
    None
}

fn parse_year(stem: &str) -> Option<(NaiveDate, NaiveDate)> {
    if stem.len() == 4 && stem.bytes().all(|b| b.is_ascii_digit()) {
        let year: i32 = stem.parse().ok()?;
        if (1970..=2100).contains(&year) {
            return Some((
                NaiveDate::from_ymd_opt(year, 1, 1)?,
                NaiveDate::from_ymd_opt(year, 12, 31)?,
            ));
        }
    }
    None
}

fn last_day_of_month(year: i32, month: u32) -> Option<NaiveDate> {
    let (next_y, next_m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(next_y, next_m, 1)?.pred_opt()
}

fn month_name_to_num(word: &str) -> Option<u32> {
    match word.to_lowercase().as_str() {
        "january" | "jan" | "январь" | "янв" => Some(1),
        "february" | "feb" | "февраль" | "фев" => Some(2),
        "march" | "mar" | "март" | "мар" => Some(3),
        "april" | "apr" | "апрель" | "апр" => Some(4),
        "may" | "май" => Some(5),
        "june" | "jun" | "июнь" | "июн" => Some(6),
        "july" | "jul" | "июль" | "июл" => Some(7),
        "august" | "aug" | "август" | "авг" => Some(8),
        "september" | "sep" | "sept" | "сентябрь" | "сен" => Some(9),
        "october" | "oct" | "октябрь" | "окт" => Some(10),
        "november" | "nov" | "ноябрь" | "ноя" => Some(11),
        "december" | "dec" | "декабрь" | "дек" => Some(12),
        _ => None,
    }
}
