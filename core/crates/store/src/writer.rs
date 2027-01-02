use rusqlite::{Connection, Transaction, TransactionBehavior};

mod authenticated_task;
pub(crate) use authenticated_task::SqliteAuthenticatedCoreTaskWriteSession;
mod bootstrap;
mod committed_feed;
mod content_files;
mod device_registry;
mod error;
mod inbound_entity;
mod registry_local_mutation;
mod snapshot_restore;
pub use device_registry::{DeviceRegistryWrites, RegistryEventApplyError};
pub use registry_local_mutation::{
    DeviceEnrollmentOutcome, RegistryLocalMutationError, RegistryLocalWrites,
};
mod iroh_identity;
mod sync_key_value;
mod sync_policy;
mod task_merge;
pub use task_merge::TaskMergeWrites;
mod task_objects;
mod tracked_app_mutation;
mod type_mutation;
mod usage_sequence_migration;
mod usage_sync_log;
pub use bootstrap::{StoreBootstrapError, StoreBootstrapStage};
pub(crate) use error::store_error_from_sqlite;
pub use error::{StoreError, StoreErrorKind};
pub use inbound_entity::{
    AuthenticatedInboundEntityError, AuthenticatedInboundEntityOutcome, InboundEntityOutcome,
    PendingObjectType,
};
pub use iroh_identity::IrohIdentityWrites;
pub use task_objects::{TaskObjectWriteError, TaskObjectWrites};
pub use tracked_app_mutation::TrackedAppMutationWrites;

#[derive(Debug)]
pub enum StoreTransactionFailure<E> {
    Begin(StoreError),
    Operation(E),
    Commit(StoreError),
}

/// Short-lived operations available inside one Store-owned write transaction.
/// The transaction and all SQLite details remain private to store.
pub struct WriteCapabilities<'scope, 'connection> {
    transaction: &'scope Transaction<'connection>,
}

pub struct UsageWrites<'scope, 'connection> {
    transaction: &'scope Transaction<'connection>,
}

pub struct ObjectWrites<'scope, 'connection> {
    transaction: &'scope Transaction<'connection>,
}

pub struct MetricWrites<'scope, 'connection> {
    transaction: &'scope Transaction<'connection>,
}

impl WriteCapabilities<'_, '_> {
    #[cfg(feature = "test-support")]
    pub fn test_support(&mut self) -> crate::test_support::ActorTestWrites<'_, '_> {
        crate::test_support::ActorTestWrites::new(self.transaction)
    }

    pub fn usage(&mut self) -> UsageWrites<'_, '_> {
        UsageWrites {
            transaction: self.transaction,
        }
    }

    pub fn metrics(&mut self) -> MetricWrites<'_, '_> {
        MetricWrites {
            transaction: self.transaction,
        }
    }

    pub fn objects(&mut self) -> ObjectWrites<'_, '_> {
        ObjectWrites {
            transaction: self.transaction,
        }
    }

    pub fn task_objects(&mut self) -> TaskObjectWrites<'_, '_> {
        TaskObjectWrites {
            transaction: self.transaction,
        }
    }
}

impl MetricWrites<'_, '_> {
    pub fn append_samples(
        &mut self,
        samples: &[domain::metrics::MetricSampleInput],
    ) -> Result<domain::metrics::MetricAppendResult, String> {
        crate::metrics::append_samples(self.transaction, samples)
    }

    pub fn upsert_source_device(
        &mut self,
        input: &domain::metrics::SourceDeviceUpsert,
    ) -> Result<domain::metrics::SourceDevice, String> {
        crate::metrics::upsert_source_device(self.transaction, input)
    }
}

impl UsageWrites<'_, '_> {
    pub fn apply_local_usage_write(
        &mut self,
        device_id: &str,
        write: crate::usage::LocalUsageWrite,
    ) -> Result<Vec<crate::usage::UsageMutation>, String> {
        let session = crate::usage_mutation::SqliteUsageWriteSession::new(self.transaction);
        crate::usage::apply_local_usage_write(&session, device_id, write)
    }
}

impl ObjectWrites<'_, '_> {
    pub fn apply_local_object_upsert(
        &mut self,
        write: crate::object_mutation::LocalObjectUpsert,
        principal: &str,
        operation_id: Option<&str>,
    ) -> Result<
        crate::object_mutation::ObjectUpsertOutcome,
        crate::object_mutation::ObjectUpsertError,
    > {
        crate::object_write::apply_local_object_upsert_in(
            self.transaction,
            write,
            principal,
            operation_id,
        )
    }

    pub fn apply_local_object_upsert_batch(
        &mut self,
        writes: Vec<crate::object_mutation::LocalObjectUpsert>,
    ) -> Result<
        Vec<crate::object_mutation::ObjectUpsertCommit>,
        crate::object_mutation::ObjectUpsertError,
    > {
        crate::object_write::apply_local_object_upsert_batch_in(self.transaction, writes)
    }

    pub fn apply_local_object_delete(
        &mut self,
        write: crate::object_mutation::LocalObjectDelete,
        principal: &str,
        operation_id: Option<&str>,
    ) -> Result<
        (crate::object_mutation::ObjectDeleteCommit, bool),
        crate::object_mutation::ObjectDeleteError,
    > {
        crate::object_mutation::apply_local_object_delete_in(
            self.transaction,
            write,
            principal,
            operation_id,
        )
    }
}

/// The single SQLite connection used by Mundus Core's production writer.
///
/// The caller owns scheduling and must ensure only one writer task runs at a
/// time. This type owns SQLite transaction boundaries and synchronous
/// maintenance access; callbacks cannot await while the connection is held.
pub struct SqliteWriter {
    connection: Connection,
}

pub type TransactionFailure<E> = StoreTransactionFailure<E>;

impl SqliteWriter {
    pub fn from_connection(connection: Connection) -> Self {
        Self { connection }
    }

    #[cfg(feature = "test-support")]
    pub fn test_support(&mut self) -> crate::test_support::ActorTestWriterMaintenance<'_> {
        crate::test_support::ActorTestWriterMaintenance::new(&mut self.connection)
    }

    pub fn open(path: &str) -> Result<Self, String> {
        crate::open::open_db(path).map(Self::from_connection)
    }

    pub fn immediate<T, E>(
        &mut self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, E>,
    ) -> Result<T, TransactionFailure<E>> {
        Self::immediate_on_connection(&mut self.connection, operation)
    }

    pub fn write_with_capabilities<T, E>(
        &mut self,
        operation: impl for<'scope, 'connection> FnOnce(
            &mut WriteCapabilities<'scope, 'connection>,
        ) -> Result<T, E>,
    ) -> Result<T, StoreTransactionFailure<E>> {
        Self::write_with_capabilities_on_connection(&mut self.connection, operation)
    }

    fn write_with_capabilities_on_connection<T, E>(
        connection: &mut Connection,
        operation: impl for<'scope, 'connection> FnOnce(
            &mut WriteCapabilities<'scope, 'connection>,
        ) -> Result<T, E>,
    ) -> Result<T, StoreTransactionFailure<E>> {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| StoreTransactionFailure::Begin(store_error_from_sqlite(error)))?;
        let output = {
            let mut capabilities = WriteCapabilities {
                transaction: &transaction,
            };
            operation(&mut capabilities).map_err(StoreTransactionFailure::Operation)?
        };
        transaction
            .commit()
            .map_err(|error| StoreTransactionFailure::Commit(store_error_from_sqlite(error)))?;
        Ok(output)
    }

    pub fn apply_local_core_task_write(
        &mut self,
        write: crate::task_object_write::LocalCoreTaskWrite,
        principal: &str,
        operation_id: Option<&str>,
    ) -> Result<
        crate::task_object_write::TaskWriteOperationResult,
        StoreTransactionFailure<TaskObjectWriteError>,
    > {
        self.write_with_capabilities(|capabilities| {
            capabilities
                .task_objects()
                .apply_local_core_task_write(write, principal, operation_id)
        })
    }

    pub fn apply_authenticated_core_task_write(
        &mut self,
        peer_id: &str,
        write: crate::task_object_write::AuthenticatedCoreTaskWrite,
    ) -> Result<
        crate::task_object_write::RemoteCoreTaskOutcome,
        StoreTransactionFailure<crate::task_object_write::AuthenticatedCoreTaskWriteError>,
    > {
        self.write_with_capabilities(|capabilities| {
            authenticated_task::apply_in(capabilities.transaction, peer_id, write)
        })
    }

    pub(crate) fn immediate_on_connection<T, E>(
        connection: &mut Connection,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, E>,
    ) -> Result<T, TransactionFailure<E>> {
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|error| TransactionFailure::Begin(store_error_from_sqlite(error)))?;
        let output = operation(&transaction).map_err(TransactionFailure::Operation)?;
        transaction
            .commit()
            .map_err(|error| TransactionFailure::Commit(store_error_from_sqlite(error)))?;
        Ok(output)
    }

    pub fn with_connection_mut<T>(&mut self, operation: impl FnOnce(&mut Connection) -> T) -> T {
        operation(&mut self.connection)
    }
    pub fn apply_authenticated_core_task_write_on_connection(
        connection: &mut Connection,
        peer_id: &str,
        write: crate::task_object_write::AuthenticatedCoreTaskWrite,
    ) -> Result<
        crate::task_object_write::RemoteCoreTaskOutcome,
        TransactionFailure<crate::task_object_write::AuthenticatedCoreTaskWriteError>,
    > {
        Self::immediate_on_connection(connection, |transaction| {
            authenticated_task::apply_in(transaction, peer_id, write)
        })
    }

    pub fn clear_all(&mut self) -> Result<(), TransactionFailure<String>> {
        self.immediate(|transaction| crate::load_all::clear_all(transaction))
    }

    pub fn upsert_object_link(
        &mut self,
        object_link: domain::types::ObjectLink,
        device_id: Option<String>,
    ) -> Result<crate::type_mutation::TypeMutationCommit, TransactionFailure<String>> {
        self.immediate(|transaction| {
            let session =
                crate::object_link_mutation::SqliteObjectLinkMutationSession::new(transaction);
            crate::type_mutation::upsert_object_link(&session, object_link, device_id.as_deref())
        })
    }

    pub fn upsert_object_links_batch(
        &mut self,
        object_links: Vec<domain::types::ObjectLink>,
        device_id: Option<String>,
    ) -> Result<crate::type_mutation::TypeMutationCommit, TransactionFailure<String>> {
        self.immediate(|transaction| {
            let mut vv = crate::sync_versions::VersionVectorBatch::load(transaction)?;
            let device = device_id.as_deref().unwrap_or("local");
            let mut entities = Vec::with_capacity(object_links.len());
            for object_link in object_links {
                crate::objects::upsert_object_link(transaction, &object_link)?;
                let hlc = vv.bump(transaction, "object_link", &object_link.id, device, false)?;
                let data = serde_json::to_value(&object_link)
                    .ok()
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                entities.push(domain::types::SyncEntity {
                    entity_type: "object_link".to_string(),
                    id: object_link.id.clone(),
                    data,
                    hlc,
                    deleted: None,
                    origin_device_id: None,
                    origin_seq: None,
                });
            }
            vv.flush(transaction)?;
            Ok(crate::type_mutation::TypeMutationCommit {
                entities,
                replay_notices: Vec::new(),
            })
        })
    }

    pub fn delete_object_link(
        &mut self,
        id: String,
        device_id: Option<String>,
    ) -> Result<crate::type_mutation::TypeMutationCommit, TransactionFailure<String>> {
        self.immediate(|transaction| {
            let session =
                crate::object_link_mutation::SqliteObjectLinkMutationSession::new(transaction);
            crate::type_mutation::delete_object_link(&session, id, device_id.as_deref())
        })
    }

    pub fn replace_object_link(
        &mut self,
        object_link: domain::types::ObjectLink,
        device_id: Option<String>,
    ) -> Result<crate::type_mutation::ReplaceObjectLinkCommit, TransactionFailure<String>> {
        self.immediate(|transaction| {
            let session =
                crate::object_link_mutation::SqliteObjectLinkMutationSession::new(transaction);
            crate::type_mutation::replace_object_link(&session, object_link, device_id.as_deref())
        })
    }
}

#[cfg(test)]
#[path = "writer/tests.rs"]
mod tests;
