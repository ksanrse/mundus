use domain::task_merge::TaskMergeConflictRead;
use domain::task_merge::TaskMergeJournalPage;
use domain::task_merge::{TaskMergeBootstrap, TaskMergeOperation};
use domain::task_merge_sync::TaskMergeJournalEntry;
use domain::task_merge_sync::TaskMergeJournalRecord;
use rusqlite::Connection;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

mod append;
mod append_local;
mod bootstrap;
mod history;
mod inbound;
mod local_apply;
mod local_commit;
mod local_mutation;
mod outbound;
mod progress;
mod projection;

pub use crate::task_mutation::SqliteTaskMutationSession;
pub use append::{
    check_operation, persist_operation, PreparedTaskMergeOperation, TaskMergeOperationCheck,
    TaskMergeOperationOrigin,
};
pub(crate) use append_local::append_local_operation;
pub use append_local::TaskMergeAppendError;
pub use bootstrap::{
    apply_inbound_bootstrap, check_bootstrap, has_bootstrap, load_bootstrap, persist_bootstrap,
    PreparedTaskMergeBootstrap, TaskMergeBootstrapCheck,
};
pub use history::{read_conflict_set, task_causal_dependencies_pending};
pub(crate) use inbound::apply_inbound_task_merge_batch;
pub use inbound::TaskMergeInboundError;
pub use inbound::{
    load_inbound_progress, record_inbound_batch, update_inbound_policy_identity,
    TaskMergeInboundBatchReceipt, TaskMergeInboundProgress,
};
pub use local_apply::{
    apply_local_mutation, TaskMergeLocalBootstrapPlan, TaskMergeLocalLinkRevision,
    TaskMergeLocalMutationPlan, TaskMergeLocalMutationResult, TaskMergeLocalOperation,
};
pub(crate) use local_commit::{commit_local_task_delete, commit_local_task_upsert};
pub use local_mutation::{
    load_local_mutation_state, task_snapshot_token, TaskMergeLocalMutationState,
};
pub use outbound::TaskMergeOutboundError;
pub(crate) use outbound::{
    acknowledge_task_merge_outbound_batch, prepare_task_merge_outbound_batch,
};
pub use progress::{
    acknowledge_outbound_batch, claim_outbound_batch, create_outbound_progress,
    load_outbound_progress, task_merge_watermark, update_outbound_policy_identity,
    TaskMergeAcknowledgedBatch, TaskMergeInFlightBatch, TaskMergeOutboundProgress,
};
pub use projection::{materialize_task_if_ready, TaskMergeProjectionOutcome};

const MAX_TASK_MERGE_PAGE_SIZE: usize = domain::task_merge_sync::MAX_TASK_MERGE_PAGE_SIZE;

#[derive(Debug)]
pub enum TaskMergeStoreError {
    Invalid(String),
    Storage(String),
    OperationIdCollision,
}

impl std::fmt::Display for TaskMergeStoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(error) | Self::Storage(error) => formatter.write_str(error),
            Self::OperationIdCollision => formatter.write_str("task_merge_operation_id_collision"),
        }
    }
}

impl std::error::Error for TaskMergeStoreError {}

pub fn read_journal_page(
    connection: &Connection,
    after_position: i64,
    through_position: i64,
    limit: usize,
) -> Result<TaskMergeJournalPage, TaskMergeStoreError> {
    if after_position < 0 || through_position < after_position {
        return Err(TaskMergeStoreError::Invalid(
            "task_merge_invalid_cursor".into(),
        ));
    }
    if limit == 0 || limit > MAX_TASK_MERGE_PAGE_SIZE {
        return Err(TaskMergeStoreError::Invalid(
            "task_merge_page_limit_exceeded".into(),
        ));
    }

    let watermark: i64 = connection
        .query_row(
            "SELECT COALESCE(MAX(position), 0) FROM task_merge_journal",
            [],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if through_position > watermark {
        return Err(TaskMergeStoreError::Invalid(
            "task_merge_watermark_from_future".into(),
        ));
    }

    let mut statement = connection
        .prepare(
            "SELECT position, record_kind, record_id FROM task_merge_journal
             WHERE position > ?1 AND position <= ?2
             ORDER BY position LIMIT ?3",
        )
        .map_err(storage_error)?;
    let rows = statement
        .query_map(
            rusqlite::params![after_position, through_position, limit as i64],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .map_err(storage_error)?;
    // Each entry is read on its own: one unreadable record (a corrupt digest,
    // a snapshot whose type version no engine accepts) is skipped and logged
    // instead of failing the whole page, so a single bad bootstrap cannot
    // block every other entry behind it. The wire format tolerates the
    // resulting position gaps (see validate_batch on the inbound side).
    let mut entries = Vec::new();
    let mut skipped = 0usize;
    for row in rows {
        let (position, record_kind, record_id) = row.map_err(storage_error)?;
        let record = match record_kind.as_str() {
            "operation" => read_operation(connection, &record_id),
            "bootstrap" => read_bootstrap(connection, &record_id),
            _ => Err(TaskMergeStoreError::Invalid(
                "task_merge_journal_record_kind_invalid".into(),
            )),
        };
        match record {
            Ok(record) => entries.push(TaskMergeJournalEntry { position, record }),
            Err(error) => {
                skipped += 1;
                eprintln!(
                    "[task_merge] skipping unreadable journal entry position={position} \\
                     kind={record_kind} id={record_id}: {error}"
                );
            }
        }
    }
    if entries.is_empty() && skipped > 0 {
        return Err(TaskMergeStoreError::Invalid(format!(
            "task_merge_journal_page_unreadable: {skipped} entries skipped"
        )));
    }
    Ok(TaskMergeJournalPage {
        through_position,
        entries,
    })
}

pub fn canonical_operation(
    mut operation: TaskMergeOperation,
) -> Result<(TaskMergeOperation, String, String), TaskMergeStoreError> {
    domain::task_merge::validate_operation(&operation)
        .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?;
    operation.parents.sort();
    operation.observed_heads.sort();
    let value = canonical_value(
        &serde_json::to_value(&operation)
            .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?,
    );
    let json = serde_json::to_string(&value)
        .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?;
    let hash = format!("{:x}", Sha256::digest(json.as_bytes()));
    Ok((operation, json, hash))
}

pub fn canonical_bootstrap(
    bootstrap: TaskMergeBootstrap,
) -> Result<(TaskMergeBootstrap, String, String), TaskMergeStoreError> {
    bootstrap
        .baseline_operations()
        .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?;
    let value = canonical_value(
        &serde_json::to_value(&bootstrap)
            .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?,
    );
    let json = serde_json::to_string(&value)
        .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?;
    let digest = format!("{:x}", Sha256::digest(json.as_bytes()));
    Ok((bootstrap, json, digest))
}

pub fn verify_bootstrap_payload(
    bootstrap: TaskMergeBootstrap,
    expected_json: &str,
    expected_digest: &str,
) -> Result<TaskMergeBootstrap, TaskMergeStoreError> {
    let (bootstrap, json, digest) = canonical_bootstrap(bootstrap)?;
    if json != expected_json || digest != expected_digest {
        return Err(TaskMergeStoreError::Invalid(
            "task_merge_bootstrap_payload_mismatch".into(),
        ));
    }
    Ok(bootstrap)
}

fn read_operation(
    connection: &Connection,
    stored_id: &str,
) -> Result<TaskMergeJournalRecord, TaskMergeStoreError> {
    let (json, stored_hash, expected_conflict_digest) = connection
        .query_row(
            "SELECT operation.operation_json, operation.payload_sha256,
                    guard.expected_conflict_digest
             FROM task_merge_operations AS operation
             LEFT JOIN task_merge_resolution_guards AS guard
                 ON guard.operation_id = operation.operation_id
             WHERE operation.operation_id = ?1",
            [stored_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .map_err(storage_error)?;
    let operation = serde_json::from_str::<TaskMergeOperation>(&json)
        .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?;
    let (operation, canonical_json, payload_hash) = canonical_operation(operation)?;
    if operation.id.as_str() != stored_id || canonical_json != json || payload_hash != stored_hash {
        return Err(TaskMergeStoreError::Invalid(
            "task_merge_journal_payload_mismatch".into(),
        ));
    }
    Ok(TaskMergeJournalRecord::Operation {
        operation,
        expected_conflict_digest,
    })
}

fn read_bootstrap(
    connection: &Connection,
    stored_id: &str,
) -> Result<TaskMergeJournalRecord, TaskMergeStoreError> {
    let (json, stored_hash) = connection
        .query_row(
            "SELECT bootstrap_json, payload_sha256 FROM task_merge_bootstraps
             WHERE bootstrap_id = ?1",
            [stored_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .map_err(storage_error)?;
    let bootstrap = serde_json::from_str(&json)
        .map_err(|error| TaskMergeStoreError::Invalid(error.to_string()))?;
    let bootstrap = verify_bootstrap_payload(bootstrap, &json, &stored_hash)?;
    if bootstrap.id.as_str() != stored_id {
        return Err(TaskMergeStoreError::Invalid(
            "task_merge_journal_payload_mismatch".into(),
        ));
    }
    Ok(TaskMergeJournalRecord::Bootstrap(bootstrap))
}

fn canonical_value(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let sorted = object
                .iter()
                .map(|(key, value)| (key.clone(), canonical_value(value)))
                .collect::<BTreeMap<_, _>>();
            Value::Object(sorted.into_iter().collect::<Map<_, _>>())
        }
        Value::Array(values) => Value::Array(values.iter().map(canonical_value).collect()),
        other => other.clone(),
    }
}

pub(super) fn storage_error(error: impl std::fmt::Display) -> TaskMergeStoreError {
    TaskMergeStoreError::Storage(error.to_string())
}

#[cfg(test)]
#[path = "task_merge/tests.rs"]
mod tests;
