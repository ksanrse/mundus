pub mod crdt;
pub mod migrations;
pub use crdt::CREATE_CRDT_TABLES;

/// SQL statements for creating the Mundus Core core database schema.
pub const CREATE_TABLES: &str = "
CREATE TABLE IF NOT EXISTS tracked_apps (
    id TEXT PRIMARY KEY,
    platform TEXT NOT NULL,
    exe_path TEXT NOT NULL,
    normalized_exe_path TEXT NOT NULL,
    process_name TEXT NOT NULL,
    display_name TEXT,
    publisher TEXT,
    icon_ref TEXT,
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS usage_sessions (
    id TEXT PRIMARY KEY,
    tracked_app_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    platform TEXT NOT NULL,
    started_at TEXT NOT NULL,
    ended_at TEXT,
    runtime_ms INTEGER NOT NULL DEFAULT 0,
    foreground_ms INTEGER NOT NULL DEFAULT 0,
    idle_ms INTEGER NOT NULL DEFAULT 0,
    window_title TEXT,
    process_name TEXT NOT NULL,
    exe_path TEXT NOT NULL,
    pid_start INTEGER,
    pid_end INTEGER,
    meta_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS usage_events (
    id TEXT PRIMARY KEY,
    tracked_app_id TEXT NOT NULL,
    usage_session_id TEXT,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL,
    platform TEXT NOT NULL,
    occurred_at TEXT NOT NULL,
    kind TEXT NOT NULL,
    window_title TEXT,
    process_name TEXT NOT NULL,
    exe_path TEXT NOT NULL,
    pid INTEGER,
    is_foreground INTEGER NOT NULL DEFAULT 0,
    is_idle INTEGER NOT NULL DEFAULT 0,
    meta_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS usage_days (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    day TEXT NOT NULL,
    payload_json TEXT NOT NULL DEFAULT '{\"a\":[],\"t\":[],\"s\":[]}',
    updated_at TEXT NOT NULL,
    UNIQUE(device_id, day)
);

CREATE INDEX IF NOT EXISTS idx_usage_days_day ON usage_days(day DESC);

CREATE TABLE IF NOT EXISTS usage_sync_versions (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    hlc TEXT NOT NULL,
    PRIMARY KEY(entity_type, entity_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS usage_sync_heads (
    device_id TEXT PRIMARY KEY,
    max_seq INTEGER NOT NULL
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS usage_sync_log (
    device_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    hlc TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(device_id, seq)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_usage_sync_log_entity
ON usage_sync_log(entity_type, entity_id);

CREATE TABLE IF NOT EXISTS object_types (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    schema_json TEXT NOT NULL,
    ui_schema_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    system_locked INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS objects (
    id TEXT PRIMARY KEY,
    type_id TEXT NOT NULL,
    type_version TEXT NOT NULL DEFAULT '0.0.0-legacy',
    title TEXT NOT NULL,
    content_json TEXT NOT NULL DEFAULT '{}',
    props_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT,
    FOREIGN KEY(type_id) REFERENCES object_types(id)
);

CREATE TABLE IF NOT EXISTS object_links (
    id TEXT PRIMARY KEY,
    source_object_id TEXT NOT NULL,
    target_object_id TEXT NOT NULL,
    link_type TEXT NOT NULL,
    created_at TEXT NOT NULL,
    FOREIGN KEY(source_object_id) REFERENCES objects(id) ON DELETE CASCADE,
    FOREIGN KEY(target_object_id) REFERENCES objects(id) ON DELETE CASCADE,
    UNIQUE(source_object_id, target_object_id, link_type)
);

-- Content files nothing refers to, and how long this has been watched.
CREATE TABLE IF NOT EXISTS content_file_unneeded (
    sha256 TEXT PRIMARY KEY,
    waited_ms INTEGER NOT NULL,
    seen_ms INTEGER NOT NULL,
    write_mark INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_tombstones (
    id TEXT PRIMARY KEY,
    entity_type TEXT NOT NULL,
    hlc TEXT NOT NULL,
    deleted_at TEXT NOT NULL,
    type_id TEXT
);

CREATE TABLE IF NOT EXISTS ark_operation_receipts (
    principal TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    command_type TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL,
    result_json TEXT NOT NULL,
    PRIMARY KEY(principal, operation_id)
);

CREATE TABLE IF NOT EXISTS entity_write_receipts (
    change_seq INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    representation_kind TEXT NOT NULL CHECK (representation_kind IN ('full', 'metadata')),
    source_hlc TEXT NOT NULL,
    source_origin_device_id TEXT,
    type_id TEXT,
    payload_sha256 TEXT NOT NULL,
    payload_json TEXT NOT NULL DEFAULT '',
    outcome TEXT NOT NULL CHECK (outcome IN ('applied', 'stale')),
    resulting_hlc TEXT,
    authenticated_peer_id TEXT,
    committed_at TEXT NOT NULL,
    UNIQUE(entity_kind, entity_id, representation_kind, source_hlc)
);

CREATE TABLE IF NOT EXISTS task_merge_operations (
    operation_id TEXT PRIMARY KEY,
    object_id TEXT NOT NULL,
    unit TEXT NOT NULL,
    operation_json TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_task_merge_operations_object_unit
ON task_merge_operations(object_id, unit, operation_id);
CREATE TABLE IF NOT EXISTS task_merge_bootstraps (
    bootstrap_id TEXT PRIMARY KEY,
    object_id TEXT NOT NULL UNIQUE,
    bootstrap_json TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS task_merge_journal (
    position INTEGER PRIMARY KEY AUTOINCREMENT,
    record_kind TEXT NOT NULL CHECK (record_kind IN ('bootstrap', 'operation')),
    record_id TEXT NOT NULL,
    UNIQUE(record_kind, record_id)
);
CREATE TABLE IF NOT EXISTS task_merge_resolution_guards (
    operation_id TEXT PRIMARY KEY REFERENCES task_merge_operations(operation_id),
    expected_conflict_digest TEXT NOT NULL
        CHECK (length(expected_conflict_digest) = 71
            AND substr(expected_conflict_digest, 1, 7) = 'sha256:')
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS task_merge_outbound_progress (
    peer_device_id TEXT PRIMARY KEY,
    policy_revision INTEGER NOT NULL CHECK (policy_revision >= 0),
    policy_digest TEXT NOT NULL CHECK (length(policy_digest) = 64),
    policy_active INTEGER NOT NULL CHECK (policy_active IN (0, 1)),
    acknowledged_through INTEGER NOT NULL DEFAULT 0 CHECK (acknowledged_through >= 0),
    in_flight_batch_id TEXT,
    in_flight_after INTEGER,
    in_flight_through INTEGER,
    last_acknowledged_batch_id TEXT,
    last_acknowledged_through INTEGER,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (
        (in_flight_batch_id IS NULL AND in_flight_after IS NULL AND in_flight_through IS NULL)
        OR (in_flight_batch_id IS NOT NULL AND in_flight_after IS NOT NULL
            AND in_flight_through IS NOT NULL AND in_flight_after >= 0
                AND in_flight_after = acknowledged_through
                AND in_flight_through > in_flight_after)
    ),
    CHECK (last_acknowledged_through IS NULL OR (
        last_acknowledged_through >= 0
        AND last_acknowledged_through <= acknowledged_through
    ))
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS task_merge_inbound_progress (
    peer_device_id TEXT PRIMARY KEY,
    policy_revision INTEGER NOT NULL CHECK (policy_revision >= 0),
    policy_digest TEXT NOT NULL CHECK (length(policy_digest) = 64),
    policy_active INTEGER NOT NULL CHECK (policy_active IN (0, 1)),
    received_through INTEGER NOT NULL DEFAULT 0 CHECK (received_through >= 0),
    last_batch_id TEXT,
    last_batch_after INTEGER,
    last_batch_through INTEGER,
    last_batch_digest TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (
        (last_batch_id IS NULL AND last_batch_after IS NULL AND last_batch_through IS NULL
            AND last_batch_digest IS NULL)
        OR (last_batch_id IS NOT NULL AND last_batch_after IS NOT NULL
            AND last_batch_through IS NOT NULL AND last_batch_digest IS NOT NULL
            AND length(last_batch_digest) = 64 AND last_batch_after >= 0
            AND last_batch_through > last_batch_after
            AND last_batch_through = received_through)
    )
) WITHOUT ROWID;

-- Monotonic local commit order for durable sync recovery. Rows are appended
-- in the same SQLite transaction as the object/revision change. Payloads stay
-- in the canonical tables; this is a bounded locator feed, not event sourcing.
CREATE TABLE IF NOT EXISTS ark_committed_feed (
    position INTEGER PRIMARY KEY AUTOINCREMENT,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    revision TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
    origin_device_id TEXT,
    origin_sequence INTEGER,
    committed_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE(entity_type, entity_id, revision)
);
CREATE INDEX IF NOT EXISTS idx_ark_committed_feed_entity
ON ark_committed_feed(entity_type, entity_id, position);

CREATE TABLE IF NOT EXISTS ark_committed_feed_heads (
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    PRIMARY KEY(entity_type, entity_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_ark_committed_feed_heads_position
ON ark_committed_feed_heads(position, entity_type, entity_id);
CREATE TABLE IF NOT EXISTS ark_committed_feed_meta (
    meta_key TEXT PRIMARY KEY,
    meta_value TEXT NOT NULL
) WITHOUT ROWID;

-- Per-device policy and durable delivery progress are independent of HLC and
-- origin sequence. `applied_position` can never exceed `received_position`.
CREATE TABLE IF NOT EXISTS ark_feed_outbound_progress (
    peer_device_id TEXT PRIMARY KEY,
    policy_generation INTEGER NOT NULL DEFAULT 0 CHECK (policy_generation >= 0),
    scanned_through INTEGER NOT NULL DEFAULT 0 CHECK (scanned_through >= 0),
    receipt_through INTEGER NOT NULL DEFAULT 0 CHECK (receipt_through >= 0),
    applied_through INTEGER NOT NULL DEFAULT 0 CHECK (applied_through >= 0),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (applied_through <= receipt_through),
    CHECK (receipt_through <= scanned_through)
) WITHOUT ROWID;

-- A peer's initial backfill is bounded by a durable feed watermark. The
-- cursor advances to this watermark only after the terminal SyncAck arrives.
CREATE TABLE IF NOT EXISTS ark_feed_initial_snapshot (
    peer_device_id TEXT PRIMARY KEY,
    policy_generation INTEGER NOT NULL CHECK (policy_generation >= 0),
    watermark INTEGER NOT NULL CHECK (watermark >= 0),
    complete INTEGER NOT NULL DEFAULT 0 CHECK (complete IN (0, 1)),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) WITHOUT ROWID;

-- Stable identity + digest makes retries detectable without claiming network
-- exactly-once. Unknown schemas may remain pending, but are never marked applied.
CREATE TABLE IF NOT EXISTS sync_inbox (
    peer_device_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL,
    payload_bytes INTEGER NOT NULL CHECK (payload_bytes >= 0),
    payload_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('received', 'pending', 'applied', 'rejected')),
    received_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    applied_at TEXT,
    PRIMARY KEY(peer_device_id, message_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_sync_inbox_state
ON sync_inbox(state, received_at);

CREATE INDEX IF NOT EXISTS idx_objects_type_id ON objects(type_id);
CREATE INDEX IF NOT EXISTS idx_objects_updated_at ON objects(updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_objects_deleted_at ON objects(deleted_at);
CREATE INDEX IF NOT EXISTS idx_object_links_source ON object_links(source_object_id);
CREATE INDEX IF NOT EXISTS idx_object_links_target ON object_links(target_object_id);
CREATE INDEX IF NOT EXISTS idx_sync_tombstones_hlc ON sync_tombstones(hlc);

CREATE TABLE IF NOT EXISTS integration_configurations (
    integration_id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    account_subject TEXT NOT NULL,
    public_scopes_json TEXT NOT NULL DEFAULT '[]',
    public_settings_json TEXT NOT NULL DEFAULT '{}',
    enabled INTEGER NOT NULL DEFAULT 1,
    sync_cursor TEXT,
    revision INTEGER NOT NULL DEFAULT 0,
    hlc TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_integration_configurations_provider
ON integration_configurations(provider, account_subject);

CREATE TABLE IF NOT EXISTS authorized_nodes (
    node_id TEXT PRIMARY KEY,
    key_fingerprint TEXT NOT NULL,
    signing_public_key TEXT NOT NULL,
    encryption_public_key TEXT NOT NULL,
    transport_public_key TEXT,
    grant_epoch INTEGER NOT NULL,
    status TEXT NOT NULL,
    authorized_at TEXT NOT NULL,
    revoked_at TEXT,
    revocation_epoch INTEGER,
    revision INTEGER NOT NULL DEFAULT 0,
    hlc TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_authorized_nodes_status
ON authorized_nodes(status, grant_epoch);

CREATE TABLE IF NOT EXISTS integration_node_grants (
    integration_id TEXT NOT NULL,
    node_id TEXT NOT NULL,
    node_encryption_key TEXT NOT NULL,
    grant_epoch INTEGER NOT NULL,
    status TEXT NOT NULL,
    authorized_at TEXT NOT NULL,
    revoked_at TEXT,
    revision INTEGER NOT NULL DEFAULT 0,
    hlc TEXT NOT NULL,
    PRIMARY KEY(integration_id, node_id)
);
CREATE INDEX IF NOT EXISTS idx_integration_node_grants_node
ON integration_node_grants(node_id, status, grant_epoch);

CREATE TABLE IF NOT EXISTS integration_credential_envelopes (
    envelope_id TEXT PRIMARY KEY,
    integration_id TEXT NOT NULL,
    recipient_node_id TEXT NOT NULL,
    grant_epoch INTEGER NOT NULL,
    credential_generation INTEGER NOT NULL,
    refresh_fencing_token INTEGER NOT NULL,
    key_id TEXT NOT NULL,
    algorithm TEXT NOT NULL,
    nonce TEXT NOT NULL,
    ciphertext TEXT NOT NULL,
    authenticated_metadata_json TEXT,
    issuer_node_id TEXT NOT NULL,
    issued_at TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 0,
    hlc TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_integration_envelopes_recipient
ON integration_credential_envelopes(integration_id, recipient_node_id, credential_generation);

CREATE TABLE IF NOT EXISTS integration_refresh_leases (
    integration_id TEXT PRIMARY KEY,
    credential_generation INTEGER NOT NULL,
    holder_node_id TEXT NOT NULL,
    fencing_token INTEGER NOT NULL,
    issued_at_ms INTEGER NOT NULL,
    expires_at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_integration_refresh_leases_holder
ON integration_refresh_leases(holder_node_id, expires_at_ms);

CREATE TABLE IF NOT EXISTS sync_signed_replay_reservations (
    space_id TEXT NOT NULL,
    origin_node_id TEXT NOT NULL,
    key_epoch INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    reserved_at_ms INTEGER NOT NULL,
    PRIMARY KEY(space_id, origin_node_id, key_epoch, message_id)
);

CREATE INDEX IF NOT EXISTS idx_sync_signed_replay_origin
ON sync_signed_replay_reservations(origin_node_id, key_epoch);

CREATE TABLE IF NOT EXISTS device_registry_events (
    registry_position INTEGER NOT NULL,
    actor_device_id TEXT NOT NULL,
    actor_sequence INTEGER NOT NULL CHECK(actor_sequence > 0),
    event_id TEXT NOT NULL UNIQUE,
    target_device_id TEXT NOT NULL,
    previous_event_hash TEXT,
    event_hash TEXT NOT NULL,
    event_json TEXT NOT NULL,
    UNIQUE(actor_device_id, actor_sequence)
);

CREATE INDEX IF NOT EXISTS idx_device_registry_events_target
ON device_registry_events(target_device_id, actor_device_id, actor_sequence);

CREATE TABLE IF NOT EXISTS device_registry_projection (
    device_id TEXT PRIMARY KEY,
    signing_public_key BLOB NOT NULL CHECK(length(signing_public_key) = 32),
    key_epoch INTEGER NOT NULL CHECK(key_epoch > 0),
    admission_epoch INTEGER NOT NULL CHECK(admission_epoch > 0),
    display_name TEXT,
    disabled_event_id TEXT,
    display_name_hlc TEXT,
    updated_hlc TEXT,
    updated_event_id TEXT
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS metric_days (
    id TEXT PRIMARY KEY,
    source TEXT NOT NULL,
    device_id TEXT NOT NULL DEFAULT '',
    metric TEXT NOT NULL,
    unit TEXT NOT NULL,
    day_utc TEXT NOT NULL,
    sample_count INTEGER NOT NULL DEFAULT 0,
    min_val REAL,
    max_val REAL,
    sum_val REAL,
    samples_json TEXT NOT NULL DEFAULT '[]',
    updated_at TEXT NOT NULL,
    UNIQUE(source, device_id, metric, day_utc)
);

CREATE INDEX IF NOT EXISTS idx_metric_days_lookup
ON metric_days(metric, day_utc, source, device_id);

CREATE TABLE IF NOT EXISTS source_devices (
    source TEXT NOT NULL,
    device_id TEXT NOT NULL,
    display_name TEXT NOT NULL DEFAULT '',
    vendor_model TEXT NOT NULL DEFAULT '',
    device_kind TEXT NOT NULL DEFAULT 'unknown',
    priority INTEGER NOT NULL DEFAULT 100,
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY(source, device_id)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_objects_event_time
ON objects(type_id, CASE WHEN json_valid(props_json) THEN
    COALESCE(json_extract(props_json, '$.startedAt'),
        json_extract(props_json, '$.measuredAt'), created_at)
    ELSE created_at END DESC)
WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_objects_source_device
ON objects(type_id,
    CASE WHEN json_valid(props_json) THEN json_extract(props_json, '$.source') END,
    CASE WHEN json_valid(props_json) THEN json_extract(props_json, '$.deviceId') END)
WHERE deleted_at IS NULL;
";

pub const CREATE_OBJECT_SEARCH_FTS: &str = "
CREATE VIRTUAL TABLE IF NOT EXISTS object_search_fts USING fts5(
    object_id UNINDEXED,
    title,
    body,
    props,
    tokenize = 'unicode61'
);
";
