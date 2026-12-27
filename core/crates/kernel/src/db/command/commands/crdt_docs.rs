use super::super::{sealed, CommandClass, CommandContext, DbError, StoreReadQuery};
use ::crdt::{ConflictSet, CrdtMutation};
use ::domain::sync_contracts::wire::{AmDocHeads, AmDocKey};
use ::domain::sync_storage::AmChangesFrame;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CrdtDocHeadsQuery;

impl sealed::Sealed for CrdtDocHeadsQuery {}

impl StoreReadQuery for CrdtDocHeadsQuery {
    type Output = Vec<AmDocHeads>;

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        32
    }

    fn read(
        self,
        _context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        capabilities
            .crdt()
            .list_am_doc_heads()
            .map_err(|e| DbError::Storage(e.to_string()))
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PrepareAmOutboundBatchesQuery {
    pub(crate) peer_device_id: String,
    pub(crate) max_batch_bytes: usize,
}

impl sealed::Sealed for PrepareAmOutboundBatchesQuery {}

impl StoreReadQuery for PrepareAmOutboundBatchesQuery {
    type Output = Vec<AmChangesFrame>;

    fn class(&self) -> CommandClass {
        CommandClass::SyncLive
    }

    fn weight(&self) -> usize {
        64 + self.peer_device_id.len()
    }

    fn read(
        self,
        context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        context.require_sync_peer_matches(&self.peer_device_id)?;
        capabilities
            .crdt()
            .prepare_am_outbound_batches(&self.peer_device_id, self.max_batch_bytes)
            .map_err(|e| DbError::Storage(e.to_string()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CrdtConflictSetsOutput {
    pub(crate) object_id: String,
    pub(crate) conflicts: Vec<ConflictSet>,
    pub(crate) canonical_dump: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CrdtConflictSetsQuery {
    pub(crate) object_id: String,
    pub(crate) type_id: Option<String>,
}

impl sealed::Sealed for CrdtConflictSetsQuery {}

impl StoreReadQuery for CrdtConflictSetsQuery {
    type Output = CrdtConflictSetsOutput;

    fn class(&self) -> CommandClass {
        CommandClass::Interactive
    }

    fn weight(&self) -> usize {
        64 + self.object_id.len() + self.type_id.as_deref().map_or(0, str::len)
    }

    fn read(
        self,
        _context: &CommandContext,
        capabilities: &::store::ReadCapabilities<'_>,
    ) -> Result<Self::Output, DbError> {
        let (conflicts, canonical_dump) = capabilities
            .crdt()
            .conflict_sets(&self.object_id, self.type_id.as_deref())
            .map_err(|e| DbError::Invalid(e.to_string()))?;
        Ok(CrdtConflictSetsOutput {
            object_id: self.object_id,
            conflicts,
            canonical_dump,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ReconcileAmHelloCommand {
    pub(crate) peer_device_id: String,
    pub(crate) remote_docs: Vec<AmDocHeads>,
}

impl ReconcileAmHelloCommand {
    pub(crate) fn weight(&self) -> usize {
        super::serialized_weight(self).max(32)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ApplyAmInboundChangesCommand {
    pub(crate) peer_device_id: String,
    pub(crate) local_device_id: String,
    pub(crate) frame: AmChangesFrame,
}

impl ApplyAmInboundChangesCommand {
    pub(crate) fn weight(&self) -> usize {
        64 + self.peer_device_id.len()
            + self.local_device_id.len()
            + self.frame.doc_key.entity_id.len()
            + self.frame.changes.iter().map(|c| c.len()).sum::<usize>()
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AcknowledgeAmOutboundCommand {
    pub(crate) peer_device_id: String,
    pub(crate) doc_key: AmDocKey,
    pub(crate) through_heads: Vec<String>,
    pub(crate) batch_digest: String,
}

impl AcknowledgeAmOutboundCommand {
    pub(crate) fn weight(&self) -> usize {
        super::serialized_weight(self).max(32)
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CrdtEnrollCommand {
    pub(crate) object_id: String,
    pub(crate) type_id: Option<String>,
    pub(crate) local_device_id: String,
}

impl CrdtEnrollCommand {
    pub(crate) fn weight(&self) -> usize {
        super::serialized_weight(self).max(32)
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct CrdtMutateCommand {
    pub(crate) object_id: String,
    pub(crate) type_id: Option<String>,
    pub(crate) local_device_id: String,
    pub(crate) mutation: CrdtMutation,
    pub(crate) expected_conflict_digest: Option<String>,
}

impl CrdtMutateCommand {
    pub(crate) fn weight(&self) -> usize {
        super::serialized_weight(self).max(32)
    }
}
