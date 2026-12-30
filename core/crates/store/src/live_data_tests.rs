//! Every way this crate reaches a database refuses a fenced folder. A temp
//! folder stands in for the live one.

#![allow(clippy::unwrap_used)]

use crate::read_snapshot::SqliteReader;
use crate::snapshot::recover_interrupted_restore;

#[test]
fn a_fenced_database_is_neither_opened_read_nor_recovered() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("ark.db");
    let database = database.to_str().unwrap();
    drop(crate::open::open_db(database).unwrap());
    let _live = data_guard::also_refuse(temp.path());
    for error in [
        crate::open::open_db(database).map(drop).unwrap_err(),
        SqliteReader::open_read_only(database)
            .map(drop)
            .map_err(|error| error.to_string())
            .unwrap_err(),
        recover_interrupted_restore(database).unwrap_err(),
    ] {
        assert!(error.contains("Неофициальная сборка"), "{error}");
    }
}
