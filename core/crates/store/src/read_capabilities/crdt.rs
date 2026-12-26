use super::CrdtReadCapabilities;
use crate::crdt_docs::{
    doc_key_to_wire, list_docs, load_doc, prepare_outbound_batches, resolve_runtime_adapter,
    CrdtStoreError,
};
use crdt::{ConflictSet, CrdtTypeAdapter, DocKey, SyncFamily};
use domain::sync_contracts::wire::AmDocHeads;
use domain::sync_storage::AmChangesFrame;

impl CrdtReadCapabilities<'_> {
    pub fn list_am_doc_heads(&self) -> Result<Vec<AmDocHeads>, CrdtStoreError> {
        let docs = list_docs(self.connection)?;
        Ok(docs
            .into_iter()
            .map(|doc| AmDocHeads {
                doc_key: doc_key_to_wire(&doc.key),
                type_version: doc.type_version,
                schema_hash: doc.schema_hash,
                heads: doc.heads,
            })
            .collect())
    }

    pub fn prepare_am_outbound_batches(
        &self,
        peer_device_id: &str,
        max_batch_bytes: usize,
    ) -> Result<Vec<AmChangesFrame>, CrdtStoreError> {
        let docs = list_docs(self.connection)?;
        let mut frames = Vec::new();
        for doc in docs {
            let batches = prepare_outbound_batches(
                self.connection,
                peer_device_id,
                &doc.key,
                max_batch_bytes,
            )?;
            let wire_key = doc_key_to_wire(&doc.key);
            for batch in batches {
                frames.push(AmChangesFrame {
                    doc_key: wire_key.clone(),
                    type_version: doc.type_version.clone(),
                    schema_hash: doc.schema_hash.clone(),
                    base_heads: batch.base_heads,
                    through_heads: batch.through_heads,
                    changes: batch.changes,
                    digest: batch.digest,
                    is_last: batch.is_last,
                    chunk: batch.chunk,
                });
            }
        }
        Ok(frames)
    }

    pub fn conflict_sets(
        &self,
        object_id: &str,
        type_id: Option<&str>,
    ) -> Result<(Vec<ConflictSet>, serde_json::Value), CrdtStoreError> {
        let resolved_type = match type_id {
            Some(t) => t.to_string(),
            None => crate::objects::get_object(self.connection, object_id)
                .map_err(CrdtStoreError::Sql)?
                .map(|o| o.type_id)
                .ok_or_else(|| CrdtStoreError::ObjectNotFound(object_id.to_string()))?,
        };
        let adapter = resolve_runtime_adapter(self.connection, &resolved_type)?;
        let reg = adapter.registration();
        let key = DocKey {
            family: SyncFamily::Object,
            entity_type: reg.type_id.clone(),
            entity_id: object_id.to_string(),
        };
        let stored = load_doc(self.connection, &key)?
            .ok_or_else(|| CrdtStoreError::DocNotFound(object_id.to_string()))?;
        let conflicts = adapter.conflict_sets(&stored.doc_bytes)?;
        let dump = adapter.canonical_dump(&stored.doc_bytes, object_id)?;
        Ok((conflicts, dump))
    }
}
