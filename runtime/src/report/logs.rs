//! Что прикладывается к отчёту: записи дневных JSON-логов за выбранное окно и
//! хвосты крешей. Пути и формат — знание Engine, приложение их не видит.

use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

/// Потолки: приёмник отвечает 413 на слишком большой отчёт, а логи за сутки
/// бывают крупнее, чем полезно для одного тикета.
pub(super) const MAX_LOGS_BYTES: usize = 192 * 1024;
pub(super) const MAX_CRASH_BYTES: usize = 96 * 1024;
/// Хвост каждого файла креша: последние строки, не весь backtrace.
const CRASH_TAIL_LINES: usize = 200;
/// Сколько свежих падений берём.
const MAX_CRASH_FILES: usize = 3;

/// Логи за окно и хвосты крешей — то, что увидит разбирающий тикет.
pub(super) fn logs_text(data_dir: &Path, since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let logs = keep_tail(
        &window_lines(&data_dir.join("logs"), since, now),
        MAX_LOGS_BYTES,
    );
    let crashes = keep_tail(&crash_tails(&data_dir.join("crashes")), MAX_CRASH_BYTES);
    format!("{logs}\n\n{crashes}").trim().to_owned()
}

/// Записи дневных JSON-логов за окно. Файл один на сутки (`mundus-engine.
/// <YYYY-MM-DD>`, дата в UTC — так его называет `tracing_appender`), поэтому
/// окно может лежать в сегодняшнем и во вчерашнем: читаем оба, от старого
/// к новому.
pub(super) fn window_lines(dir: &Path, since: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let today = now.date_naive();
    let mut lines: Vec<String> = Vec::new();
    for day in [today - Duration::days(1), today] {
        let path = dir.join(format!("mundus-engine.{day}"));
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        for line in std::io::BufRead::lines(std::io::BufReader::new(file)).map_while(Result::ok) {
            if in_window(&line, since) {
                // Запись уже прошла `RedactingWriter`; повторная чистка —
                // гарантия, а не надежда на порядок инициализации.
                lines.push(crate::observability::redact_log_line(&line));
            }
        }
    }
    lines.join("\n")
}

/// Попадает ли запись в окно: отметка времени внутри JSON (`tracing` пишет её
/// в UTC), строки без неё — продолжение, а не запись.
fn in_window(line: &str, since: DateTime<Utc>) -> bool {
    serde_json::from_str::<Value>(line)
        .ok()
        .and_then(|record| {
            record
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(|stamp| DateTime::parse_from_rfc3339(stamp).ok())
        })
        .is_some_and(|stamp| stamp >= since)
}

/// Хвосты крешей: последние строки каждого свежего `panic-*.log`. Имена
/// файлов начинаются с отметки времени, поэтому текстовая сортировка и есть
/// хронология.
pub(super) fn crash_tails(dir: &Path) -> String {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return String::new();
    };
    let mut files: Vec<std::path::PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("panic-") && name.ends_with(".log"))
        })
        .collect();
    files.sort();
    let start = files.len().saturating_sub(MAX_CRASH_FILES);
    files[start..].iter().map(|path| crash_tail(path)).collect()
}

/// Логи для авто-отчёта о краше: хвост именно этого падения и записи Engine за
/// час до него — то же окно, что увидел бы человек.
pub(super) fn crash_report_logs(data_dir: &Path, crash: &Path, now: DateTime<Utc>) -> String {
    let logs = keep_tail(
        &window_lines(&data_dir.join("logs"), now - Duration::hours(1), now),
        MAX_LOGS_BYTES,
    );
    format!("{}\n{}", crash_tail(crash), logs).trim().to_owned()
}

/// Хвост одного panic-файла с его именем в заголовке.
fn crash_tail(path: &Path) -> String {
    let Ok(body) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("panic.log");
    let lines: Vec<&str> = body.lines().collect();
    let from = lines.len().saturating_sub(CRASH_TAIL_LINES);
    let tail: Vec<String> = lines[from..]
        .iter()
        .map(|line| crate::observability::redact_text(line))
        .collect();
    format!("--- {name} ---\n{}\n", tail.join("\n"))
}

/// Оставляет самый свежий хвост: старые записи отрезаются первыми.
pub(super) fn keep_tail(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut cut = text.len() - max_bytes;
    while cut < text.len() && !text.is_char_boundary(cut) {
        cut += 1;
    }
    format!("[обрезано]\n{}", &text[cut..])
}
