pub use domain::app_identity::canonical_app_key;
use domain::types::{TopAppEntry, UsageProcessCandidate};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};

// Canonical app identity + top-apps merge.
//
// `tracked_apps.id` historically hashed the full normalized exe path. Apps
// whose exe moves on update (Squirrel `app-1.0.x`, per-version browser dirs)
// got a new id every update — the same app appeared several times in
// analytics. The tracker now hashes the canonical identity below, and
// `load_usage_analytics` merges legacy per-path rows under the same key so
// already-accumulated data dedupes without touching stored records.

/// System-noise processes live under %SystemRoot% (explorer, sihost,
/// searchhost, textinputhost, dllhost, ...). Analytics marks rows instead of
/// dropping them — the UI hides them by default behind a toggle, and stored
/// records stay untouched.
pub fn is_system_path(normalized_exe_path: &str, windows_dir: &str) -> bool {
    let dir = windows_dir
        .trim()
        .trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase();
    if dir.is_empty() {
        return false;
    }
    normalized_exe_path
        .trim()
        .replace('/', "\\")
        .to_lowercase()
        .starts_with(&format!("{dir}\\"))
}

/// Candidate pickers (`list_recent_usage_processes`, `search_usage_processes`)
/// group by `tracked_apps.id`, which used to hash the full path — the same
/// game across version dirs produced duplicate picker rows. Collapse to one
/// candidate per canonical exe identity; callers order by last_seen_at DESC,
/// so the first row per key is the freshest.
pub(super) fn dedup_usage_process_candidates(
    candidates: Vec<UsageProcessCandidate>,
) -> Vec<UsageProcessCandidate> {
    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .filter(|candidate| {
            seen.insert(canonical_app_key(
                candidate.exe_path.as_deref().unwrap_or_default(),
                candidate.process_name.as_deref().unwrap_or_default(),
            ))
        })
        .collect()
}

fn newer_than(a: &Option<String>, b: &Option<String>) -> bool {
    // started_at/ended_at are RFC3339 — lexicographic compare is chronological.
    match (a, b) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(x), Some(y)) => x > y,
    }
}

/// Merge per-`tracked_apps.id` aggregates into one row per canonical exe
/// identity. Representative fields (name, path, icon, id) come from the row
/// with the freshest `last_seen_at` — the post-update path carries the
/// version-info display name; time and session counts are summed. Rows are
/// sorted by active time (foreground_ms: focused and not idle) descending.
pub fn merge_top_apps(
    rows: Vec<TopAppEntry>,
    limit: usize,
    windows_dir: Option<&str>,
) -> Vec<TopAppEntry> {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, TopAppEntry> = HashMap::new();
    for row in rows {
        let key = canonical_app_key(&row.normalized_path, &row.process_name);
        match groups.get_mut(&key) {
            Some(acc) => {
                acc.runtime_ms = acc.runtime_ms.saturating_add(row.runtime_ms);
                acc.foreground_ms = acc.foreground_ms.saturating_add(row.foreground_ms);
                acc.idle_ms = acc.idle_ms.saturating_add(row.idle_ms);
                acc.sessions = acc.sessions.saturating_add(row.sessions);
                if newer_than(&row.last_seen_at, &acc.last_seen_at) {
                    acc.id = row.id;
                    acc.display_name = row.display_name;
                    acc.process_name = row.process_name;
                    acc.normalized_path = row.normalized_path;
                    acc.icon_ref = row.icon_ref.or_else(|| acc.icon_ref.take());
                    acc.last_seen_at = row.last_seen_at;
                } else if acc.icon_ref.is_none() {
                    acc.icon_ref = row.icon_ref;
                }
            }
            None => {
                order.push(key.clone());
                groups.insert(key, row);
            }
        }
    }
    let mut merged: Vec<TopAppEntry> = order
        .into_iter()
        .filter_map(|key| groups.remove(&key))
        .map(|mut row| {
            row.is_system =
                windows_dir.is_some_and(|dir| is_system_path(&row.normalized_path, dir));
            row
        })
        .collect();
    merged.sort_by(|a, b| {
        b.foreground_ms
            .cmp(&a.foreground_ms)
            .then_with(|| b.runtime_ms.cmp(&a.runtime_ms))
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
            .then_with(|| a.display_name.cmp(&b.display_name))
    });
    merged.truncate(limit);
    merged
}

// Older trackers sometimes stored a document or profile title as display_name.
// Resolve those labels on read without changing synced history.

/// Separators Windows apps put between an open document and their own name.
const TITLE_SEPARATORS: [&str; 5] = [" — ", " – ", " - ", " | ", " · "];

/// Formats that mean "this string names a document". Code extensions are absent
/// on purpose: ".js" in "Node.js" is a product name, not an open file.
const DOCUMENT_EXTENSIONS: [&str; 20] = [
    "md", "txt", "pdf", "doc", "docx", "rtf", "odt", "csv", "xls", "xlsx", "ppt", "pptx", "png",
    "jpg", "jpeg", "gif", "svg", "mp4", "log", "zip",
];

/// Ids whose stored `display_name` is one of their own recorded window titles.
///
/// One scan per request, shared by all returned rows.
pub(super) fn load_names_echoed_by_titles(conn: &Connection) -> Result<HashSet<String>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT usage_sessions.tracked_app_id
             FROM usage_sessions
             JOIN tracked_apps ON tracked_apps.id = usage_sessions.tracked_app_id
             WHERE usage_sessions.window_title = tracked_apps.display_name COLLATE NOCASE",
        )
        .map_err(|e| e.to_string())?;
    let echoed = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<HashSet<String>, _>>()
        .map_err(|e| e.to_string())?;
    Ok(echoed)
}

/// The label to show for an app whose stored `display_name` may be a legacy
/// window title. `None` means the row carries no stored name at all, so the
/// caller keeps its own fallback.
///
/// `name_echoed_by_title` is read-time evidence that the stored name is one of
/// the app's own recorded window titles.
pub(super) fn resolve_app_label(
    display_name: Option<&str>,
    process_name: Option<&str>,
    exe_path: Option<&str>,
    name_echoed_by_title: bool,
) -> Option<String> {
    let stored = display_name
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    let stem = exe_stem(process_name, exe_path);
    let Some(executable) = stem.as_deref() else {
        return Some(stored.to_string());
    };
    let key = normalize_label(executable);
    // Product names can themselves contain separators (Code - Insiders).
    if TITLE_SEPARATORS.iter().any(|sep| executable.contains(sep))
        && normalize_label(stored).ends_with(&key)
        && app_label(stored).is_some()
    {
        return Some(stored.to_string());
    }
    // A profile can follow the product. Only trust segments supported by
    // the executable, never an arbitrary last tab, chat or workspace name.
    let mut rest = stored;
    while let Some((prefix, candidate)) = split_last_segment(rest) {
        if names_product(candidate, &key) {
            return Some(candidate.to_string());
        }
        rest = prefix;
    }
    if name_echoed_by_title || app_label(stored).is_none() {
        return if names_product(rest, &key) {
            Some(rest.to_string())
        } else {
            stem
        };
    }
    Some(stored.to_string())
}

fn names_product(candidate: &str, key: &str) -> bool {
    if key.is_empty() || app_label(candidate).is_none() {
        return false;
    }
    let label = normalize_label(candidate);
    label == key
        || (key.chars().count() >= 3 && label.ends_with(key))
        || matches!(
            (key, label.as_str()),
            ("msedge", "microsoftedge") | ("winword", "microsoftword")
        )
}

fn split_last_segment(name: &str) -> Option<(&str, &str)> {
    let (index, separator) = TITLE_SEPARATORS
        .into_iter()
        .filter_map(|separator| name.rfind(separator).map(|index| (index, separator)))
        .max_by_key(|(index, _)| *index)?;
    Some((&name[..index], name[index + separator.len()..].trim()))
}

/// A usable app label: no path, no document, no leftover title text.
fn app_label(candidate: &str) -> Option<&str> {
    let candidate = candidate.trim();
    let length = candidate.chars().count();
    if !(2..=48).contains(&length)
        || candidate.contains('/')
        || candidate.contains('\\')
        || candidate.contains("://")
        || !candidate.chars().any(char::is_alphabetic)
        || ends_with_document_extension(candidate)
    {
        return None;
    }
    Some(candidate)
}

fn ends_with_document_extension(name: &str) -> bool {
    match name.rsplit_once('.') {
        Some((stem, extension)) => {
            !stem.trim().is_empty()
                && DOCUMENT_EXTENSIONS
                    .iter()
                    .any(|known| extension.trim().eq_ignore_ascii_case(known))
        }
        None => false,
    }
}

fn normalize_label(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Executable name without its directory and extension — the tracker's own
/// fallback for an app with no usable metadata.
fn exe_stem(process_name: Option<&str>, exe_path: Option<&str>) -> Option<String> {
    let file = [process_name, exe_path]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|value| !value.is_empty())?;
    let file = file.rsplit(['/', '\\']).next().unwrap_or(file).trim();
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).trim();
    (!stem.is_empty()).then(|| stem.to_string())
}
