use domain::object_read::ObjectsListParams;
use domain::types::{MundusCoreObject, MundusCoreObjectSummary};
use rusqlite::{params_from_iter, Connection};

use super::{map_object_row, map_object_summary_row, type_id_in_clause};

pub const MAX_OBJECT_LIST_LIMIT: u32 = 1_000;

/// Must stay byte-identical to `idx_objects_event_time` in `schema.rs` and `migrations.rs`.
const EVENT_TIME_EXPR: &str =
    "CASE WHEN json_valid(props_json) THEN COALESCE(json_extract(props_json, '$.startedAt'), json_extract(props_json, '$.measuredAt'), created_at) ELSE created_at END";

fn page_clause(limit: Option<u32>, offset: Option<u64>) -> Result<String, String> {
    match (limit, offset) {
        (Some(0), _) => Err("objects.list limit must be in 1..=1000".into()),
        (Some(l), _) if l > MAX_OBJECT_LIST_LIMIT => Err(format!(
            "objects.list limit must be in 1..={MAX_OBJECT_LIST_LIMIT}"
        )),
        (Some(l), Some(o)) => Ok(format!(" LIMIT {l} OFFSET {o}")),
        (Some(l), None) => Ok(format!(" LIMIT {l}")),
        (None, Some(o)) if o > 0 => Ok(format!(" LIMIT -1 OFFSET {o}")),
        (None, _) => Ok(String::new()),
    }
}

pub fn list_objects_paged(
    conn: &Connection,
    limit: Option<u32>,
    offset: Option<u64>,
) -> Result<Vec<MundusCoreObject>, String> {
    let sql = format!(
        "SELECT id, type_id, type_version, title, content_json, props_json, created_at,
         updated_at, deleted_at FROM objects ORDER BY updated_at DESC, created_at DESC{}",
        page_clause(limit, offset)?
    );
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([], map_object_row)
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn list_object_summaries_paged(
    conn: &Connection,
    limit: Option<u32>,
    offset: Option<u64>,
) -> Result<Vec<MundusCoreObjectSummary>, String> {
    let sql = format!(
        "SELECT id, type_id, type_version, title, props_json, created_at, updated_at,
         deleted_at FROM objects ORDER BY updated_at DESC, created_at DESC{}",
        page_clause(limit, offset)?
    );
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map([], map_object_summary_row)
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn list_objects_by_type_paged(
    conn: &Connection,
    type_id: &str,
    limit: Option<u32>,
    offset: Option<u64>,
) -> Result<Vec<MundusCoreObject>, String> {
    let type_ids = crate::type_registry::stored_type_ids_for_query(conn, type_id)?;
    let sql = format!(
        "SELECT id, type_id, type_version, title, content_json, props_json, created_at, updated_at,
         deleted_at FROM objects WHERE {} ORDER BY updated_at DESC, created_at DESC{}",
        type_id_in_clause(&type_ids),
        page_clause(limit, offset)?
    );
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(type_ids.iter()), map_object_row)
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

pub fn list_object_summaries_by_type_paged(
    conn: &Connection,
    type_id: &str,
    limit: Option<u32>,
    offset: Option<u64>,
) -> Result<Vec<MundusCoreObjectSummary>, String> {
    let type_ids = crate::type_registry::stored_type_ids_for_query(conn, type_id)?;
    let sql = format!(
        "SELECT id, type_id, type_version, title, props_json, created_at, updated_at, deleted_at
         FROM objects WHERE {} ORDER BY updated_at DESC, created_at DESC{}",
        type_id_in_clause(&type_ids),
        page_clause(limit, offset)?
    );
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(type_ids.iter()), map_object_summary_row)
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

fn build_filtered_sql(
    conn: &Connection,
    select_cols: &str,
    params: &ObjectsListParams,
) -> Result<(String, Vec<rusqlite::types::Value>), String> {
    if let (Some(from), Some(to)) = (params.from.as_deref(), params.to.as_deref()) {
        if from.trim().is_empty() || to.trim().is_empty() {
            return Err("objects.list from/to must be non-empty timestamps".into());
        }
        if from >= to {
            return Err("objects.list requires from < to".into());
        }
    } else if params.from.as_deref().is_some_and(|s| s.trim().is_empty())
        || params.to.as_deref().is_some_and(|s| s.trim().is_empty())
    {
        return Err("objects.list from/to must be non-empty timestamps".into());
    }

    let order_clause = match params.sort_by.as_deref() {
        Some("occurredAtAsc") => format!("ORDER BY {EVENT_TIME_EXPR} ASC, id ASC"),
        Some("occurredAt") => format!("ORDER BY {EVENT_TIME_EXPR} DESC, id DESC"),
        None if params.from.is_some() || params.to.is_some() => {
            format!("ORDER BY {EVENT_TIME_EXPR} DESC, id DESC")
        }
        Some("updatedAt") | None => "ORDER BY updated_at DESC, created_at DESC".to_string(),
        Some(other) => {
            return Err(format!(
                "objects.list unsupported sortBy {other:?}; expected updatedAt, occurredAt, or occurredAtAsc"
            ));
        }
    };

    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<rusqlite::types::Value> = Vec::new();

    if params.include_deleted != Some(true) {
        clauses.push("deleted_at IS NULL".to_string());
    }
    if let Some(type_id) = params.type_id.as_deref() {
        let type_ids = crate::type_registry::stored_type_ids_for_query(conn, type_id)?;
        if type_ids.len() == 1 {
            values.push(type_ids[0].clone().into());
            clauses.push(format!("type_id = ?{}", values.len()));
        } else {
            let start = values.len() + 1;
            let placeholders = (0..type_ids.len())
                .map(|idx| format!("?{}", start + idx))
                .collect::<Vec<_>>()
                .join(", ");
            for id in type_ids {
                values.push(id.into());
            }
            clauses.push(format!("type_id IN ({placeholders})"));
        }
    }
    if let Some(from) = params.from.as_deref() {
        values.push(from.to_string().into());
        clauses.push(format!("{EVENT_TIME_EXPR} >= ?{}", values.len()));
    }
    if let Some(to) = params.to.as_deref() {
        values.push(to.to_string().into());
        clauses.push(format!("{EVENT_TIME_EXPR} < ?{}", values.len()));
    }
    if let Some(source) = params.source.as_deref() {
        values.push(source.to_string().into());
        clauses.push(format!(
            "CASE WHEN json_valid(props_json) THEN json_extract(props_json, '$.source') END = ?{}",
            values.len()
        ));
    }
    if let Some(device_id) = params.device_id.as_deref() {
        values.push(device_id.to_string().into());
        clauses.push(format!(
            "CASE WHEN json_valid(props_json) THEN json_extract(props_json, '$.deviceId') END = ?{}",
            values.len()
        ));
    }
    if let Some(activity) = params.activity.as_deref() {
        values.push(activity.to_string().into());
        clauses.push(format!(
            "CASE WHEN json_valid(props_json) THEN json_extract(props_json, '$.activity') END = ?{}",
            values.len()
        ));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT {select_cols} FROM objects{where_sql} {order_clause}{}",
        page_clause(params.limit, params.offset)?
    );
    Ok((sql, values))
}

/// Query full objects using structured event-time, source, device, and activity filters.
pub fn list_objects_filtered(
    conn: &Connection,
    params: &ObjectsListParams,
) -> Result<Vec<MundusCoreObject>, String> {
    let (sql, values) = build_filtered_sql(
        conn,
        "id, type_id, type_version, title, content_json, props_json, created_at, updated_at, deleted_at",
        params,
    )?;
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(values), map_object_row)
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

/// Query object summaries using structured event-time, source, device, and activity filters.
pub fn list_object_summaries_filtered(
    conn: &Connection,
    params: &ObjectsListParams,
) -> Result<Vec<MundusCoreObjectSummary>, String> {
    let (sql, values) = build_filtered_sql(
        conn,
        "id, type_id, type_version, title, props_json, created_at, updated_at, deleted_at",
        params,
    )?;
    let mut stmt = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(params_from_iter(values), map_object_summary_row)
        .map_err(|error| error.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn setup() -> Connection {
        let conn = Connection::open_in_memory().expect("open");
        conn.execute_batch(crate::schema::CREATE_TABLES)
            .expect("schema");
        crate::type_registry::migrate_schema(&conn).expect("types");
        conn.execute(
            "INSERT INTO object_types (id,name,schema_json,ui_schema_json,created_at,updated_at)
             VALUES ('note','Note','{}','{}','2026-01-01','2026-01-01'),
                    ('core.workout','Workout','{}','{}','2026-01-01','2026-01-01')",
            [],
        )
        .expect("types");
        conn
    }

    #[test]
    fn paged_queries_slice_and_reject_invalid_limits() {
        let conn = setup();
        for i in 1..=3 {
            conn.execute(
                "INSERT INTO objects
                 (id,type_id,type_version,title,content_json,props_json,created_at,updated_at,deleted_at)
                 VALUES (?1,'note','1.0.0',?1,'{}','{}',?2,?2,NULL)",
                rusqlite::params![format!("n{i}"), format!("2026-01-0{i}")],
            )
            .expect("row");
        }
        let page = list_objects_by_type_paged(&conn, "note", Some(1), Some(1)).expect("page");
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, "n2");
        assert!(list_objects_paged(&conn, Some(0), None).is_err());
        assert!(list_objects_paged(&conn, Some(1_001), None).is_err());
    }

    #[test]
    fn structured_filters_sort_by_event_time_and_use_expression_index() {
        let conn = setup();
        let rows = [
            (
                "w-old-imported-late",
                "2026-12-20T00:00:00.000Z",
                json!({"activity":"run","startedAt":"2021-05-01T07:00:00.000Z","source":"garmin","deviceId":"g1"}),
                None,
            ),
            (
                "w-recent",
                "2026-12-01T00:00:00.000Z",
                json!({"activity":"run","startedAt":"2026-12-01T07:00:00.000Z","source":"huawei-health","deviceId":"h1"}),
                None,
            ),
            (
                "w-walk",
                "2026-12-05T00:00:00.000Z",
                json!({"activity":"walk","startedAt":"2026-12-05T07:00:00.000Z","source":"huawei-health","deviceId":"h1"}),
                None,
            ),
            (
                "w-deleted",
                "2026-12-10T00:00:00.000Z",
                json!({"activity":"run","startedAt":"2026-12-10T07:00:00.000Z","source":"huawei-health","deviceId":"h1"}),
                Some("2026-12-11T00:00:00.000Z"),
            ),
        ];
        for (id, updated, props, deleted) in rows {
            conn.execute(
                "INSERT INTO objects
                 (id,type_id,type_version,title,content_json,props_json,created_at,updated_at,deleted_at)
                 VALUES (?1,'core.workout','0.2.0',?1,'{}',?2,?3,?3,?4)",
                rusqlite::params![id, props.to_string(), updated, deleted],
            )
            .expect("insert");
        }

        let desc = list_objects_filtered(
            &conn,
            &ObjectsListParams {
                type_id: Some("core.workout".into()),
                activity: Some("run".into()),
                sort_by: Some("occurredAt".into()),
                ..Default::default()
            },
        )
        .expect("desc");
        assert_eq!(
            desc.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ["w-recent", "w-old-imported-late"]
        );

        let asc = list_objects_filtered(
            &conn,
            &ObjectsListParams {
                type_id: Some("core.workout".into()),
                from: Some("2021-01-01T00:00:00.000Z".into()),
                to: Some("2026-12-06T00:00:00.000Z".into()),
                source: Some("huawei-health".into()),
                device_id: Some("h1".into()),
                sort_by: Some("occurredAtAsc".into()),
                ..Default::default()
            },
        )
        .expect("asc");
        assert_eq!(
            asc.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
            ["w-recent", "w-walk"]
        );

        let (sql, values) = build_filtered_sql(
            &conn,
            "id",
            &ObjectsListParams {
                type_id: Some("core.workout".into()),
                from: Some("2025-01-01T00:00:00.000Z".into()),
                to: Some("2027-01-01T00:00:00.000Z".into()),
                sort_by: Some("occurredAt".into()),
                ..Default::default()
            },
        )
        .expect("plan sql");
        let plan: String = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("explain")
            .query_map(params_from_iter(values), |row| row.get::<_, String>(3))
            .expect("rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect")
            .join(" | ");
        assert!(
            plan.contains("idx_objects_event_time"),
            "expected idx_objects_event_time in query plan, got: {plan}"
        );
    }
}
