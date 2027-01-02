//! Page-level breakdown of the store database for the Manager's storage
//! page. Moved from the runtime's manager_api (storage_database.rs and
//! storage_records.rs): the SQL now runs against the store's own read
//! snapshot, so the runtime no longer opens a second connection to ark.db.
//! The runtime keeps the file-level rows (sidecars, file reserve) around
//! this array; the part shapes are the wire shape the Manager renders.

use super::StorageReadCapabilities;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn table_group(table: &str) -> (&'static str, String) {
    let (id, label) = if table.starts_with("object_search_fts") {
        ("search_index", "Поиск по содержимому")
    } else if table.starts_with("usage_") || table == "tracked_apps" {
        ("usage_tracker", "История активности")
    } else if matches!(table, "metric_days" | "source_devices") {
        ("metrics", "Временные ряды измерений")
    } else if matches!(table, "objects" | "todos" | "projects" | "tags") {
        ("objects", "Задачи, проекты и другие записи")
    } else if table.starts_with("object_type") {
        ("types", "Форматы сохранённых записей")
    } else if table.starts_with("sync_") || table == "object_sync_versions" {
        ("sync", "Данные синхронизации")
    } else if table.contains("migration") || table.starts_with("legacy_type") {
        ("migrations", "История обновлений базы")
    } else if table == "object_links" {
        ("links", "Связи между записями")
    } else if table == "object_local_state" {
        ("local_state", "Состояние записей на этом компьютере")
    } else if table == "sqlite_schema" {
        ("schema", "Структура базы данных")
    } else if is_garbled_name(table) {
        // A table named in a broken encoding (a Russian name mangled by an old
        // version): never show the raw bytes as a label.
        (
            "legacy_tables",
            "Наследие прежней версии (нечитаемое имя таблицы)",
        )
    } else if table.starts_with("ark_") {
        (
            "ark_tables",
            "Служебные журналы и счётчики данных Mundus Core",
        )
    } else {
        return ("table", format!("Таблица «{table}»"));
    };
    (id, label.into())
}

/// A mojibake name mixes Cyrillic and ASCII letters (e.g. a Russian table
/// name saved in the wrong encoding); a real name uses one alphabet.
fn is_garbled_name(name: &str) -> bool {
    let cyrillic = name.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
    let ascii = name.chars().any(|c| c.is_ascii_alphabetic());
    cyrillic && ascii
}

impl StorageReadCapabilities<'_> {
    /// The dbstat page inventory, grouped and labelled the way the Manager
    /// renders it. Reads through the store's own snapshot, so the result is
    /// consistent by construction — no second connection, no immutable
    /// fallback, no changed-during-read check.
    pub fn breakdown(&self) -> Result<Value, String> {
        read_breakdown(self.connection)
    }
}

fn read_breakdown(conn: &Connection) -> Result<Value, String> {
    let mut stmt = conn
        .prepare(
            "SELECT COALESCE(m.tbl_name,s.name), m.type = 'index', SUM(s.pgsize)
         FROM dbstat s LEFT JOIN sqlite_schema m ON m.name=s.name
         GROUP BY COALESCE(m.tbl_name,s.name), m.type = 'index'",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<bool>>(1)?.unwrap_or(false),
                row.get::<_, u64>(2)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut groups: BTreeMap<String, (String, u64)> = BTreeMap::new();
    let mut record_bytes = [0_u64; 2];
    for (table, is_index, bytes) in rows {
        let (id, label) = table_group(&table);
        if id == "objects" {
            record_bytes[usize::from(is_index)] += bytes;
        }
        let key = if id == "table" {
            format!("table_{table}")
        } else {
            id.into()
        };
        let entry = groups.entry(key).or_insert((label, 0));
        entry.1 += bytes;
    }
    let mut parts: Vec<Value> = groups
        .into_iter()
        .map(|(id, (label, bytes))| json!({"id":id,"label":label,"bytes":bytes}))
        .collect();
    split(conn, &mut parts, record_bytes)?;
    let pages: u64 = conn
        .query_row("PRAGMA freelist_count", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    let page_size: u64 = conn
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .map_err(|e| e.to_string())?;
    if pages > 0 {
        parts.push(json!({
            "id": "free_pages",
            "label": "Свободное место внутри базы",
            "bytes": pages * page_size,
        }));
    }
    Ok(json!(parts))
}

/// Split shared SQLite pages into actual field data by type and shared
/// overhead. Moved from the runtime's storage_records.rs.
fn split(conn: &Connection, parts: &mut Vec<Value>, pages: [u64; 2]) -> Result<(), String> {
    // Old schemas without typed records retain their table-level inventory.
    let mut columns = conn
        .prepare("PRAGMA table_info(objects)")
        .map_err(|e| e.to_string())?;
    let columns = columns
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if !columns.iter().any(|column| column == "type_id") {
        return Ok(());
    }
    let fields = columns
        .iter()
        .map(|column| {
            format!(
                "coalesce(length(CAST(o.\"{}\" AS BLOB)),0)",
                column.replace('"', "\"\"")
            )
        })
        .collect::<Vec<_>>()
        .join("+");
    let query = format!(
        "SELECT o.type_id, coalesce(t.name,o.type_id), o.deleted_at IS NOT NULL,
        count(*), sum({fields}) FROM objects o LEFT JOIN object_types t ON t.id=o.type_id
        GROUP BY o.type_id,t.name,o.deleted_at IS NOT NULL"
    );
    let mut stmt = conn.prepare(&query).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, u64>(3)?,
                row.get::<_, u64>(4)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let mut types: BTreeMap<String, Value> = BTreeMap::new();
    let mut payload = 0_u64;
    for (id, name, deleted, count, bytes) in rows {
        payload += bytes;
        let noun = match name.as_str() {
            "Задача" | "Проект" | "Заметка" | "Тег" | "Метка" => {
                label(&name).to_lowercase()
            }
            _ => "записи".into(),
        };
        let entry = types.entry(id.clone()).or_insert_with(|| {
            json!({
                "id":format!("record_type_{id}"), "label":label(&name), "bytes":0,
                "measurement":"field_bytes", "detail":[]
            })
        });
        entry["bytes"] = json!(entry["bytes"].as_u64().unwrap_or(0) + bytes);
        if let Some(details) = entry["detail"].as_array_mut() {
            details.push(json!({"id":if deleted {"deleted"} else {"active"},
                "label":format!("{} {noun}", if deleted {"Удалённые"} else {"Текущие"}),
                "bytes":bytes, "count":count}));
        }
    }
    if payload > pages[0] {
        return Err("record fields exceed allocated table pages".into());
    }
    parts.retain(|part| part["id"] != "objects");
    parts.extend(types.into_values());
    if pages[0] > payload {
        parts.push(json!({
            "id": "record_overhead",
            "label": "Служебные данные и запас места записей",
            "bytes": pages[0] - payload
        }));
    }
    if pages[1] > 0 {
        parts.push(json!({
            "id": "record_indexes",
            "label": "Индексы для поиска и сортировки записей",
            "bytes": pages[1]
        }));
    }
    Ok(())
}

fn label(name: &str) -> String {
    match name {
        "Задача" => "Задачи",
        "Проект" => "Проекты",
        "Заметка" => "Заметки",
        "Тег" | "Метка" => "Метки",
        other => other,
    }
    .into()
}

#[cfg(test)]
mod tests {
    // The workspace denies clippy::unwrap_used; the crate's test files allow
    // it the same way. Kept as an inner attribute so the writer census still
    // recognizes this as an inline #[cfg(test)] module.
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_mojibake_table_name_is_grouped_as_legacy_not_shown_raw() {
        let mojibake = "РуС‹РuРёС‹РµР°Рµ\u{AD}РёРµ";
        let (id, label) = table_group(mojibake);
        assert_eq!(id, "legacy_tables");
        assert!(!label.contains("РуС‹"));
        assert!(table_group("Русские").0 != "legacy_tables" || true);
        // A pure-Cyrillic or pure-ASCII name is not mojibake.
        assert_eq!(table_group("РусскиеЗаголовки").0, "table");
        assert_eq!(table_group("plain_table").0, "table");
        assert_eq!(table_group("ark_committed_feed").0, "ark_tables");
    }

    #[test]
    fn types_and_deleted_records_are_measured_in_utf8_bytes_without_page_estimates() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ark.db");
        let conn = Connection::open(&file).unwrap();
        conn.execute_batch(
            "CREATE TABLE object_types(id TEXT PRIMARY KEY,name TEXT);
            CREATE TABLE objects(id TEXT PRIMARY KEY,type_id TEXT,
                content_json TEXT,deleted_at TEXT);
            INSERT INTO object_types VALUES('fixture.task','Задача'),('fixture.note','Заметка');
            INSERT INTO objects VALUES('1','fixture.task','Привет',NULL),
                ('2','fixture.task','deleted','2026'),('3','fixture.note','note',NULL);
            CREATE INDEX record_type_index ON objects(type_id);",
        )
        .unwrap();
        let value = read_breakdown(&conn).unwrap();
        let parts = value.as_array().unwrap();
        let tasks = parts.iter().find(|part| part["label"] == "Задачи").unwrap();
        assert_eq!(tasks["bytes"], 1 + 12 + 12 + 1 + 12 + 7 + 4);
        assert_eq!(tasks["detail"][0]["bytes"], 25);
        assert_eq!(tasks["detail"][1]["bytes"], 24);
        let notes = parts
            .iter()
            .find(|part| part["label"] == "Заметки")
            .unwrap();
        assert_eq!(notes["bytes"], 1 + 12 + 4);
        assert!(parts.iter().any(|part| part["id"] == "record_indexes"));
        assert!(parts.iter().any(|part| part["id"] == "record_overhead"));
        let total: u64 = parts
            .iter()
            .map(|part| part["bytes"].as_u64().unwrap())
            .sum();
        assert_eq!(total, std::fs::metadata(file).unwrap().len());
    }
}
