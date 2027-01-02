//! The full-text index over objects. It is derived from them: a start compares
//! the two and rebuilds only an index that differs.
//!
//! A row's rowid is derived from the object id. `object_id` is not indexed by
//! FTS5, so looking a row up by it reads the whole index.

use std::collections::HashMap;

use domain::types::MundusCoreObject;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use super::{finish_savepoint, list_objects, search_text};

#[derive(PartialEq, Eq)]
struct Entry {
    object_id: String,
    title: String,
    body: String,
    props: String,
}

/// `None` for an object search does not show.
fn entry_of(object: &MundusCoreObject) -> Option<Entry> {
    let body = if matches!(
        object.type_id.as_str(),
        "core.sleep" | "core.body-measurement" | "core.blood-pressure" | "core.workout"
    ) {
        String::new()
    } else {
        search_text::extract_plain_text_from_value(&object.content_json)
    };
    object.deleted_at.is_none().then(|| Entry {
        object_id: object.id.clone(),
        title: object.title.clone(),
        body,
        props: search_text::extract_plain_text_from_value(&object.props_json),
    })
}

fn row_of(object_id: &str) -> i64 {
    let digest = Sha256::digest(object_id.as_bytes());
    let mut head = [0_u8; 8];
    head.copy_from_slice(&digest[..8]);
    i64::from_be_bytes(head) & i64::MAX
}

pub fn ensure_object_search_fts(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(crate::schema::CREATE_OBJECT_SEARCH_FTS)
        .map_err(|error| error.to_string())
}

pub fn object_search_fts_exists(conn: &Connection) -> Result<bool, String> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master \
         WHERE type='table' AND name='object_search_fts')",
        [],
        |row| row.get::<_, i64>(0),
    )
    .map(|value| value != 0)
    .map_err(|error| error.to_string())
}

/// Make the index say what the objects say. Covers a database from before the
/// index, rows an older Engine wrote, and changed rules of text extraction.
pub fn refresh_object_search_index(conn: &Connection) -> Result<(), String> {
    if !object_search_fts_exists(conn)? {
        return Ok(());
    }
    let expected: HashMap<i64, Entry> = list_objects(conn)?
        .iter()
        .filter_map(entry_of)
        .map(|entry| (row_of(&entry.object_id), entry))
        .collect();
    if index_holds(conn, &expected)? {
        return Ok(());
    }
    conn.execute_batch("SAVEPOINT mundus_core_refresh_search")
        .map_err(|error| error.to_string())?;
    let result = (|| {
        conn.execute("DELETE FROM object_search_fts", [])
            .map_err(|error| error.to_string())?;
        expected
            .iter()
            .try_for_each(|(row, entry)| insert(conn, *row, entry))
    })();
    finish_savepoint(conn, "mundus_core_refresh_search", result)
}

/// Whether the index has exactly these rows, read in one pass.
fn index_holds(conn: &Connection, expected: &HashMap<i64, Entry>) -> Result<bool, String> {
    let mut statement = conn
        .prepare("SELECT rowid, object_id, title, body, props FROM object_search_fts")
        .map_err(|error| error.to_string())?;
    let mut rows = statement.query([]).map_err(|error| error.to_string())?;
    let mut found = 0;
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        let rowid: i64 = row.get(0).map_err(|error| error.to_string())?;
        let same = |entry: &Entry| -> rusqlite::Result<bool> {
            Ok(entry.object_id == row.get::<_, String>(1)?
                && entry.title == row.get::<_, String>(2)?
                && entry.body == row.get::<_, String>(3)?
                && entry.props == row.get::<_, String>(4)?)
        };
        // A value of the wrong kind is a difference, not a failure.
        if !expected
            .get(&rowid)
            .is_some_and(|entry| same(entry).unwrap_or(false))
        {
            return Ok(false);
        }
        found += 1;
    }
    Ok(found == expected.len())
}

fn insert(conn: &Connection, row: i64, entry: &Entry) -> Result<(), String> {
    conn.prepare_cached(
        "INSERT INTO object_search_fts (rowid, object_id, title, body, props) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .and_then(|mut statement| {
        statement.execute(params![
            row,
            entry.object_id,
            entry.title,
            entry.body,
            entry.props
        ])
    })
    .map(|_| ())
    .map_err(|error| error.to_string())
}

pub fn index_object_for_search(conn: &Connection, object: &MundusCoreObject) -> Result<(), String> {
    if !object_search_fts_exists(conn)? {
        return Ok(());
    }
    remove_row(conn, &object.id)?;
    match entry_of(object) {
        Some(entry) => insert(conn, row_of(&object.id), &entry),
        None => Ok(()),
    }
}

pub fn remove_object_from_search(conn: &Connection, id: &str) -> Result<(), String> {
    if !object_search_fts_exists(conn)? {
        return Ok(());
    }
    remove_row(conn, id)
}

fn remove_row(conn: &Connection, object_id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM object_search_fts WHERE rowid = ?1",
        [row_of(object_id)],
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
