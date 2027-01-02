use super::super::executor::actor::{
    LocalMetricAppendTask, LocalSourceDeviceUpsertTask, WriterTask,
};
use super::*;

impl DbHandle {
    pub(crate) async fn submit_local_metric_append(
        &self,
        context: CommandContext,
        samples: Vec<::domain::metrics::MetricSampleInput>,
    ) -> Result<::domain::metrics::MetricAppendResult, DbError> {
        if context.class != CommandClass::Interactive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_engine()?;
        let weight = serde_json::to_vec(&samples).map_or(usize::MAX, |bytes| bytes.len());
        if weight == 0 || weight > super::super::MAX_COMMAND_BYTES {
            return Err(DbError::TooLarge);
        }
        let actor = &self.backend;
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(LocalMetricAppendTask { samples, reply });
        actor.admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }

    pub(crate) async fn submit_local_source_device_upsert(
        &self,
        context: CommandContext,
        input: ::domain::metrics::SourceDeviceUpsert,
    ) -> Result<::domain::metrics::SourceDevice, DbError> {
        if context.class != CommandClass::Interactive {
            return Err(DbError::Invalid("database command class mismatch".into()));
        }
        context.require_engine()?;
        let weight = serde_json::to_vec(&input).map_or(usize::MAX, |bytes| bytes.len());
        if weight == 0 || weight > super::super::MAX_COMMAND_BYTES {
            return Err(DbError::TooLarge);
        }
        let actor = &self.backend;
        let (reply, response) = tokio::sync::oneshot::channel();
        let task: Box<dyn WriterTask> = Box::new(LocalSourceDeviceUpsertTask { input, reply });
        actor.admit(context.class, &context.source, weight, task)?;
        response.await.unwrap_or(Err(DbError::OutcomeUnknown))
    }
}
