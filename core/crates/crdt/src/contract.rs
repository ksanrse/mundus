use domain::r#type::canonical_value;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const CONFLICT_SET_DIGEST_DOMAIN: &[u8] = b"ark-crdt-conflict-set-v1\0";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncFamily {
    Object,
    Sequenced,
    TaskMerge,
    Connector,
    Legacy,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocKey {
    pub family: SyncFamily,
    pub entity_type: String,
    pub entity_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdapterRegistration {
    pub type_id: String,
    pub type_version: String,
    pub schema_hash: String,
    pub adapter_version: u32,
    pub family: SyncFamily,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FieldKind {
    Str,
    Int,
    Float,
    Bool,
    Null(Box<FieldKind>),
    List(Box<FieldKind>),
    Map,
}

impl FieldKind {
    pub fn is_scalar(&self) -> bool {
        match self {
            FieldKind::Str | FieldKind::Int | FieldKind::Float | FieldKind::Bool => true,
            FieldKind::Null(inner) => inner.is_scalar(),
            FieldKind::List(_) | FieldKind::Map => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropField {
    pub name: String,
    pub kind: FieldKind,
    pub default: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentMode {
    Atomic,
    Fieldwise,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeletionModel {
    SoftDeleteAsData,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceFieldsDecl {
    pub schema_version: String,
    pub namespace: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceDecl {
    pub rel_type: String,
    pub target_type_id: String,
    pub min: Option<u64>,
    pub max: Option<u64>,
    pub props_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransitionDecl {
    pub from_type_id: String,
    pub from_version: String,
    pub to_type_id: String,
    pub to_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocSchema {
    pub envelope: Vec<String>,
    pub excluded: Vec<String>,
    pub props: Vec<PropField>,
    pub content_mode: ContentMode,
    pub references: Vec<ReferenceDecl>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanonicalPayload {
    pub id: String,
    pub type_id: String,
    pub type_version: String,
    pub title: String,
    pub content_json: Value,
    pub props_json: Value,
    pub links: BTreeMap<String, Vec<String>>,
    pub created_at: String,
    pub updated_at: String,
    pub deleted_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictSet {
    pub unit: String,
    pub variants: Vec<Value>,
    pub digest: String,
}

impl ConflictSet {
    pub fn new(unit: impl Into<String>, variants: Vec<Value>) -> Result<Self, ContractError> {
        let unit = unit.into();
        let canonical_variants: Vec<Value> = variants.iter().map(canonical_value).collect();
        let bytes = serde_json::to_vec(&(&unit, &canonical_variants))
            .map_err(|e| ContractError::Serialization(e.to_string()))?;
        let mut hasher = Sha256::new();
        hasher.update(CONFLICT_SET_DIGEST_DOMAIN);
        hasher.update(bytes);
        let digest = format!("sha256:{:x}", hasher.finalize());
        Ok(Self {
            unit,
            variants,
            digest,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CrdtMutation {
    SetTitle(String),
    SetProp {
        name: String,
        value: Value,
    },
    SetUsageProp {
        name: String,
        value: Value,
        hlc: String,
    },
    SetContent(Value),
    SetUpdatedAt(String),
    SetDeletedAt(Option<String>),
    SetDeletionIntent {
        state: String,
        deleted_at: Option<String>,
        actor: String,
        at: String,
        reason: String,
    },
    RestoreDeletion {
        restored_at: String,
    },
    SetFieldIntent {
        unit_path: String,
        intent: String,
        actor: String,
        at: String,
        status: String,
    },
    ResolveConflict {
        conflict_digest: String,
        resolution_id: String,
        intent_id: String,
        seen_variant_digests: Vec<String>,
        choice: String,
        actor: String,
        at: String,
    },
    AddLink {
        rel: String,
        target: String,
    },
    RemoveLink {
        rel: String,
        target: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ContractError {
    #[error("identity mismatch on {field}: expected {expected}, found {found}")]
    IdentityMismatch {
        field: String,
        expected: String,
        found: String,
    },
    #[error("syncPolicy blocked type {type_id}: {reason}")]
    SyncPolicyBlocked { type_id: String, reason: String },
    #[error("unknown type alias {alias}")]
    UnknownAlias { alias: String },
    #[error("unsupported _service schemaVersion: {0}")]
    UnsupportedServiceVersion(String),
    #[error("write validation failed: {0}")]
    ValidationFailed(String),
    #[error("invalid type schema: {0}")]
    InvalidSchema(String),
    #[error("invalid mutation: {0}")]
    InvalidMutation(String),
    #[error("automerge error: {0}")]
    Automerge(String),
    #[error("serialization error: {0}")]
    Serialization(String),
}

pub trait CrdtTypeAdapter: Send + Sync {
    fn registration(&self) -> &AdapterRegistration;
    fn doc_schema(&self) -> &DocSchema;
    fn field_exclusions(&self) -> &[String];
    fn deletion_model(&self) -> DeletionModel;
    fn service_fields(&self) -> ServiceFieldsDecl;
    fn seed(&self, canonical: &CanonicalPayload, actor: &str) -> Result<Vec<u8>, ContractError>;
    fn validate_write(&self, props: &Value) -> Result<(), ContractError>;
    fn apply_mutation(
        &self,
        doc_bytes: &[u8],
        actor: &str,
        mutation: &CrdtMutation,
    ) -> Result<Vec<u8>, ContractError>;
    fn project(&self, doc_bytes: &[u8], object_id: &str)
        -> Result<CanonicalPayload, ContractError>;
    fn conflict_sets(&self, doc_bytes: &[u8]) -> Result<Vec<ConflictSet>, ContractError>;
    fn references(&self) -> &[ReferenceDecl];
    fn transitions(&self) -> &[TransitionDecl];
    fn canonical_dump(&self, doc_bytes: &[u8], object_id: &str) -> Result<Value, ContractError>;
}
