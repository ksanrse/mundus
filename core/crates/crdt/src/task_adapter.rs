use crate::contract::{
    AdapterRegistration, CanonicalPayload, ConflictSet, ContractError, CrdtMutation,
    CrdtTypeAdapter, DeletionModel, DocSchema, ReferenceDecl, ServiceFieldsDecl, SyncFamily,
    TransitionDecl,
};
use crate::object_adapter::ObjectTypeAdapter;
use domain::r#type::definitions::canonical_type_registrations;
use domain::r#type::TypeRegistration;
use serde_json::Value;
use std::collections::BTreeMap;

/// `core.task` (`M2`, `0.2.0`) CRDT bridge adapter.
///
/// Uses `SyncFamily::TaskMerge` so `core.task` documents stay distinct from
/// generic `Object` docs and enforce P14 mutual exclusion with `task_merge` at
/// the store layer, while preserving soft-delete (`deleted_at`) under
/// concurrent `put` (P20 / D1 + D5).
#[derive(Clone, Debug)]
pub struct TaskCrdtAdapter {
    inner: ObjectTypeAdapter,
    registration: AdapterRegistration,
}

impl TaskCrdtAdapter {
    pub fn from_builtin() -> Result<Self, ContractError> {
        let regs = canonical_type_registrations().map_err(ContractError::InvalidSchema)?;
        let reg = regs
            .iter()
            .find(|r| r.type_id == "core.task")
            .ok_or_else(|| ContractError::InvalidSchema("missing builtin core.task".into()))?;
        Self::from_type_registration(reg, &BTreeMap::new(), Vec::new())
    }

    pub fn from_type_registration(
        reg: &TypeRegistration,
        alias_map: &BTreeMap<String, String>,
        transitions: Vec<TransitionDecl>,
    ) -> Result<Self, ContractError> {
        let inner = ObjectTypeAdapter::from_type_registration(reg, alias_map, transitions)?;
        let mut registration = inner.registration().clone();
        if registration.type_id != "core.task" {
            return Err(ContractError::IdentityMismatch {
                field: "typeId".into(),
                expected: "core.task".into(),
                found: registration.type_id,
            });
        }
        registration.family = SyncFamily::TaskMerge;
        Ok(Self {
            inner,
            registration,
        })
    }
}

impl CrdtTypeAdapter for TaskCrdtAdapter {
    fn registration(&self) -> &AdapterRegistration {
        &self.registration
    }

    fn doc_schema(&self) -> &DocSchema {
        self.inner.doc_schema()
    }

    fn field_exclusions(&self) -> &[String] {
        self.inner.field_exclusions()
    }

    fn deletion_model(&self) -> DeletionModel {
        self.inner.deletion_model()
    }

    fn service_fields(&self) -> ServiceFieldsDecl {
        self.inner.service_fields()
    }

    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError> {
        self.inner.seed(canonical, actor)
    }

    fn validate_write(&self, props: &Value) -> Result<(), ContractError> {
        self.inner.validate_write(props)
    }

    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError> {
        match mutation {
            CrdtMutation::SetDeletedAt(None) => Err(ContractError::InvalidMutation(
                "core.task soft-delete cannot be cleared without RestoreDeletion".into(),
            )),
            CrdtMutation::SetDeletedAt(Some(ts)) => {
                let intent = CrdtMutation::SetDeletionIntent {
                    state: "delete_requested".to_string(),
                    deleted_at: Some(ts.clone()),
                    actor: actor.to_string(),
                    at: ts.clone(),
                    reason: "soft_delete".to_string(),
                };
                self.inner.apply_mutation(doc_bytes, actor, &intent)
            }
            _ => self.inner.apply_mutation(doc_bytes, actor, mutation),
        }
    }

    fn project(
        &self,
        doc_bytes: &[u8],
        object_id: &str,
    ) -> Result<CanonicalPayload, ContractError> {
        self.inner.project(doc_bytes, object_id)
    }

    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError> {
        self.inner.conflict_sets(doc_bytes)
    }

    fn references(&self) -> &[ReferenceDecl] {
        self.inner.references()
    }

    fn transitions(&self) -> &[TransitionDecl] {
        self.inner.transitions()
    }

    fn canonical_dump(&self, doc_bytes: &[u8], object_id: &str) -> Result<Value, ContractError> {
        self.inner.canonical_dump(doc_bytes, object_id)
    }
}
