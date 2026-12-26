use super::super::executor::actor::{
    LocalObjectDeleteTask, LocalObjectUpsertBatchTask, LocalObjectUpsertTask, WriterTask,
};
use super::*;

impl DbHandle {
    pub(crate) async fn submit_local_object_upsert(
        &self,
        context: CommandContext,
        write: ::store::object_mutation::LocalObjectUpsert,
        operation_id: Option<String>,
    ) -> Result<
        super::super::operation_receipt::OperationResult<
            ::store::object_mutation::ObjectUpsertCommit,
        >,
        DbError,
    > {
        if context.class != CommandClass::Interactive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_engine()?;
        if operation_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
        {
            return Err(DbError::Invalid(
                "operationId must contain 1 to 256 bytes".into(),
            ));
        }
        #[derive(serde::Serialize)]
        struct UpsertCommand<'a> {
            write: &'a ::store::object_mutation::LocalObjectUpsert,
        }
        #[derive(serde::Serialize)]
        struct ReceiptCommand<'a> {
            operation_id: &'a Option<String>,
            command_type: &'static str,
            command: UpsertCommand<'a>,
        }
        let weight = serde_json::to_vec(&ReceiptCommand {
            operation_id: &operation_id,
            command_type: "object.upsert.v1",
            command: UpsertCommand { write: &write },
        })
        .map_or(usize::MAX, |bytes| bytes.len());
        if weight == 0 || weight > super::super::MAX_COMMAND_BYTES {
            return Err(DbError::TooLarge);
        }

        {
            let actor = &self.backend;
            let (reply, response) = tokio::sync::oneshot::channel();
            let task: Box<dyn WriterTask> = Box::new(LocalObjectUpsertTask {
                write,
                principal: context.operation_principal(),
                operation_id,
                reply,
            });
            actor.admit(context.class, &context.source, weight, task)?;
            let outcome = response.await.unwrap_or(Err(DbError::OutcomeUnknown))?;
            Ok(super::super::operation_receipt::OperationResult {
                value: outcome.value,
                replayed: outcome.replayed,
            })
        }
    }

    /// One batch of object upserts in a single Store transaction:
    /// all-or-nothing, and a failing envelope names its index and object id.
    pub(crate) async fn submit_local_object_upsert_batch(
        &self,
        context: CommandContext,
        batch: ::store::object_upsert_batch::LocalObjectUpsertBatch,
    ) -> Result<Vec<::store::object_mutation::ObjectUpsertOutcome>, DbError> {
        if context.class != CommandClass::Interactive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_engine()?;
        for (index, item) in batch.items.iter().enumerate() {
            if item
                .operation_id
                .as_deref()
                .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
            {
                return Err(DbError::Invalid(format!(
                    "objects.upsert.batch envelope {index} operationId must contain 1 to 256 bytes"
                )));
            }
        }
        #[derive(serde::Serialize)]
        struct BatchCommand<'a> {
            batch: &'a ::store::object_upsert_batch::LocalObjectUpsertBatch,
        }
        #[derive(serde::Serialize)]
        struct ReceiptCommand<'a> {
            command_type: &'static str,
            command: BatchCommand<'a>,
        }
        let weight = serde_json::to_vec(&ReceiptCommand {
            command_type: "object.upsert.batch.v1",
            command: BatchCommand { batch: &batch },
        })
        .map_or(usize::MAX, |bytes| bytes.len());
        if weight == 0 || weight > super::super::MAX_COMMAND_BYTES {
            return Err(DbError::TooLarge);
        }

        {
            let actor = &self.backend;
            let (reply, response) = tokio::sync::oneshot::channel();
            let task: Box<dyn WriterTask> = Box::new(LocalObjectUpsertBatchTask {
                batch,
                principal: context.operation_principal(),
                reply,
            });
            actor.admit(context.class, &context.source, weight, task)?;
            response.await.unwrap_or(Err(DbError::OutcomeUnknown))
        }
    }

    pub(crate) async fn submit_local_object_delete(
        &self,
        context: CommandContext,
        write: ::store::object_mutation::LocalObjectDelete,
        operation_id: Option<String>,
    ) -> Result<
        super::super::operation_receipt::OperationResult<
            ::store::object_mutation::ObjectDeleteCommit,
        >,
        DbError,
    > {
        if context.class != CommandClass::Interactive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_engine()?;
        if operation_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty() || id.len() > 256)
        {
            return Err(DbError::Invalid(
                "operationId must contain 1 to 256 bytes".into(),
            ));
        }
        #[derive(serde::Serialize)]
        struct DeleteCommand<'a> {
            write: &'a ::store::object_mutation::LocalObjectDelete,
        }
        #[derive(serde::Serialize)]
        struct ReceiptCommand<'a> {
            operation_id: &'a Option<String>,
            command_type: &'static str,
            command: DeleteCommand<'a>,
        }
        let weight = serde_json::to_vec(&ReceiptCommand {
            operation_id: &operation_id,
            command_type: "object.delete.v1",
            command: DeleteCommand { write: &write },
        })
        .map_or(usize::MAX, |bytes| bytes.len());
        if weight == 0 || weight > super::super::MAX_COMMAND_BYTES {
            return Err(DbError::TooLarge);
        }

        {
            let actor = &self.backend;
            let (reply, response) = tokio::sync::oneshot::channel();
            let task: Box<dyn WriterTask> = Box::new(LocalObjectDeleteTask {
                write,
                principal: context.operation_principal(),
                operation_id,
                reply,
            });
            actor.admit(context.class, &context.source, weight, task)?;
            let (value, replayed) = response.await.unwrap_or(Err(DbError::OutcomeUnknown))?;
            Ok(super::super::operation_receipt::OperationResult { value, replayed })
        }
    }
}
