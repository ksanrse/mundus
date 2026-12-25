//! Additive Mundus Core-owned state for external mappings and device-local sync policy.
use rusqlite::{params, Connection, OptionalExtension};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncProfileWriteError {
    Operation(String),
    SavepointRelease(String),
    SavepointCleanup { operation: String, cleanup: String },
}

impl From<String> for SyncProfileWriteError {
    fn from(message: String) -> Self {
        Self::Operation(message)
    }
}

impl From<&str> for SyncProfileWriteError {
    fn from(message: &str) -> Self {
        Self::Operation(message.to_owned())
    }
}

impl fmt::Display for SyncProfileWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Operation(message) => formatter.write_str(message),
            Self::SavepointRelease(cleanup) => {
                write!(
                    formatter,
                    "sync profile savepoint release failed: {cleanup}"
                )
            }
            Self::SavepointCleanup { operation, cleanup } => write!(
                formatter,
                "{operation}; sync profile savepoint rollback failed: {cleanup}"
            ),
        }
    }
}

impl std::error::Error for SyncProfileWriteError {}

pub use domain::selective_sync::{
    filter_digest, filter_entities_for_profile, validate_filter_json, FilterV1,
    SelectiveSyncProfile, SelectiveSyncRule, SyncMode,
};

pub fn ensure_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sync_profiles (
           profile_id TEXT PRIMARY KEY CHECK(length(CAST(profile_id AS BLOB)) BETWEEN 1 AND \
           128),
           device_id TEXT NOT NULL CHECK(length(CAST(device_id AS BLOB)) BETWEEN 1 AND 128),
           name TEXT NOT NULL CHECK(length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
           active INTEGER NOT NULL DEFAULT 0 CHECK(active IN (0,1)),
           revision INTEGER NOT NULL CHECK(revision >= 1),
           UNIQUE(device_id,name), UNIQUE(device_id,revision)
         );
         CREATE UNIQUE INDEX IF NOT EXISTS sync_profiles_one_default ON \
         sync_profiles(device_id) WHERE active = 1;
         CREATE TABLE IF NOT EXISTS sync_profile_rules (
           profile_id TEXT NOT NULL REFERENCES sync_profiles(profile_id) ON DELETE CASCADE,
           resource_kind TEXT NOT NULL CHECK(resource_kind IN ('type','dataset','blob')),
           resource_id TEXT NOT NULL CHECK(length(CAST(resource_id AS BLOB)) BETWEEN 1 AND 128),
           mode TEXT NOT NULL CHECK(mode IN ('full','metadata','none')),
           filter_json TEXT NOT NULL DEFAULT '{}' CHECK(length(CAST(filter_json AS BLOB)) <= \
           131072),
           PRIMARY KEY(profile_id,resource_kind,resource_id)
         );
         CREATE TABLE IF NOT EXISTS accepted_peer_sync_policies (
           peer_device_id TEXT PRIMARY KEY CHECK(length(CAST(peer_device_id AS BLOB)) \
           BETWEEN 1 AND 128),
           revision INTEGER NOT NULL CHECK(revision >= 1),
           digest TEXT NOT NULL CHECK(length(digest) = 64),
           active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1)),
           rules_json TEXT NOT NULL CHECK(length(CAST(rules_json AS BLOB)) <= 131072)
         );",
    )
    .map_err(|e| e.to_string())?;
    let has_active: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('accepted_peer_sync_policies') \
             WHERE name='active')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !has_active {
        conn.execute_batch(
            "ALTER TABLE accepted_peer_sync_policies ADD COLUMN active INTEGER NOT NULL \
             DEFAULT 1 CHECK(active IN (0,1));",
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub use domain::sync_policy::{
    default_sync_policy_identity, digest_sync_policy, AcceptedPeerSyncPolicy, SyncProfile,
    SyncProfileRule,
};

#[path = "accepted_peer_policy.rs"]
mod accepted_peer_policy;
pub use accepted_peer_policy::{accept_peer_sync_policy, load_accepted_peer_sync_policy};

pub fn upsert_sync_profile(
    conn: &Connection,
    local_device_id: &str,
    profile_id: &str,
    name: &str,
    active: bool,
    expected_revision: Option<i64>,
    rules: &[SyncProfileRule],
) -> Result<SyncProfile, SyncProfileWriteError> {
    if local_device_id.is_empty() || profile_id.is_empty() || name.is_empty() {
        return Err("invalid sync profile identity".into());
    }
    if rules.len() > 256 {
        return Err("too many sync profile rules".into());
    }
    let current: Option<(String, i64)> = conn
        .query_row(
            "SELECT device_id, revision FROM sync_profiles WHERE profile_id=?1",
            [profile_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let latest_device_revision: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(revision), 0) FROM sync_profiles WHERE device_id=?1",
            [local_device_id],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    let revision = match current {
        Some((owner, _)) if owner != local_device_id => return Err("PROFILE_OWNER_DENIED".into()),
        Some((_, current_revision)) => {
            if expected_revision != Some(current_revision) {
                return Err("PROFILE_REVISION_STALE".into());
            }
            latest_device_revision
                .checked_add(1)
                .ok_or_else(|| "profile revision overflow".to_string())?
        }
        None => {
            let expected_device_revision =
                (latest_device_revision > 0).then_some(latest_device_revision);
            if expected_revision != expected_device_revision {
                return Err("PROFILE_REVISION_STALE".into());
            }
            latest_device_revision
                .checked_add(1)
                .ok_or_else(|| "profile revision overflow".to_string())?
        }
    };
    for rule in rules {
        if !matches!(rule.resource_kind.as_str(), "type" | "dataset" | "blob")
            || rule.resource_id.is_empty()
        {
            return Err("invalid sync profile rule".into());
        }
        if !matches!(
            rule.mode,
            SyncMode::Full | SyncMode::Metadata | SyncMode::None
        ) {
            return Err("invalid sync profile mode".into());
        }
    }
    conn.execute_batch("SAVEPOINT sync_profile_upsert")
        .map_err(|e| e.to_string())?;
    let result = (|| {
        if active {
            conn.execute(
                "UPDATE sync_profiles SET active=0 WHERE device_id=?1 AND profile_id<>?2",
                params![local_device_id, profile_id],
            )
            .map_err(|e| e.to_string())?;
        }
        conn.execute(
            "INSERT INTO sync_profiles(profile_id,device_id,revision,name,active) \
             VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(profile_id) DO UPDATE SET revision=excluded.revision,\
             name=excluded.name,active=excluded.active",
            params![profile_id, local_device_id, revision, name, active as i64],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM sync_profile_rules WHERE profile_id=?1",
            [profile_id],
        )
        .map_err(|e| e.to_string())?;
        for rule in rules {
            conn.execute(
                concat!(
                    "INSERT INTO sync_profile_rules(profile_id,resource_kind,resource_id,mode,",
                    "filter_json) VALUES(?1,?2,?3,?4,?5)"
                ),
                params![
                    profile_id,
                    rule.resource_kind,
                    rule.resource_id,
                    sync_mode_name(rule.mode),
                    rule.filter.canonical_json()
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        load_sync_profile(conn, local_device_id, profile_id)
    })();
    match result {
        Ok(profile) => {
            conn.execute_batch("RELEASE sync_profile_upsert")
                .map_err(|error| SyncProfileWriteError::SavepointRelease(error.to_string()))?;
            Ok(profile)
        }
        Err(error) => {
            if let Err(cleanup) =
                conn.execute_batch("ROLLBACK TO sync_profile_upsert; RELEASE sync_profile_upsert")
            {
                return Err(SyncProfileWriteError::SavepointCleanup {
                    operation: error.to_string(),
                    cleanup: cleanup.to_string(),
                });
            }
            Err(error.into())
        }
    }
}

pub fn load_sync_profile(
    conn: &Connection,
    local_device_id: &str,
    profile_id: &str,
) -> Result<SyncProfile, String> {
    let (device_id, revision, name, active): (String, i64, String, i64) = conn
        .query_row(
            "SELECT device_id,revision,name,active FROM sync_profiles WHERE profile_id=?1",
            [profile_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(|e| e.to_string())?;
    if device_id != local_device_id {
        return Err("PROFILE_OWNER_DENIED".into());
    }
    let mut statement = conn
        .prepare(concat!(
            "SELECT resource_kind,resource_id,mode,filter_json FROM sync_profile_rules ",
            "WHERE profile_id=?1 ORDER BY resource_kind,resource_id"
        ))
        .map_err(|e| e.to_string())?;
    let stored_rules = statement
        .query_map([profile_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                parse_sync_mode(&row.get::<_, String>(2)?)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, rusqlite::Error>>()
        .map_err(|e| e.to_string())?;
    let rules = stored_rules
        .into_iter()
        .map(|(resource_kind, resource_id, mode, filter_json)| {
            Ok(SyncProfileRule {
                resource_kind,
                resource_id,
                mode,
                filter: FilterV1::parse(&filter_json)
                    .map_err(|error| format!("invalid stored filter: {error}"))?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(SyncProfile {
        profile_id: profile_id.into(),
        device_id,
        revision,
        name,
        active: active != 0,
        rules,
    })
}

pub fn load_active_sync_profile(
    conn: &Connection,
    local_device_id: &str,
) -> Result<Option<SyncProfile>, String> {
    if local_device_id.is_empty() {
        return Err("invalid sync profile identity".into());
    }
    let profile_id = conn
        .query_row(
            "SELECT profile_id FROM sync_profiles WHERE device_id=?1 AND active=1",
            [local_device_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    profile_id
        .map(|profile_id| load_sync_profile(conn, local_device_id, &profile_id))
        .transpose()
}

pub fn load_latest_sync_profile(
    conn: &Connection,
    local_device_id: &str,
) -> Result<Option<SyncProfile>, String> {
    if local_device_id.is_empty() {
        return Err("invalid sync profile identity".into());
    }
    let profile_id = conn
        .query_row(
            "SELECT profile_id FROM sync_profiles WHERE device_id=?1 ORDER BY revision DESC \
             LIMIT 1",
            [local_device_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    profile_id
        .map(|profile_id| load_sync_profile(conn, local_device_id, &profile_id))
        .transpose()
}

pub fn load_sync_profile_for_sync(
    conn: &Connection,
    local_device_id: &str,
) -> Result<Option<SyncProfile>, String> {
    if let Some(active) = load_active_sync_profile(conn, local_device_id)? {
        return Ok(Some(active));
    }
    load_latest_sync_profile(conn, local_device_id)
}

fn sync_mode_name(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Full => "full",
        SyncMode::Metadata => "metadata",
        SyncMode::None => "none",
    }
}

fn parse_sync_mode(mode: &str) -> rusqlite::Result<SyncMode> {
    match mode {
        "full" => Ok(SyncMode::Full),
        "metadata" => Ok(SyncMode::Metadata),
        "none" => Ok(SyncMode::None),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

#[cfg(test)]
mod sync_profile_write_tests {
    use super::*;
    use domain::selective_sync::{FilterV1, SyncMode};

    fn rule(resource_id: &str) -> SyncProfileRule {
        SyncProfileRule {
            resource_kind: "type".into(),
            resource_id: resource_id.into(),
            mode: SyncMode::Full,
            filter: FilterV1::match_all(),
        }
    }

    #[test]
    fn late_rule_write_failure_rolls_back_profile_and_active_selection() {
        let connection = Connection::open_in_memory().expect("open in-memory SQLite database");
        crate::open::init_schema(&connection).expect("initialize schema");
        upsert_sync_profile(
            &connection,
            "device",
            "existing",
            "Existing",
            true,
            None,
            &[rule("kept")],
        )
        .expect("create initial profile");
        connection
            .execute_batch(concat!(
                "CREATE TRIGGER reject_sync_profile_rule BEFORE INSERT ON ",
                "sync_profile_rules WHEN NEW.resource_id = 'rejected' ",
                "BEGIN SELECT RAISE(ABORT, 'injected failure'); END;"
            ))
            .expect("install rule rejection trigger");

        let error = upsert_sync_profile(
            &connection,
            "device",
            "replacement",
            "Replacement",
            true,
            Some(1),
            &[rule("rejected")],
        )
        .expect_err("the trigger rejects the rule insert");
        assert!(matches!(error, SyncProfileWriteError::Operation(_)));

        let active = load_active_sync_profile(&connection, "device")
            .expect("load active profile")
            .expect("initial profile remains active");
        assert_eq!(active.profile_id, "existing");
        assert_eq!(active.rules, [rule("kept")]);
        assert_eq!(
            load_sync_profile(&connection, "device", "replacement"),
            Err("Query returned no rows".into())
        );
    }
}
