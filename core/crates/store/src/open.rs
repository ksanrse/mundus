use rusqlite::Connection;

pub fn open_db(path: &str) -> Result<Connection, String> {
    let connection = data_guard::sqlite::open(path).map_err(|error| error.to_string())?;
    connection
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(|error| error.to_string())?;
    Ok(connection)
}

pub fn check_integrity(connection: &Connection) -> Result<(), String> {
    let problems = integrity_problems(connection)?;
    match problems.first() {
        Some(first) if first != "ok" => {
            Err(format!("Mundus Core DB integrity check failed: {first}"))
        }
        _ => Ok(()),
    }
}

fn integrity_problems(connection: &Connection) -> Result<Vec<String>, String> {
    connection
        .prepare("PRAGMA integrity_check")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()
        })
        .map_err(|error| format!("integrity_check query failed: {error}"))
}

/// The search index is derived from the objects, so damage limited to it is no
/// reason to refuse the database: drop it and let the start build it again.
fn check_integrity_dropping_damaged_search(connection: &Connection) -> Result<(), String> {
    let Err(error) = check_integrity(connection) else {
        return Ok(());
    };
    let only_search = integrity_problems(connection)?
        .iter()
        .all(|problem| problem.contains("object_search_fts"));
    if !only_search {
        return Err(error);
    }
    connection
        .execute_batch("DROP TABLE object_search_fts")
        .map_err(|drop| format!("{error}; the search index cannot be dropped: {drop}"))?;
    check_integrity(connection)
}

/// Initializes the shared database schema and Store-owned prerequisites needed
/// before the canonical migration plan can read the database.
pub fn init_schema_prerequisites(connection: &Connection) -> Result<(), String> {
    check_integrity_dropping_damaged_search(connection)?;
    connection
        .pragma_update(None, "auto_vacuum", "FULL")
        .map_err(|error| error.to_string())?;
    connection
        .execute_batch(crate::schema::CREATE_TABLES)
        .map_err(|error| error.to_string())?;
    connection
        .execute_batch(crate::schema::CREATE_CRDT_TABLES)
        .map_err(|error| error.to_string())?;
    crate::schema::migrations::ensure_database_compatibility(connection)?;
    connection
        .execute_batch("SAVEPOINT mundus_core_phase2_init")
        .map_err(|error| error.to_string())?;
    let result = (|| {
        crate::type_registry::migrate_schema(connection)?;
        crate::data_platform::ensure_schema(connection)?;
        if crate::objects::ensure_object_search_fts(connection).is_ok() {
            crate::objects::refresh_object_search_index(connection)?;
        }
        Ok::<(), String>(())
    })();
    match result {
        Ok(()) => connection
            .execute_batch("RELEASE mundus_core_phase2_init")
            .map_err(|error| error.to_string()),
        Err(error) => {
            let _ = connection.execute_batch(
                "ROLLBACK TO SAVEPOINT mundus_core_phase2_init; \
                 RELEASE SAVEPOINT mundus_core_phase2_init",
            );
            Err(error)
        }
    }
}

/// Initialize the complete Mundus Core schema before the database actor becomes ready.
pub fn init_schema(connection: &Connection) -> Result<(), String> {
    init_schema_prerequisites(connection)?;
    crate::canonical_migrations::objects::ensure_object_state_schema(connection).map_err(
        |error| format!("canonical runtime schema during init_schema failed: {error:?}"),
    )?;
    crate::canonical_migrations::registry::prepare_registry_for_objects(connection).map_err(
        |error| format!("canonical version install during init_schema failed: {error:?}"),
    )?;
    // Objects written by an older Mundus still carry the shape they were
    // written with. This rewrites them onto the live version of their `core.*`
    // type, after publishing a verified copy of the database to `backups/`.
    crate::canonical_migrations::core_objects::migrate_core_objects(connection)
        .map_err(|error| format!("core object migration during init_schema failed: {error}"))?;
    // Task-merge bootstrap snapshots are immutable journal records the object
    // pass never reached; rewrite them onto the live type version the same
    // way so journal reads keep verifying.
    crate::canonical_migrations::task_merge_bootstraps::migrate_task_merge_bootstraps(connection)
        .map_err(|error| {
        format!("task merge bootstrap migration during init_schema failed: {error}")
    })?;
    Ok(())
}

pub fn backup_to_file_chunked_unpublished(
    source_path: &str,
    destination_path: &str,
    pages_per_step: i32,
    pause: std::time::Duration,
) -> Result<(), String> {
    let source = open_db(source_path)?;
    let mut destination = data_guard::sqlite::open(destination_path)
        .map_err(|error| format!("backup_to_file_chunked open dest failed: {error}"))?;
    let backup = rusqlite::backup::Backup::new(&source, &mut destination)
        .map_err(|error| format!("backup_to_file_chunked init failed: {error}"))?;
    backup
        .run_to_completion(
            pages_per_step,
            pause,
            None::<fn(rusqlite::backup::Progress)>,
        )
        .map_err(|error| format!("backup_to_file_chunked run failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{check_integrity, init_schema_prerequisites, open_db};
    use rusqlite::Connection;

    #[test]
    fn reopened_database_keeps_durable_foreign_key_settings() {
        let directory = crate::test_support::test_temp_dir().expect("temporary directory opens");
        let path = directory.path().join("ark.db");
        let path = path.to_str().expect("temporary path is UTF-8");

        for _ in 0..2 {
            let connection = open_db(path).expect("database opens");
            let journal: String = connection
                .query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .expect("journal mode reads");
            let synchronous: i64 = connection
                .query_row("PRAGMA synchronous", [], |row| row.get(0))
                .expect("synchronous mode reads");
            let foreign_keys: i64 = connection
                .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
                .expect("foreign-key mode reads");
            let busy_timeout_ms: i64 = connection
                .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                .expect("busy timeout reads");

            assert_eq!(journal, "wal");
            assert_eq!(synchronous, 2);
            assert_eq!(foreign_keys, 1);
            assert_eq!(busy_timeout_ms, 5000);
        }
    }

    #[test]
    fn integrity_check_accepts_a_valid_database() {
        let connection = Connection::open_in_memory().expect("database opens");
        check_integrity(&connection).expect("fresh database passes integrity check");
    }

    #[test]
    fn phase_two_schema_bootstrap_is_idempotent() {
        let connection = Connection::open_in_memory().expect("database opens");

        init_schema_prerequisites(&connection).expect("initial schema bootstraps");
        init_schema_prerequisites(&connection).expect("schema reopens idempotently");

        for table in [
            "object_types",
            "object_type_versions",
            "sync_profiles",
            "accepted_peer_sync_policies",
        ] {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                    [table],
                    |row| row.get(0),
                )
                .expect("schema table lookup succeeds");
            assert!(exists, "Store bootstrap creates {table}");
        }
    }

    #[test]
    fn a_stored_historical_version_row_survives_the_promotion_to_the_live_version(
    ) -> Result<(), String> {
        // A database installed before the `core.task` relation change still
        // carries a 0.1.0 definition row. Only the live version is registered
        // now, so the shipped 0.2.0 definition is what install writes; the
        // stored 0.1.0 row is history and must stay byte-identical.
        let connection = Connection::open_in_memory().map_err(|error| error.to_string())?;
        init_schema_prerequisites(&connection)?;
        let live = domain::r#type::definitions::canonical_type_registrations()?
            .into_iter()
            .find(|registration| registration.type_id == "core.task")
            .ok_or_else(|| "core.task registration is missing".to_owned())?;
        assert_eq!(live.version, "0.2.0");
        let mut historical = live.clone();
        historical.version = "0.1.0".into();
        crate::canonical_migrations::registry::install_definition(&connection, &historical)
            .map_err(|error| format!("installing the historical version failed: {error}"))?;

        let plan = crate::canonical_migrations::registry::preflight_registry(&connection)
            .map_err(|error| format!("historical registry preflight failed: {error}"))?;
        assert_eq!(
            plan.canonical_type_ids
                .iter()
                .filter(|type_id| type_id.as_str() == "core.task")
                .count(),
            1,
            "one type id, not one type id per version"
        );
        crate::canonical_migrations::registry::prepare_registry_for_objects(&connection)
            .map_err(|error| format!("registry upgrade failed: {error}"))?;

        let current: String = connection
            .query_row(
                "SELECT current_version FROM object_types WHERE id='core.task'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        assert_eq!(current, "0.2.0");
        let stored_relations: String = connection
            .query_row(
                concat!(
                    "SELECT relations_json FROM object_type_versions ",
                    "WHERE type_id='core.task' AND version='0.1.0'"
                ),
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        assert_eq!(stored_relations, historical.relations_json);
        let versions: i64 = connection
            .query_row(
                "SELECT count(*) FROM object_type_versions WHERE type_id='core.task'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?;
        assert_eq!(versions, 2);
        Ok(())
    }
}
