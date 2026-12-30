//! Which files objects refer to, and who may be given them.

use std::collections::{BTreeSet, HashSet};
use std::time::Instant;

use domain::selective_sync::filter_entities_for_profile;
use domain::sync_policy::AcceptedPeerSyncPolicy;
use domain::sync_storage::{ContentFileCursor, ContentFileGrant, CONTENT_FILE_GRANT_TTL};
use domain::types::SyncEntity;
use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Map, Value};

use super::ContentHash;

/// How object content names a file.
pub const REFERENCE_PREFIX: &str = "mundus://image/";
/// The object that describes a file does not by itself make the file needed.
const DESCRIPTION_TYPE: &str = "core.image";

/// Objects named by the feed or the task merge journal after two positions.
/// Every object write reaches one of them, whatever path delivered it.
const CHANGED_SINCE: &str = " AND id IN (\
    SELECT entity_id FROM ark_committed_feed_heads \
    WHERE entity_type = 'object' AND position > ?3 \
    UNION SELECT o.object_id FROM task_merge_journal j \
    JOIN task_merge_operations o ON o.operation_id = j.record_id \
    WHERE j.record_kind = 'operation' AND j.position > ?4 \
    UNION SELECT b.object_id FROM task_merge_journal j \
    JOIN task_merge_bootstraps b ON b.bootstrap_id = j.record_id \
    WHERE j.record_kind = 'bootstrap' AND j.position > ?4)";

/// The files referred to by objects still holding their content. With a cursor
/// only objects changed after it are read. Returns the cursor to continue from
/// and whether every object was read.
pub fn referenced_files(
    conn: &Connection,
    since: Option<ContentFileCursor>,
) -> Result<(BTreeSet<ContentHash>, ContentFileCursor, bool), String> {
    let now = ContentFileCursor {
        feed: crate::committed_feed::watermark(conn)?,
        task_journal: conn
            .query_row(
                "SELECT COALESCE(MAX(position), 0) FROM task_merge_journal",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())?,
    };
    // A position behind the cursor means the database was replaced.
    let since = since.filter(|old| old.feed <= now.feed && old.task_journal <= now.task_journal);
    if since == Some(now) {
        return Ok((BTreeSet::new(), now, false));
    }
    let mut sql = "SELECT content_json, props_json FROM objects WHERE type_id != ?1 \
                   AND (instr(content_json, ?2) > 0 OR instr(props_json, ?2) > 0)"
        .to_owned();
    let mut values = vec![
        SqlValue::from(DESCRIPTION_TYPE.to_owned()),
        SqlValue::from(REFERENCE_PREFIX.to_owned()),
    ];
    if let Some(old) = since {
        sql.push_str(CHANGED_SINCE);
        values.extend([old.feed.into(), old.task_journal.into()]);
    }
    let mut statement = conn.prepare(&sql).map_err(|error| error.to_string())?;
    let mut rows = statement
        .query(params_from_iter(values))
        .map_err(|error| error.to_string())?;
    let mut found = BTreeSet::new();
    while let Some(row) = rows.next().map_err(|error| error.to_string())? {
        for column in 0..2 {
            let text: String = row.get(column).map_err(|error| error.to_string())?;
            found.extend(references_in(&text, REFERENCE_PREFIX));
        }
    }
    Ok((found, now, since.is_none()))
}

pub(super) fn references_in<'a>(
    text: &'a str,
    prefix: &'a str,
) -> impl Iterator<Item = ContentHash> + 'a {
    text.split(prefix).skip(1).filter_map(|rest| {
        let end = rest
            .find(|next: char| !next.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        ContentHash::parse(&rest[..end])
    })
}

/// A peer gets a file only through an object it is sent: the reference must
/// survive the peer's accepted sync policy, as the object itself would. An
/// earlier grant stands for `CONTENT_FILE_GRANT_TTL` while the policy is the
/// same.
pub fn peer_grant(
    conn: &Connection,
    peer_device_id: &str,
    hash: &ContentHash,
    previous: Option<ContentFileGrant>,
    now: Instant,
) -> Result<Option<ContentFileGrant>, String> {
    let policy = crate::data_platform::load_accepted_peer_sync_policy(conn, peer_device_id)?
        .filter(|policy| policy.active);
    let grant = ContentFileGrant {
        peer_device_id: peer_device_id.to_owned(),
        sha256: hash.to_string(),
        policy: policy
            .as_ref()
            .map(|policy| (policy.revision, policy.digest.clone())),
        checked_at: now,
    };
    let standing = previous.filter(|old| {
        old.peer_device_id == grant.peer_device_id
            && old.sha256 == grant.sha256
            && old.policy == grant.policy
            && now.saturating_duration_since(old.checked_at) < CONTENT_FILE_GRANT_TTL
    });
    if standing.is_some() {
        return Ok(standing);
    }
    Ok(may_receive(conn, policy, hash)?.then_some(grant))
}

fn may_receive(
    conn: &Connection,
    policy: Option<AcceptedPeerSyncPolicy>,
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
