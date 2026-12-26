pub mod doc_io;
pub mod enroll;
pub mod inbound;
pub mod outbound;
pub mod progress;
pub mod quarantine;
mod sequenced;
pub mod sweep;

#[cfg(all(test, feature = "test-support"))]
mod tests;
#[cfg(all(test, feature = "test-support"))]
mod tests_phase2;
#[cfg(all(test, feature = "test-support"))]
mod tests_phase3;
#[cfg(all(test, feature = "test-support"))]
mod tests_td11_15;
#[cfg(all(test, feature = "test-support"))]
mod tests_td16_19;

use crdt::{ContractError, DocKey, SyncFamily};
use domain::sync_contracts::wire::AmChangeChunk;
use serde::{Deserialize, Serialize};

pub use doc_io::{
    decode_heads_b64, encode_heads_b64, list_docs, load_doc, save_doc_in_tx, StoredCrdtDoc,
};
pub use enroll::{apply_crdt_mutation_in_tx, enroll_object_in_tx};
pub use inbound::{apply_inbound_am_changes_in_tx, InboundApplyOutcome};
pub use outbound::{prepare_outbound_batches, OutboundBatch};
pub use progress::{
    advance_confirmed_heads_in_tx, confirmed_heads, reconcile_peer_heads_in_tx,
    record_inbound_in_tx,
};
pub use quarantine::{
    quarantine_in_tx, register_builtin_adapters_in_tx, register_type_adapter_in_tx,
    register_usage_adapters_in_tx, resolve_runtime_adapter,
};
pub use sweep::{
    sweep_references_in_tx, AbsenceRepresentation, LocalAbsenceMark, LocalAbsentStatus,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CrdtStoreError {
    #[error("sqlite error: {0}")]
    Sql(String),
    #[error("contract error: {0}")]
    Contract(#[from] ContractError),
    #[error("actor identity mismatch for {doc_id}: expected {expected}, found {found}")]
    ActorMismatch {
        doc_id: String,
        expected: String,
        found: String,
    },
    #[error("stale conflict digest for {resolution_id}: expected {expected}, found {found}")]
    StaleConflictDigest {
        resolution_id: String,
        expected: String,
        found: String,
    },
    #[error("crdt document not found: {0}")]
    DocNotFound(String),
    #[error("object not found: {0}")]
    ObjectNotFound(String),
    #[error("object {0} is already managed by task_merge")]
    TaskMergeActive(String),
    #[error("invalid base64url or automerge payload: {0}")]
    Codec(String),
}

impl From<rusqlite::Error> for CrdtStoreError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sql(value.to_string())
    }
}

pub fn family_as_str(family: SyncFamily) -> &'static str {
    match family {
        SyncFamily::Object => "object",
        SyncFamily::Sequenced => "sequenced",
        SyncFamily::TaskMerge => "task_merge",
        SyncFamily::Connector => "connector",
        SyncFamily::Legacy => "legacy",
    }
}

pub fn parse_family(raw: &str) -> Result<SyncFamily, CrdtStoreError> {
    match raw {
        "object" => Ok(SyncFamily::Object),
        "sequenced" => Ok(SyncFamily::Sequenced),
        "task_merge" => Ok(SyncFamily::TaskMerge),
        "connector" => Ok(SyncFamily::Connector),
        "legacy" => Ok(SyncFamily::Legacy),
        other => Err(CrdtStoreError::Codec(format!(
            "unknown sync family: {other}"
        ))),
    }
}

pub fn doc_key_to_wire(key: &DocKey) -> domain::sync_contracts::wire::AmDocKey {
    domain::sync_contracts::wire::AmDocKey {
        family: family_as_str(key.family).to_string(),
        entity_type: key.entity_type.clone(),
        entity_id: key.entity_id.clone(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkedFrame {
    pub doc_key: domain::sync_contracts::wire::AmDocKey,
    pub base_heads: Vec<String>,
    pub through_heads: Vec<String>,
    pub changes: Vec<String>,
    pub digest: String,
    pub is_last: bool,
    pub chunk: Option<AmChangeChunk>,
}
