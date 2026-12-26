//! Batch object upsert: every envelope of `objects.upsert.batch` applied in
//! one caller-owned transaction, all-or-nothing.
//!
//! Each envelope goes through the very same `apply_local_object_upsert_in`
//! the single `objects.upsert` uses, so validation, sync-version bump and
//! tombstone/feed writes are identical per object; the only difference is
//! that the transaction boundary sits around the whole batch instead of one
//! object. Any failing envelope aborts the batch — the transaction owner
//! rolls everything back, so nothing from the call persists — and the error
//! names the envelope index and object id so the caller can point at the
//! exact row of its import file.

use std::fmt;

use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::object_mutation::{LocalObjectUpsert, ObjectUpsertError, ObjectUpsertOutcome};

/// One envelope of the batch: the single-upsert write plus its optional
/// idempotency key, so a replayed envelope answers its stored receipt
/// instead of writing again.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalObjectUpsertBatchItem {
    pub write: LocalObjectUpsert,
    pub operation_id: Option<String>,
}

/// The whole `objects.upsert.batch` command: envelopes apply in order,
/// so a repeated object id inside one batch lands sequentially and the
/// last envelope wins.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalObjectUpsertBatch {
    pub items: Vec<LocalObjectUpsertBatchItem>,
}

/// The envelope that failed, named by position and object id.
#[derive(Debug)]
pub struct ObjectUpsertBatchError {
    pub index: usize,
    pub object_id: String,
    pub source: ObjectUpsertError,
}

impl fmt::Display for ObjectUpsertBatchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "objects.upsert.batch envelope {} (object {:?}): {}",
            self.index, self.object_id, self.source
        )
    }
}

impl std::error::Error for ObjectUpsertBatchError {}

/// Apply every envelope in order inside the caller's transaction. Any
/// failure aborts the batch: the transaction owner rolls everything back,
/// so nothing from this call persists.
pub fn apply_local_object_upsert_batch_in(
    transaction: &Transaction<'_>,
    batch: LocalObjectUpsertBatch,
    principal: &str,
) -> Result<Vec<ObjectUpsertOutcome>, ObjectUpsertBatchError> {
    let mut outcomes = Vec::with_capacity(batch.items.len());
    for (index, item) in batch.items.into_iter().enumerate() {
        let object_id = item.write.object.id.clone();
        let outcome = crate::object_write::apply_local_object_upsert_in(
            transaction,
            item.write,
            principal,
            item.operation_id.as_deref(),
        )
        .map_err(|source| ObjectUpsertBatchError {
            index,
            object_id,
            source,
        })?;
        outcomes.push(outcome);
    }
    Ok(outcomes)
}

/// Execute one batch of object upserts in one Store-owned transaction.
pub fn apply_local_object_upsert_batch(
    connection: &mut Connection,
    batch: LocalObjectUpsertBatch,
    principal: &str,
) -> Result<Vec<ObjectUpsertOutcome>, crate::writer::TransactionFailure<ObjectUpsertBatchError>> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|error| {
            crate::writer::TransactionFailure::Begin(crate::writer::store_error_from_sqlite(error))
        })?;
    let outcomes = apply_local_object_upsert_batch_in(&transaction, batch, principal)
        .map_err(crate::writer::TransactionFailure::Operation)?;
    transaction.commit().map_err(|error| {
        crate::writer::TransactionFailure::Commit(crate::writer::store_error_from_sqlite(error))
    })?;
    Ok(outcomes)
}

#[cfg(test)]
mod tests {
    use super::{LocalObjectUpsertBatch, LocalObjectUpsertBatchItem, ObjectUpsertBatchError};
    use crate::object_mutation::{LocalObjectUpsert, ObjectUpsertError};

    fn item(id: &str) -> LocalObjectUpsertBatchItem {
        LocalObjectUpsertBatchItem {
            write: LocalObjectUpsert {
                object: domain::types::MundusCoreObjectWrite {
                    id: id.into(),
                    type_id: "core.note".into(),
                    type_version: None,
                    title: "Note".into(),
                    content_json: serde_json::json!({}),
                    props_json: serde_json::json!({}),
                    created_at: "2026-10-19T00:00:00Z".into(),
                    updated_at: "2026-10-19T00:00:00Z".into(),
                    deleted_at: None,
                },
                expected_snapshot: None,
                device_id: "device-1".into(),
            },
            operation_id: None,
        }
    }

    #[test]
    fn batch_error_names_the_envelope_index_and_object_id() {
        let error = ObjectUpsertBatchError {
            index: 3,
            object_id: "obj-7".into(),
            source: ObjectUpsertError::OperationIdConflict,
        };
        let message = error.to_string();
        assert!(message.contains("envelope 3"), "{message}");
        assert!(message.contains("obj-7"), "{message}");
    }

    #[test]
    fn empty_batch_applies_nothing() {
        let mut connection = rusqlite::Connection::open_in_memory().expect("database opens");
        crate::open::init_schema(&connection).expect("database schema initializes");
        let outcomes = super::apply_local_object_upsert_batch(
            &mut connection,
            LocalObjectUpsertBatch { items: Vec::new() },
            "principal",
        )
        .expect("an empty batch is a no-op success");
        assert!(outcomes.is_empty());
    }

    #[test]
    fn batch_items_keep_their_order() {
        let batch = LocalObjectUpsertBatch {
            items: vec![item("a"), item("b"), item("a")],
        };
        let ids = batch
            .items
            .iter()
            .map(|item| item.write.object.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a", "b", "a"]);
    }
}
