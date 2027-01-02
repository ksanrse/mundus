use super::{
    map_store_application_transaction_failure, settle, DbError, Publish, SqliteWriter, WriterTask,
};
use tokio::sync::oneshot;

pub(in crate::db::command) struct LocalMetricAppendTask {
    pub samples: Vec<::domain::metrics::MetricSampleInput>,
    pub reply: oneshot::Sender<Result<::domain::metrics::MetricAppendResult, DbError>>,
}

impl WriterTask for LocalMetricAppendTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { samples, reply } = *self;
        let result = writer
            .write_with_capabilities(|capabilities| capabilities.metrics().append_samples(&samples))
            .map_err(map_store_application_transaction_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}

pub(in crate::db::command) struct LocalSourceDeviceUpsertTask {
    pub input: ::domain::metrics::SourceDeviceUpsert,
    pub reply: oneshot::Sender<Result<::domain::metrics::SourceDevice, DbError>>,
}

impl WriterTask for LocalSourceDeviceUpsertTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { input, reply } = *self;
        let result = writer
            .write_with_capabilities(|capabilities| {
                capabilities.metrics().upsert_source_device(&input)
            })
            .map_err(map_store_application_transaction_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}
