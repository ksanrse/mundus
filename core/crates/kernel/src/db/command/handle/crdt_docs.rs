use super::super::executor::actor::{
    AcknowledgeAmOutboundTask, ApplyAmInboundChangesTask, CrdtEnrollTask, CrdtMutateTask,
    ReconcileAmHelloTask, WriterTask,
};
use super::super::{
    AcknowledgeAmOutboundCommand, ApplyAmInboundChangesCommand, CrdtEnrollCommand,
    CrdtMutateCommand, ReconcileAmHelloCommand,
};
use super::*;
use ::domain::sync_storage::AmInboundOutcome;

impl DbHandle {
    pub(crate) async fn reconcile_am_hello(
        &self,
        context: CommandContext,
        command: ReconcileAmHelloCommand,
    ) -> Result<(), DbError> {
        let weight = command.weight();
        if context.class != CommandClass::SyncLive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_sync_peer_matches(&command.peer_device_id)?;
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(ReconcileAmHelloTask { command, reply });
        self.backend
            .admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }

    pub(crate) async fn apply_am_inbound_changes(
        &self,
        context: CommandContext,
        command: ApplyAmInboundChangesCommand,
    ) -> Result<AmInboundOutcome, DbError> {
        let weight = command.weight();
        if context.class != CommandClass::SyncLive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_sync_peer_matches(&command.peer_device_id)?;
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(ApplyAmInboundChangesTask { command, reply });
        self.backend
            .admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }

    pub(crate) async fn acknowledge_am_outbound(
        &self,
        context: CommandContext,
        command: AcknowledgeAmOutboundCommand,
    ) -> Result<bool, DbError> {
        let weight = command.weight();
        if context.class != CommandClass::SyncLive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_sync_peer_matches(&command.peer_device_id)?;
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(AcknowledgeAmOutboundTask { command, reply });
        self.backend
            .admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }

    pub(crate) async fn crdt_enroll_object(
        &self,
        context: CommandContext,
        command: CrdtEnrollCommand,
    ) -> Result<(String, bool), DbError> {
        let weight = command.weight();
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(CrdtEnrollTask { command, reply });
        self.backend
            .admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }

    pub(crate) async fn crdt_mutate_object(
        &self,
        context: CommandContext,
        command: CrdtMutateCommand,
    ) -> Result<String, DbError> {
        let weight = command.weight();
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(CrdtMutateTask { command, reply });
        self.backend
            .admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }
}
