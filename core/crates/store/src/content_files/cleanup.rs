//! Removing files that nothing has referred to for 30 days.
//!
//! The wait is counted pass by pass, at most a day at a time, so a clock that
//! jumps does not remove anything early. Any error while looking for references
//! ends the pass before a file is touched. The caller runs the pass in a write
//! transaction: no object can start referring to a file half way through.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use automerge::{AutoCommit, AutomergeError, ObjId, ObjType, Prop, ReadDoc, Value, ROOT};
use rusqlite::{params, Connection};

use super::references::{referenced_files, references_in, REFERENCE_PREFIX};
use super::{ContentFiles, ContentHash};

const UNNEEDED_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const COUNTED_PER_PASS: Duration = Duration::from_secs(24 * 60 * 60);
/// The id of a `core.image` description, as a link or a property names it.
const DESCRIPTION_PREFIX: &str = "image:";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CleanupReport {
    pub removed: usize,
    /// Files nothing refers to that are still kept.
    pub waiting: usize,
}

struct Wait {
    waited_ms: i64,
    seen_ms: i64,
    write_mark: i64,
}

/// `before_remove` lets a test act between the decision and the removal.
pub fn collect_unneeded(
    conn: &Connection,
    files: &ContentFiles,
    now: SystemTime,
    before_remove: &mut dyn FnMut(&ContentHash),
) -> Result<CleanupReport, String> {
    let stored = files.list().map_err(|error| error.to_string())?;
    let needed = needed_files(conn)?;
    let mut waits = load_waits(conn)?;
    let now_ms = now
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_millis() as i64;
    let mut report = CleanupReport::default();
    let mut due = Vec::new();
    for (hash, mark) in stored {
        let previous = waits.remove(hash.as_str());
        if needed.contains(&hash) {
            forget(conn, hash.as_str())?;
            continue;
        }
        // A file written again since the last pass starts over.
        let waited_ms = previous
            .filter(|wait| wait.write_mark == mark)
            .map_or(0, |wait| {
                let since = (now_ms - wait.seen_ms).clamp(0, COUNTED_PER_PASS.as_millis() as i64);
                wait.waited_ms + since
            });
        conn.execute(
            "INSERT OR REPLACE INTO content_file_unneeded(sha256, waited_ms, seen_ms, write_mark)
             VALUES (?1, ?2, ?3, ?4)",
            params![hash.as_str(), waited_ms, now_ms, mark],
        )
        .map_err(|error| error.to_string())?;
        report.waiting += 1;
        if waited_ms >= UNNEEDED_FOR.as_millis() as i64 {
            due.push((hash, mark));
        }
    }
    // What is left names files that are gone.
    for sha256 in waits.keys() {
        forget(conn, sha256)?;
    }
    if due.is_empty() {
        return Ok(report);
    }
    // Reading every document is costly, so only a removal pays for it.
    let choosable = document_references(conn)?;
    for (hash, mark) in due {
        if choosable.contains(&hash) {
            forget(conn, hash.as_str())?;
            report.waiting -= 1;
            continue;
        }
        before_remove(&hash);
        match files.remove_unwritten(&hash, mark) {
            Ok(true) => {
                forget(conn, hash.as_str())?;
                report.waiting -= 1;
                report.removed += 1;
            }
            Ok(false) => {}
            // Windows may refuse while the file is open; the next pass retries.
            Err(error) => eprintln!("[files] cannot remove {hash}: {error}"),
        }
    }
    Ok(report)
}

fn forget(conn: &Connection, sha256: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM content_file_unneeded WHERE sha256 = ?1",
        [sha256],
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

fn load_waits(conn: &Connection) -> Result<HashMap<String, Wait>, String> {
    let mut statement = conn
        .prepare("SELECT sha256, waited_ms, seen_ms, write_mark FROM content_file_unneeded")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| {
            let wait = Wait {
                waited_ms: row.get(1)?,
                seen_ms: row.get(2)?,
                write_mark: row.get(3)?,
            };
            Ok((row.get(0)?, wait))
        })
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<_, _>>()
        .map_err(|error| error.to_string())
}

fn found_in(text: &str, found: &mut BTreeSet<ContentHash>) {
    found.extend(references_in(text, REFERENCE_PREFIX));
    found.extend(references_in(text, DESCRIPTION_PREFIX));
}

/// Adds the files named in the text columns of a query.
fn search(conn: &Connection, sql: &str, found: &mut BTreeSet<ContentHash>) -> Result<(), String> {
    let mut statement = conn.prepare(sql).map_err(|error| error.to_string())?;
    let columns = statement.column_count();
    let mut rows = statement.query([]).map_err(|error| error.to_string())?;
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        for column in 0..columns {
            let text: String = row.get(column).map_err(|error| error.to_string())?;
            found_in(&text, found);
        }
    }
    Ok(())
}

/// Every file the database still has a use for, as the cleanup counts it.
pub(crate) fn all_references(conn: &Connection) -> Result<BTreeSet<ContentHash>, String> {
    let mut found = needed_files(conn)?;
    found.extend(document_references(conn)?);
    Ok(found)
}

/// References from objects, trashed ones included, from links to a
/// description, and from task values a conflict can still be resolved to.
fn needed_files(conn: &Connection) -> Result<BTreeSet<ContentHash>, String> {
    let mut found = referenced_files(conn, None)?.0;
    search(
        conn,
        "SELECT content_json, props_json FROM objects WHERE type_id != 'core.image' \
         AND (instr(content_json, 'image:') > 0 OR instr(props_json, 'image:') > 0)",
        &mut found,
    )?;
    search(
        conn,
        "SELECT l.target_object_id FROM object_links l \
         JOIN objects s ON s.id = l.source_object_id \
         WHERE s.type_id != 'core.image' AND instr(l.target_object_id, 'image:') = 1",
        &mut found,
    )?;
    // Only the latest values: an operation another one follows is history
    // that nothing can bring back.
    search(
        conn,
        "SELECT o.operation_json FROM task_merge_operations o \
         JOIN objects task ON task.id = o.object_id \
         WHERE instr(o.operation_json, 'image') > 0 AND NOT EXISTS (\
             SELECT 1 FROM task_merge_operations n, json_each(n.operation_json, '$.parents') p \
             WHERE n.object_id = o.object_id AND p.value = o.operation_id)",
        &mut found,
    )?;
    Ok(found)
}

/// Files named by any current value of an Automerge document, including the
/// ones a conflict can still be resolved to. The documents are read as they
/// are, so that a changed type registration cannot stop the cleanup.
fn document_references(conn: &Connection) -> Result<BTreeSet<ContentHash>, String> {
    let mut statement = conn
        .prepare(
            "SELECT d.doc_bytes FROM crdt_docs d \
             JOIN objects o ON o.id = d.entity_id \
             WHERE d.family = 'object' AND o.type_id != 'core.image'",
        )
        .map_err(|error| error.to_string())?;
    let mut rows = statement.query([]).map_err(|error| error.to_string())?;
    let mut found = BTreeSet::new();
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        let bytes: Vec<u8> = row.get(0).map_err(|error| error.to_string())?;
        let doc = AutoCommit::load(&bytes).map_err(|error| error.to_string())?;
        values_in(&doc, &ROOT, &mut found).map_err(|error| error.to_string())?;
    }
    Ok(found)
}

fn values_in(
    doc: &AutoCommit,
    object: &ObjId,
    found: &mut BTreeSet<ContentHash>,
) -> Result<(), AutomergeError> {
    let props: Vec<Prop> = match doc.object_type(object)? {
        ObjType::Text => {
            found_in(&doc.text(object)?, found);
            return Ok(());
        }
        ObjType::List => (0..doc.length(object)).map(Prop::from).collect(),
        ObjType::Map | ObjType::Table => doc.keys(object).map(Prop::from).collect(),
    };
    for prop in props {
        for (value, id) in doc.get_all(object, prop)? {
            match value {
                Value::Object(_) => values_in(doc, &id, found)?,
                Value::Scalar(scalar) => {
                    if let Some(text) = scalar.as_str() {
                        found_in(text, found);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
