use std::collections::HashMap;

use chrono::Utc;
use domain::metrics::{validate_source_device_upsert, SourceDevice, SourceDeviceUpsert};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

fn map_device_row(row: &Row<'_>) -> rusqlite::Result<SourceDevice> {
    Ok(SourceDevice {
        source: row.get(0)?,
        device_id: row.get(1)?,
        display_name: row.get(2)?,
        vendor_model: row.get(3)?,
        device_kind: row.get(4)?,
        priority: row.get(5)?,
        first_seen_at: row.get(6)?,
        last_seen_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

/// Auto-register a `(source, device_id)` or advance its `last_seen_at` timestamp.
pub fn touch_source_device(
    tx: &Transaction<'_>,
    source: &str,
    device_id: &str,
    now: &str,
) -> Result<(), String> {
    tx.execute(
        "INSERT INTO source_devices
            (source, device_id, display_name, vendor_model, device_kind, priority,
             first_seen_at, last_seen_at, updated_at)
         VALUES (?1, ?2, '', '', 'unknown', 100, ?3, ?3, ?3)
         ON CONFLICT(source, device_id) DO UPDATE SET
            last_seen_at = MAX(source_devices.last_seen_at, excluded.last_seen_at)",
        params![source, device_id, now],
    )
    .map_err(|error| error.to_string())?;
    Ok(())
}

/// Create or patch metadata for a `(source, device_id)` row.
pub fn upsert_source_device(
    tx: &Transaction<'_>,
    input: &SourceDeviceUpsert,
) -> Result<SourceDevice, String> {
    validate_source_device_upsert(input)?;
    let now = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let existing: Option<SourceDevice> = tx
        .query_row(
            "SELECT source, device_id, display_name, vendor_model, device_kind, priority,
                    first_seen_at, last_seen_at, updated_at
             FROM source_devices WHERE source = ?1 AND device_id = ?2",
            params![input.source, input.device_id],
            map_device_row,
        )
        .optional()
        .map_err(|error| error.to_string())?;

    let (display_name, vendor_model, device_kind, priority, first_seen_at, last_seen_at) =
        match existing {
            Some(prev) => {
                let display_name = if input.preserve_user_fields && !prev.display_name.is_empty() {
                    prev.display_name
                } else {
                    input.display_name.clone().unwrap_or(prev.display_name)
                };
                let vendor_model = match input.vendor_model.as_deref() {
                    Some(m) if !m.is_empty() => m.to_owned(),
                    Some(m) if !input.preserve_user_fields => m.to_owned(),
                    _ => prev.vendor_model,
                };
                let device_kind = if input.preserve_user_fields && prev.device_kind != "unknown" {
                    prev.device_kind
                } else {
                    input.device_kind.clone().unwrap_or(prev.device_kind)
                };
                let priority = if input.preserve_user_fields {
                    prev.priority
                } else {
                    input.priority.unwrap_or(prev.priority)
                };
                (
                    display_name,
                    vendor_model,
                    device_kind,
                    priority,
                    prev.first_seen_at,
                    prev.last_seen_at,
                )
            }
            None => (
                input.display_name.clone().unwrap_or_default(),
                input.vendor_model.clone().unwrap_or_default(),
                input
                    .device_kind
                    .clone()
                    .unwrap_or_else(|| "unknown".to_string()),
                input.priority.unwrap_or(100),
                now.clone(),
                now.clone(),
            ),
        };

    tx.execute(
        "INSERT INTO source_devices
            (source, device_id, display_name, vendor_model, device_kind, priority,
             first_seen_at, last_seen_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(source, device_id) DO UPDATE SET
            display_name = excluded.display_name,
            vendor_model = excluded.vendor_model,
            device_kind = excluded.device_kind,
            priority = excluded.priority,
            updated_at = excluded.updated_at",
        params![
            input.source,
            input.device_id,
            display_name,
            vendor_model,
            device_kind,
            priority,
            first_seen_at,
            last_seen_at,
            now,
        ],
    )
    .map_err(|error| error.to_string())?;

    Ok(SourceDevice {
        source: input.source.clone(),
        device_id: input.device_id.clone(),
        display_name,
        vendor_model,
        device_kind,
        priority,
        first_seen_at,
        last_seen_at,
        updated_at: now,
    })
}

/// List registered source devices ordered by priority ascending.
pub fn list_source_devices(
    conn: &Connection,
    source: Option<&str>,
) -> Result<Vec<SourceDevice>, String> {
    let (sql, values): (&str, Vec<rusqlite::types::Value>) = if let Some(source) = source {
        (
            "SELECT source, device_id, display_name, vendor_model, device_kind, priority,
                    first_seen_at, last_seen_at, updated_at
             FROM source_devices
             WHERE source = ?1
             ORDER BY priority ASC, source ASC, device_id ASC",
            vec![source.to_string().into()],
        )
    } else {
        (
            "SELECT source, device_id, display_name, vendor_model, device_kind, priority,
                    first_seen_at, last_seen_at, updated_at
             FROM source_devices
             ORDER BY priority ASC, source ASC, device_id ASC",
            Vec::new(),
        )
    };
    let mut stmt = conn.prepare(sql).map_err(|error| error.to_string())?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), map_device_row)
        .map_err(|error| error.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    Ok(rows)
}

/// Load `(source, device_id) -> priority` lookup map for query deduplication.
pub fn load_device_priorities(conn: &Connection) -> Result<HashMap<(String, String), i32>, String> {
    let mut stmt = conn
        .prepare("SELECT source, device_id, priority FROM source_devices")
        .map_err(|error| error.to_string())?;
    let mut out = HashMap::new();
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i32>(2)?,
            ))
        })
        .map_err(|error| error.to_string())?;
    for row in rows {
        let (source, device_id, priority) = row.map_err(|error| error.to_string())?;
        out.insert((source, device_id), priority);
    }
    Ok(out)
}
