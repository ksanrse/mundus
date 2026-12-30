use domain::hlc::HLC;
use domain::sync_storage::merge_version_vector_entries;
use domain::types::VersionVector;
use rusqlite::{params, Connection, OptionalExtension};

pub const DEVICE_REGISTRY_LOCAL_DEVICE_ID_KEY: &str = "device_registry.local_device_id";

/// Revisions received one entity at a time and not yet folded into the version
/// vector. Rewriting the whole vector for each entity is too slow for a first
/// sync, so each one gets a row of its own in the entity's transaction.
const REVISION_PREFIX: &str = "lan_sync.revision.";
/// The first key after every `REVISION_PREFIX` key.
const REVISION_END: &str = "lan_sync.revision/";

/// Reads a value. The version vector includes the revisions not yet folded in.
pub fn get_sync_kv(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    if key != crate::VERSION_VECTOR_KEY {
        return read_value(conn, key);
    }
    let (stored, pending) = read_vector_rows(conn)?;
    if pending.is_empty() {
        return Ok(stored);
    }
    merged_vector(stored.as_deref(), &pending).map(Some)
}

/// Writes a value. Writing the version vector folds the pending revisions in.
pub fn set_sync_kv(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    if key != crate::VERSION_VECTOR_KEY {
        return write_value(conn, key, value);
    }
    let (_, pending) = read_vector_rows(conn)?;
    if pending.is_empty() {
        return write_value(conn, key, value);
    }
    write_value(conn, key, &merged_vector(Some(value), &pending)?)?;
    for (entity_id, hlc) in pending {
        conn.execute(
            "DELETE FROM sync_kv WHERE key = ?1 AND value = ?2",
            params![format!("{REVISION_PREFIX}{entity_id}"), hlc],
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Adds one entity revision to the version vector without rewriting it. An
/// older revision never replaces a newer one.
pub fn record_sync_revision(conn: &Connection, entity_id: &str, hlc: &str) -> Result<(), String> {
    let key = format!("{REVISION_PREFIX}{entity_id}");
    if read_value(conn, &key)?.is_some_and(|current| !HLC::is_newer(hlc, &current)) {
        return Ok(());
    }
    write_value(conn, &key, hlc)
}

/// The stored vector and the pending rows, read by one statement so that a
/// concurrent fold cannot fall between them.
fn read_vector_rows(conn: &Connection) -> Result<(Option<String>, VersionVector), String> {
    let mut statement = conn
        .prepare_cached(
            "SELECT key, value FROM sync_kv
             WHERE key = ?1 OR (key >= ?2 AND key < ?3)",
        )
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map(
            params![crate::VERSION_VECTOR_KEY, REVISION_PREFIX, REVISION_END],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .map_err(|error| error.to_string())?;
    let mut stored = None;
    let mut pending = VersionVector::new();
    for row in rows {
        let (key, value) = row.map_err(|error| error.to_string())?;
        match key.strip_prefix(REVISION_PREFIX) {
            Some(entity_id) => {
                pending.insert(entity_id.to_owned(), value);
            }
            None => stored = Some(value),
        }
    }
    Ok((stored, pending))
}

fn merged_vector(stored: Option<&str>, pending: &VersionVector) -> Result<String, String> {
    let mut vector: VersionVector = match stored.filter(|raw| !raw.trim().is_empty()) {
        Some(raw) => serde_json::from_str(raw).map_err(|error| error.to_string())?,
        None => VersionVector::default(),
    };
    merge_version_vector_entries(&mut vector, pending);
    serde_json::to_string(&vector).map_err(|error| error.to_string())
}

fn read_value(conn: &Connection, key: &str) -> Result<Option<String>, String> {
    conn.query_row(
        "SELECT value FROM sync_kv WHERE key = ?1",
        params![key],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(|error| error.to_string())
}

fn write_value(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT INTO sync_kv (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

/// Insert a value only when the key is absent and return the persisted value.
/// This keeps generated identities stable when multiple callers race.
pub fn get_or_insert_sync_kv(
    conn: &Connection,
    key: &str,
    candidate: &str,
) -> Result<String, String> {
    conn.execute(
        "INSERT INTO sync_kv (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING",
        params![key, candidate],
    )
    .map_err(|error| error.to_string())?;
    get_sync_kv(conn, key)?.ok_or_else(|| "sync key-value insert was not persisted".to_string())
}

#[cfg(test)]
mod tests {
    use super::{get_or_insert_sync_kv, get_sync_kv, record_sync_revision, set_sync_kv};
    use rusqlite::Connection;

    #[test]
    fn reads_and_replaces_persisted_values() {
        let connection = Connection::open_in_memory().expect("database opens");
        connection
            .execute_batch("CREATE TABLE sync_kv (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .expect("key-value schema initializes");

        assert_eq!(
            get_sync_kv(&connection, "peer").expect("missing key reads as absent"),
            None
        );
        set_sync_kv(&connection, "peer", "first").expect("first value writes");
        set_sync_kv(&connection, "peer", "second").expect("second value replaces first");

        assert_eq!(
            get_sync_kv(&connection, "peer")
                .expect("persisted value reads")
                .as_deref(),
            Some("second")
        );
    }

    #[test]
    fn get_or_insert_preserves_the_first_persisted_value() {
        let connection = Connection::open_in_memory().expect("database opens");
        connection
            .execute_batch("CREATE TABLE sync_kv (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .expect("key-value schema initializes");

        assert_eq!(
            get_or_insert_sync_kv(&connection, "identity", "first").expect("candidate persists"),
            "first"
        );
        assert_eq!(
            get_or_insert_sync_kv(&connection, "identity", "second").expect("existing value wins"),
            "first"
        );
    }

    #[test]
    fn a_pending_revision_is_read_as_part_of_the_vector_and_folded_on_write() {
        let connection = Connection::open_in_memory().expect("memory database");
        connection
            .execute_batch("CREATE TABLE sync_kv (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .expect("schema");
        let older = "2026-09-08T00:00:00.000Z:000001:a";
        let newer = "2026-09-08T00:00:00.000Z:000002:a";
        record_sync_revision(&connection, "link", newer).expect("records");
        record_sync_revision(&connection, "link", older).expect("keeps the newer");
        let read = || get_sync_kv(&connection, crate::VERSION_VECTOR_KEY).expect("reads");
        let expected = format!(r#"{{"link":"{newer}"}}"#);
        assert_eq!(read(), Some(expected.clone()));

        set_sync_kv(&connection, crate::VERSION_VECTOR_KEY, "{}").expect("folds");

        assert_eq!(read(), Some(expected));
        let rows: i64 = connection
            .query_row("SELECT COUNT(*) FROM sync_kv", [], |row| row.get(0))
            .expect("counts");
        assert_eq!(rows, 1);
    }
}
