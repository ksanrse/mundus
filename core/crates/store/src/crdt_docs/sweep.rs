use super::CrdtStoreError;
use crdt::{CrdtTypeAdapter, DocKey};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalAbsentStatus {
    AbsentPending,
    AbsentPolicy,
    AbsentDeleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AbsenceRepresentation {
    LinksRow,
    PropsRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAbsenceMark {
    pub target_id: String,
    pub rel_type: String,
    pub status: LocalAbsentStatus,
    pub representation: AbsenceRepresentation,
}

/// D4 strict-local sweep (v10 verdict): inspects both `object_links` and
/// `props` references declared by `adapter.references()`, classifies missing or
/// deleted targets into `AbsentPending` / `AbsentPolicy` / `AbsentDeleted`, and
/// writes the derived marks ONLY into `object_local_state` (never into the CRDT
/// doc or wire). Clears marks idempotently when targets are restored.
pub fn sweep_references_in_tx(
    conn: &Connection,
    adapter: &dyn CrdtTypeAdapter,
    key: &DocKey,
    doc_bytes: &[u8],
    local_device_id: &str,
    policy_excluded_targets: &HashSet<String>,
    updated_at: &str,
) -> Result<Vec<LocalAbsenceMark>, CrdtStoreError> {
    let payload = adapter.project(doc_bytes, &key.entity_id)?;
    let mut marks = Vec::new();
    let mut seen = HashSet::new();

    for (rel_type, targets) in &payload.links {
        for target_id in targets {
            if seen.insert((
                AbsenceRepresentation::LinksRow,
                rel_type.clone(),
                target_id.clone(),
            )) {
                if let Some(status) = classify_target(conn, target_id, policy_excluded_targets)? {
                    marks.push(LocalAbsenceMark {
                        target_id: target_id.clone(),
                        rel_type: rel_type.clone(),
                        status,
                        representation: AbsenceRepresentation::LinksRow,
                    });
                }
            }
        }
    }

    let db_links = crate::objects::list_object_links_for_source(conn, &key.entity_id)
        .map_err(CrdtStoreError::Sql)?;
    for link in db_links {
        if seen.insert((
            AbsenceRepresentation::LinksRow,
            link.link_type.clone(),
            link.target_object_id.clone(),
        )) {
            if let Some(status) =
                classify_target(conn, &link.target_object_id, policy_excluded_targets)?
            {
                marks.push(LocalAbsenceMark {
                    target_id: link.target_object_id,
                    rel_type: link.link_type,
                    status,
                    representation: AbsenceRepresentation::LinksRow,
                });
            }
        }
    }

    for ref_decl in adapter.references() {
        let Some(props_path) = &ref_decl.props_path else {
            continue;
        };
        for target_id in extract_props_targets(&payload.props_json, props_path) {
            if seen.insert((
                AbsenceRepresentation::PropsRef,
                ref_decl.rel_type.clone(),
                target_id.clone(),
            )) {
                if let Some(status) = classify_target(conn, &target_id, policy_excluded_targets)? {
                    marks.push(LocalAbsenceMark {
                        target_id,
                        rel_type: ref_decl.rel_type.clone(),
                        status,
                        representation: AbsenceRepresentation::PropsRef,
                    });
                }
            }
        }
    }

    write_local_absence_marks(conn, &key.entity_id, local_device_id, &marks, updated_at)?;
    Ok(marks)
}

fn classify_target(
    conn: &Connection,
    target_id: &str,
    policy_excluded_targets: &HashSet<String>,
) -> Result<Option<LocalAbsentStatus>, CrdtStoreError> {
    if policy_excluded_targets.contains(target_id) {
        return Ok(Some(LocalAbsentStatus::AbsentPolicy));
    }
    let deleted_at: Option<Option<String>> = conn
        .query_row(
            "SELECT deleted_at FROM objects WHERE id = ?1",
            params![target_id],
            |row| row.get(0),
        )
        .optional()?;
    match deleted_at {
        None => Ok(Some(LocalAbsentStatus::AbsentPending)),
        Some(Some(_)) => Ok(Some(LocalAbsentStatus::AbsentDeleted)),
        Some(None) => Ok(None),
    }
}

fn extract_props_targets(props: &Value, path: &str) -> Vec<String> {
    let trimmed = path.strip_prefix("props.").unwrap_or(path);
    let mut cur = props;
    for segment in trimmed.split('.') {
        let Some(next) = cur.get(segment) else {
            return Vec::new();
        };
        cur = next;
    }
    match cur {
        Value::String(s) if !s.is_empty() => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn write_local_absence_marks(
    conn: &Connection,
    object_id: &str,
    local_device_id: &str,
    marks: &[LocalAbsenceMark],
    updated_at: &str,
) -> Result<(), CrdtStoreError> {
    let existing = crate::objects::get_object_local_state_json(conn, object_id, local_device_id)
        .map_err(CrdtStoreError::Sql)?;
    let mut map: Map<String, Value> = match existing {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        None => Map::new(),
    };

    if marks.is_empty() {
        if map.remove("crdt_absent_refs").is_none() {
            return Ok(());
        }
    } else {
        let encoded = serde_json::to_value(marks)
            .map_err(|e| CrdtStoreError::Codec(format!("absence marks serialize: {e}")))?;
        map.insert("crdt_absent_refs".to_string(), encoded);
    }

    let data_json = serde_json::to_string(&Value::Object(map))
        .map_err(|e| CrdtStoreError::Codec(format!("local state serialize: {e}")))?;
    crate::objects::upsert_object_local_state_json(
        conn,
        object_id,
        local_device_id,
        &data_json,
        updated_at,
    )
    .map_err(CrdtStoreError::Sql)
}
