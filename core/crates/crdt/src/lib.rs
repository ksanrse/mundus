mod am_codec;
pub mod builtins;
mod conflict_scan;
mod contract;
pub mod object_adapter;
mod object_ops;
mod schema_parse;
pub mod service_layout;
pub mod task_adapter;

#[cfg(test)]
mod tests;

pub use builtins::{builtin_object_adapters, PHASE2_BUILTIN_OBJECT_TYPES};
pub use contract::{
    AdapterRegistration, CanonicalPayload, ConflictSet, ContentMode, ContractError, CrdtMutation,
    CrdtTypeAdapter, DeletionModel, DocKey, DocSchema, FieldKind, PropField, ReferenceDecl,
    ServiceFieldsDecl, SyncFamily, TransitionDecl,
};
pub use object_adapter::ObjectTypeAdapter;
pub use service_layout::{ResolutionEntry, SERVICE_NAMESPACE, SERVICE_SCHEMA_VERSION};
pub use task_adapter::TaskCrdtAdapter;
