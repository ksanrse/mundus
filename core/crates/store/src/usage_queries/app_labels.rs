use super::process_projection::{
    canonical_app_key, load_names_echoed_by_titles, resolve_app_label,
};
use domain::types::UsageAppLabel;
use rusqlite::Connection;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Read names even for apps absent from the all-time top list. Versioned
/// installs share the newest tracked id, including across request batches.
pub fn load_app_labels(
    conn: &Connection,
    ids: &[String],
) -> Result<BTreeMap<String, UsageAppLabel>, String> {
    let mut result = BTreeMap::new();
    if ids.is_empty() {
        return Ok(result);
    }
    let requested: HashSet<_> = ids.iter().map(String::as_str).collect();
    let echoed = load_names_echoed_by_titles(conn)?;
    let mut statement = conn
        .prepare(
            "SELECT id, normalized_exe_path, process_name, display_name
             FROM tracked_apps ORDER BY last_seen_at DESC, id",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    let mut apps = HashMap::new();
    for row in rows {
        let (id, path, process, name) = row.map_err(|error| error.to_string())?;
        let key = canonical_app_key(&path, &process);
        let label = apps.entry(key).or_insert_with(|| UsageAppLabel {
            canonical_id: id.clone(),
            display_name: resolve_app_label(
                name.as_deref(),
                Some(&process),
                Some(&path),
                echoed.contains(&id),
            )
            .unwrap_or(process),
        });
        if requested.contains(id.as_str()) {
            result.insert(id, label.clone());
            if result.len() == requested.len() {
                break;
            }
        }
    }
    Ok(result)
}
