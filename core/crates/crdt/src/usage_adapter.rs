use crate::am_codec::{actor_id_from_str, am_err, maybe_submap, read_str, submap};
use crate::contract::{
    AdapterRegistration, CanonicalPayload, ConflictSet, ContentMode, ContractError, CrdtMutation,
    CrdtTypeAdapter, DeletionModel, DocSchema, ReferenceDecl, ServiceFieldsDecl, SyncFamily,
    TransitionDecl,
};
use crate::object_ops::PAYLOAD_KEY;
use crate::service_layout::{
    check_service_version, default_service_fields_decl, init_service_area, write_deletion_intent,
    write_restore_deletion,
};
use crate::usage_hlc::{
    collect_usage_conflicts, put_hlc_field, read_deleted_at_from_service, read_hlc_winner,
};
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ObjType, ReadDoc, ROOT};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub use crate::usage_day_adapter::{
    parse_usage_day_doc_id, usage_day_doc_id, UsageDayAdapter, USAGE_DAY_TYPE_ID, USAGE_DAY_VERSION,
};
pub use crate::usage_hlc::{
    UsageDaySpanOp, UsageProjectionBatcher, USAGE_MAX_WIRE_BATCH_BYTES, USAGE_PROJECTION_BATCH_SECS,
};

pub const USAGE_SESSION_TYPE_ID: &str = "usage_session";
pub const USAGE_EVENT_TYPE_ID: &str = "usage_event";
pub const USAGE_RECORD_VERSION: &str = "1.0.0";

#[derive(Clone, Debug)]
struct UsageRecordAdapter {
    registration: AdapterRegistration,
    schema: DocSchema,
}

impl UsageRecordAdapter {
    fn new(type_id: &str, references: Vec<ReferenceDecl>) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(format!("{type_id}:{USAGE_RECORD_VERSION}:sequenced").as_bytes());
        let schema_hash = format!("sha256:{:x}", hasher.finalize());
        Self {
            registration: AdapterRegistration {
                type_id: type_id.to_string(),
                type_version: USAGE_RECORD_VERSION.to_string(),
                schema_hash,
                adapter_version: 1,
                family: SyncFamily::Sequenced,
            },
            schema: DocSchema {
                envelope: vec![
                    "originDeviceId".into(),
                    "originSeq".into(),
                    "hlc".into(),
                    "props".into(),
                    "updatedAt".into(),
                ],
                excluded: Vec::new(),
                props: Vec::new(),
                content_mode: ContentMode::Atomic,
                references,
            },
        }
    }

    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError> {
        if canonical.type_id != self.registration.type_id {
            return Err(ContractError::IdentityMismatch {
                field: "typeId".into(),
                expected: self.registration.type_id.clone(),
                found: canonical.type_id.clone(),
            });
        }
        let mut doc = AutoCommit::new();
        doc.set_actor(actor_id_from_str(actor));
        let root = doc
            .put_object(&ROOT, PAYLOAD_KEY, ObjType::Map)
            .map_err(am_err)?;
        doc.put(&root, "id", canonical.id.as_str())
            .map_err(am_err)?;
        doc.put(&root, "typeId", self.registration.type_id.as_str())
            .map_err(am_err)?;
        doc.put(
            &root,
            "typeVersion",
            self.registration.type_version.as_str(),
        )
        .map_err(am_err)?;
        doc.put(&root, "schemaHash", self.registration.schema_hash.as_str())
            .map_err(am_err)?;
        doc.put(&root, "createdAt", canonical.created_at.as_str())
            .map_err(am_err)?;
        doc.put(&root, "updatedAt", canonical.updated_at.as_str())
            .map_err(am_err)?;

        let props_map = canonical.props_json.as_object();
        let hlc = props_map
            .and_then(|m| m.get("hlc"))
            .and_then(Value::as_str)
            .unwrap_or(canonical.updated_at.as_str());
        let props = doc
            .put_object(&root, "props", ObjType::Map)
            .map_err(am_err)?;
        if let Some(m) = props_map {
            for (k, v) in m {
                put_hlc_field(&mut doc, &props, k, v, hlc)?;
            }
        }
        init_service_area(&mut doc, canonical.deleted_at.as_deref())?;
        Ok(doc.save())
    }

    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError> {
        let mut doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        doc.set_actor(actor_id_from_str(actor));
        check_service_version(&doc)?;
        let (_, root) = doc
            .get(&ROOT, PAYLOAD_KEY)
            .map_err(am_err)?
            .ok_or_else(|| ContractError::Automerge("missing payload root".into()))?;
        match mutation {
            CrdtMutation::SetUsageProp { name, value, hlc } => {
                let props = submap(&mut doc, &root, "props")?;
                put_hlc_field(&mut doc, &props, name, value, hlc)?;
                doc.put(&root, "updatedAt", hlc.as_str()).map_err(am_err)?;
            }
            CrdtMutation::SetProp { name, value } => {
                let hlc = read_str(&doc, &root, "updatedAt")?.unwrap_or_default();
                let props = submap(&mut doc, &root, "props")?;
                put_hlc_field(&mut doc, &props, name, value, &hlc)?;
            }
            CrdtMutation::SetUpdatedAt(ts) => {
                doc.put(&root, "updatedAt", ts.as_str()).map_err(am_err)?;
            }
            CrdtMutation::SetDeletionIntent {
                state,
                deleted_at,
                actor: del_actor,
                at,
                reason,
            } => {
                write_deletion_intent(
                    &mut doc,
                    state,
                    deleted_at.as_deref(),
                    del_actor,
                    at,
                    reason,
                )?;
            }
            CrdtMutation::RestoreDeletion { restored_at } => {
                write_restore_deletion(&mut doc, restored_at)?;
            }
            other => {
                return Err(ContractError::InvalidMutation(format!(
                    "unsupported usage record mutation: {other:?}"
                )));
            }
        }
        Ok(doc.save())
    }

    fn project(
        &self,
        doc_bytes: &[u8],
        object_id: &str,
    ) -> Result<CanonicalPayload, ContractError> {
        let doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        check_service_version(&doc)?;
        let (_, root) = doc
            .get(&ROOT, PAYLOAD_KEY)
            .map_err(am_err)?
            .ok_or_else(|| ContractError::Automerge("missing payload root".into()))?;
        let mut props_out = Map::new();
        if let Some(props) = maybe_submap(&doc, &root, "props") {
            for k in doc.keys(&props) {
                if let Some((winner, _)) = read_hlc_winner(&doc, &props, &k)? {
                    props_out.insert(k, winner);
                }
            }
        }
        let created_at = read_str(&doc, &root, "createdAt")?.unwrap_or_default();
        let updated_at = read_str(&doc, &root, "updatedAt")?.unwrap_or_default();
        let deleted_at = read_deleted_at_from_service(&doc)?;
        Ok(CanonicalPayload {
            id: object_id.to_string(),
            type_id: self.registration.type_id.clone(),
            type_version: self.registration.type_version.clone(),
            title: format!("{} {object_id}", self.registration.type_id),
            content_json: json!({}),
            props_json: Value::Object(props_out),
            links: BTreeMap::new(),
            created_at,
            updated_at,
            deleted_at,
        })
    }

    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError> {
        let doc = AutoCommit::load(doc_bytes).map_err(am_err)?;
        let Some((_, root)) = doc.get(&ROOT, PAYLOAD_KEY).map_err(am_err)? else {
            return Ok(Vec::new());
        };
        let Some(props) = maybe_submap(&doc, &root, "props") else {
            return Ok(Vec::new());
        };
        collect_usage_conflicts(&doc, &props)
    }
}

#[derive(Clone, Debug)]
pub struct UsageSessionAdapter(UsageRecordAdapter);

impl Default for UsageSessionAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl UsageSessionAdapter {
    pub fn new() -> Self {
        Self(UsageRecordAdapter::new(USAGE_SESSION_TYPE_ID, Vec::new()))
    }
}

impl CrdtTypeAdapter for UsageSessionAdapter {
    fn registration(&self) -> &AdapterRegistration {
        &self.0.registration
    }
    fn doc_schema(&self) -> &DocSchema {
        &self.0.schema
    }
    fn field_exclusions(&self) -> &[String] {
        &self.0.schema.excluded
    }
    fn deletion_model(&self) -> DeletionModel {
        DeletionModel::SoftDeleteAsData
    }
    fn service_fields(&self) -> ServiceFieldsDecl {
        default_service_fields_decl()
    }
    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError> {
        self.0.seed(canonical, actor)
    }
    fn validate_write(&self, _props: &Value) -> Result<(), ContractError> {
        Ok(())
    }
    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError> {
        self.0.apply_mutation(doc_bytes, actor, mutation)
    }
    fn project(
        &self,
        doc_bytes: &[u8],
        object_id: &str,
    ) -> Result<CanonicalPayload, ContractError> {
        self.0.project(doc_bytes, object_id)
    }
    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError> {
        self.0.conflict_sets(doc_bytes)
    }
    fn references(&self) -> &[ReferenceDecl] {
        &self.0.schema.references
    }
    fn transitions(&self) -> &[TransitionDecl] {
        &[]
    }
    fn canonical_dump(&self, doc_bytes: &[u8], object_id: &str) -> Result<Value, ContractError> {
        let p = self.0.project(doc_bytes, object_id)?;
        serde_json::to_value(p).map_err(|e| ContractError::Serialization(e.to_string()))
    }
}

#[derive(Clone, Debug)]
pub struct UsageEventAdapter(UsageRecordAdapter);

impl Default for UsageEventAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl UsageEventAdapter {
    pub fn new() -> Self {
        Self(UsageRecordAdapter::new(
            USAGE_EVENT_TYPE_ID,
            vec![ReferenceDecl {
                rel_type: "in-session".to_string(),
                target_type_id: USAGE_SESSION_TYPE_ID.to_string(),
                min: Some(0),
                max: Some(1),
                props_path: Some("props.usageSessionId".to_string()),
            }],
        ))
    }
}

impl CrdtTypeAdapter for UsageEventAdapter {
    fn registration(&self) -> &AdapterRegistration {
        &self.0.registration
    }
    fn doc_schema(&self) -> &DocSchema {
        &self.0.schema
    }
    fn field_exclusions(&self) -> &[String] {
        &self.0.schema.excluded
    }
    fn deletion_model(&self) -> DeletionModel {
        DeletionModel::SoftDeleteAsData
    }
    fn service_fields(&self) -> ServiceFieldsDecl {
        default_service_fields_decl()
    }
    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError> {
        self.0.seed(canonical, actor)
    }
    fn validate_write(&self, _props: &Value) -> Result<(), ContractError> {
        Ok(())
    }
    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError> {
        self.0.apply_mutation(doc_bytes, actor, mutation)
    }
    fn project(
        &self,
        doc_bytes: &[u8],
        object_id: &str,
    ) -> Result<CanonicalPayload, ContractError> {
        self.0.project(doc_bytes, object_id)
    }
    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError> {
        self.0.conflict_sets(doc_bytes)
    }
    fn references(&self) -> &[ReferenceDecl] {
        &self.0.schema.references
    }
    fn transitions(&self) -> &[TransitionDecl] {
        &[]
    }
    fn canonical_dump(&self, doc_bytes: &[u8], object_id: &str) -> Result<Value, ContractError> {
        let p = self.0.project(doc_bytes, object_id)?;
        serde_json::to_value(p).map_err(|e| ContractError::Serialization(e.to_string()))
    }
}
