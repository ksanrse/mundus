mod backend;
mod command;
mod committed_feed;
pub(crate) mod constants;

pub(crate) use ::store::sync_kv::DEVICE_REGISTRY_LOCAL_DEVICE_ID_KEY;
#[cfg(test)]
pub(crate) use ::store::VERSION_VECTOR_KEY;
pub use backend::SqliteStorageBackend;
pub(crate) use command::{
    AcceptPeerSyncPolicyCommand, AcknowledgeAmOutboundCommand, AcknowledgeTaskMergeBatchCommand,
    AppendLocalRegistryEventCommand, AppendTaskMergeOperationRequest, ApplyAmInboundChangesCommand,
    ApplyRegistryEventsCommand, ApplyTaskMergeBatchCommand, AuthenticatedCoreTaskWrite,
    AuthorizedTransportKeyQuery, CleanupContentFilesCommand, CommandClass, CommandContext,
    CommittedFeedDeliveryPageQuery, CommittedFeedPageQuery, CommittedFeedProgress,
    CommittedFeedProgressCommand, CommittedFeedSnapshotQuery, CompactUsageSyncLogCommand,
    ContentFileChunkQuery, ContentFileStoreQuery, CrdtConflictSetsQuery, CrdtDocHeadsQuery,
    CrdtEnrollCommand, CrdtMutateCommand, DbError, DbHandle, DbOwner, EnrollPairedDeviceCommand,
    GetSyncKeyValueQuery, LoadAcceptedPeerSyncPolicyQuery, LoadActiveLocalSyncProfileQuery,
    LoadDeviceRegistryQuery, LoadEntitiesQuery, LoadPolicyBoundEntitiesPageQuery,
    LoadRegistryEventsQuery, LoadSyncProfileForSyncQuery, LocalCoreTaskWrite, MetricReadQuery,
    MissingContentFilesQuery, ObjectReadQuery, PolicyBoundFeedDeliveryPageQuery,
    PrepareAmOutboundBatchesQuery, PrepareTaskMergeBatchCommand, ReconcileAmHelloCommand,
    RegistryDeviceEnabledQuery, RegistryPeerAdmissionQuery, RemoteCoreTaskOutcome,
    RestoreSnapshotCommand, SaveLocalSyncProfileCommand, SignPeerTicketQuery, SystemReadQuery,
    TaskConflictSetQuery, TypeReadQuery, UsageCompleteThroughQuery, UsageReadQuery,
    VerifyPeerTicketQuery, VerifyRegistryHandshakeQuery,
};
pub use committed_feed::{InboxState, MAX_FEED_DELIVERY_BYTES};

#[cfg(test)]
mod tests;
