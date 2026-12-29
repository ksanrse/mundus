//! Which files objects refer to, and who may be given them.

use std::collections::{BTreeSet, HashSet};

use domain::selective_sync::filter_entities_for_profile;
use domain::types::SyncEntity;
use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::ContentHash;

/// How object content names a file.
pub const REFERENCE_PREFIX: &str = "mundus://image/";
/// The object that describes a file does not by itself make the file needed.
const DESCRIPTION_TYPE: &str = "core.image";

/// Every file that some object still holding its content refers to.
pub fn referenced_files(conn: &Connection) -> Result<BTreeSet<ContentHash>, String> {
    let mut statement = conn
        .prepare(
            "SELECT content_json, props_json FROM objects WHERE type_id != ?1 \
             AND (instr(content_json, ?2) > 0 OR instr(props_json, ?2) > 0)",
        )
        .map_err(|error| error.to_string())?;
    let mut rows = statement
        .query([DESCRIPTION_TYPE, REFERENCE_PREFIX])
        .map_err(|error| error.to_string())?;
    let mut found = BTreeSet::new();
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        for column in 0..2 {
            let text: String = row.get(column).map_err(|error| error.to_string())?;
            found.extend(references_in(&text));
        }
    }
    Ok(found)
}

fn references_in(text: &str) -> impl Iterator<Item = ContentHash> + '_ {
    text.split(REFERENCE_PREFIX).skip(1).filter_map(|rest| {
        let end = rest
            .find(|next: char| !next.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        ContentHash::parse(&rest[..end])
    })
}

/// A peer gets a file only through an object it is sent: the reference must
/// survive the peer's accepted sync policy, as the object itself would.
pub fn peer_may_receive(
    conn: &Connection,
    peer_device_id: &str,
    hash: &ContentHash,
) -> Result<bool, String> {
    let reference = format!("{REFERENCE_PREFIX}{hash}");
    let mut statement = conn
        .prepare(
            "SELECT id FROM objects WHERE type_id != ?1 \
             AND (instr(content_json, ?2) > 0 OR instr(props_json, ?2) > 0)",
        )
        .map_err(|error| error.to_string())?;
    let holders = statement
        .query_map([DESCRIPTION_TYPE, &reference], |row| row.get(0))
        .and_then(Iterator::collect::<Result<Vec<String>, _>>)
        .map_err(|error| error.to_string())?;
    let policy = crate::data_platform::load_accepted_peer_sync_policy(conn, peer_device_id)?
        .filter(|policy| policy.active);
    let Some(policy) = policy else {
        return Ok(!holders.is_empty());
    };
    let profile = policy.selective_profile();
    for id in holders {
        let visible = filter_entities_for_profile(&profile, &with_linking_objects(conn, &id)?);
        let carries_reference = visible.iter().any(|entity| {
            entity.entity_type == "object"
                && entity.id == id
                && Value::Object(entity.data.clone())
                    .to_string()
                    .contains(&reference)
        });
        if carries_reference {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The object and the objects that link to it, directly or not: a policy may
/// select an object through such a link.
fn with_linking_objects(conn: &Connection, id: &str) -> Result<Vec<SyncEntity>, String> {
    let mut entities = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = vec![id.to_owned()];
    while let Some(id) = pending.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(object) = crate::objects::get_object(conn, &id)? else {
            continue;
        };
        let data = match serde_json::to_value(object).map_err(|error| error.to_string())? {
            Value::Object(mut data) => {
                data.remove("id");
                data
            }
            _ => Map::new(),
        };
        entities.push(entity("object", &id, data));
        let mut statement = conn
            .prepare("SELECT id, source_object_id FROM object_links WHERE target_object_id = ?1")
            .map_err(|error| error.to_string())?;
        let links = statement
            .query_map([&id], |row| Ok((row.get(0)?, row.get(1)?)))
            .and_then(Iterator::collect::<Result<Vec<(String, String)>, _>>)
            .map_err(|error| error.to_string())?;
        for (link_id, source) in links {
            let mut data = Map::new();
            data.insert("sourceObjectId".into(), json!(source));
            data.insert("targetObjectId".into(), json!(id));
            entities.push(entity("object_link", &link_id, data));
            pending.push(source);
        }
    }
    Ok(entities)
}

fn entity(entity_type: &str, id: &str, data: Map<String, Value>) -> SyncEntity {
    SyncEntity {
        entity_type: entity_type.to_owned(),
        id: id.to_owned(),
        data,
        hlc: String::new(),
        deleted: None,
        origin_device_id: None,
        origin_seq: None,
    }
}
