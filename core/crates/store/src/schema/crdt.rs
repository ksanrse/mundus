/// Additive SQLite tables for Phase 1 Automerge CRDT persistence and delivery progress.
pub const CREATE_CRDT_TABLES: &str = "
CREATE TABLE IF NOT EXISTS crdt_docs (
    family TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    actor_hex TEXT NOT NULL,
    doc_bytes BLOB NOT NULL,
    heads_json TEXT NOT NULL,
    type_version TEXT NOT NULL,
    schema_hash TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (family, entity_type, entity_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS crdt_outbound_progress (
    peer_device_id TEXT NOT NULL,
    family TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    confirmed_heads_json TEXT NOT NULL,
    last_ack_digest TEXT,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (peer_device_id, family, entity_type, entity_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS crdt_inbound_progress (
    peer_device_id TEXT NOT NULL,
    family TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    received_heads_json TEXT NOT NULL,
    last_batch_digest TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (peer_device_id, family, entity_type, entity_id)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS crdt_inbound_chunks (
    peer_device_id TEXT NOT NULL,
    family TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    change_digest TEXT NOT NULL,
    chunk_index INTEGER NOT NULL CHECK (chunk_index >= 0),
    total_chunks INTEGER NOT NULL CHECK (total_chunks > 0),
    chunk_b64 TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (peer_device_id, family, entity_type, entity_id, change_digest, chunk_index)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS crdt_resolution_guards (
    resolution_id TEXT PRIMARY KEY,
    family TEXT NOT NULL,
    entity_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    expected_conflict_digest TEXT NOT NULL
        CHECK (length(expected_conflict_digest) = 71
            AND substr(expected_conflict_digest, 1, 7) = 'sha256:'),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS crdt_type_adapters (
    type_id TEXT NOT NULL,
    type_version TEXT NOT NULL,
    schema_hash TEXT NOT NULL,
    adapter_version INTEGER NOT NULL,
    family TEXT NOT NULL CHECK (
        family IN ('object', 'sequenced', 'task_merge', 'connector', 'legacy')
    ),
    declared_json TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('planned', 'active', 'retired')),
    PRIMARY KEY (type_id, type_version, schema_hash, adapter_version)
) WITHOUT ROWID;
";
