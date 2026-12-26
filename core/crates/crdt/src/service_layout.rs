use crate::am_codec::{am_err, maybe_submap, read_str, read_value, submap};
use crate::contract::{ContractError, ServiceFieldsDecl};
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ObjId, ObjType, ReadDoc, ScalarValue, Value as AmValue, ROOT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const SERVICE_NAMESPACE: &str = "_service";
pub const SERVICE_SCHEMA_VERSION: &str = "mundus-crdt-service/v1";

pub fn default_service_fields_decl() -> ServiceFieldsDecl {
    ServiceFieldsDecl {
        schema_version: SERVICE_SCHEMA_VERSION.to_string(),
        namespace: SERVICE_NAMESPACE.to_string(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionEntry {
    pub resolution_id: String,
    pub intent_id: String,
    pub seen_variant_digests: Vec<String>,
    pub choice: String,
    pub actor: String,
    pub at: String,
}

/// Initializes the fixed `_service` v1 layout outside user props.
/// Per v10 strict-local verdict, there is NO `dangling` zone.
pub fn init_service_area(
    doc: &mut AutoCommit,
    deleted_at: Option<&str>,
) -> Result<(), ContractError> {
    let service = doc
        .put_object(&ROOT, SERVICE_NAMESPACE, ObjType::Map)
        .map_err(am_err)?;
    doc.put(&service, "schemaVersion", SERVICE_SCHEMA_VERSION)
        .map_err(am_err)?;

    let deletion = doc
        .put_object(&service, "deletion", ObjType::Map)
        .map_err(am_err)?;
    let (state, del_val) = match deleted_at {
        Some(ts) => ("delete_requested", ScalarValue::Str(ts.into())),
        None => ("alive", ScalarValue::Null),
    };
    doc.put(&deletion, "state", state).map_err(am_err)?;
    doc.put(&deletion, "deletedAt", del_val).map_err(am_err)?;
    doc.put(&deletion, "intent", ScalarValue::Null)
        .map_err(am_err)?;
    doc.put(&deletion, "restoredAt", ScalarValue::Null)
        .map_err(am_err)?;

    doc.put_object(&service, "fieldIntents", ObjType::Map)
        .map_err(am_err)?;
    doc.put_object(&service, "resolution", ObjType::Map)
        .map_err(am_err)?;
    Ok(())
}

pub fn check_service_version(doc: &AutoCommit) -> Result<(), ContractError> {
    let Some(service) = maybe_submap(doc, &ROOT, SERVICE_NAMESPACE) else {
        return Ok(());
    };
    match read_str(doc, &service, "schemaVersion")? {
        Some(v) if v == SERVICE_SCHEMA_VERSION => Ok(()),
        Some(other) => Err(ContractError::UnsupportedServiceVersion(other)),
        None => Err(ContractError::UnsupportedServiceVersion(
            "missing schemaVersion".to_string(),
        )),
    }
}

pub fn ensure_service_root(doc: &mut AutoCommit) -> Result<ObjId, ContractError> {
    check_service_version(doc)?;
    let service = submap(doc, &ROOT, SERVICE_NAMESPACE)?;
    if read_str(doc, &service, "schemaVersion")?.is_none() {
        doc.put(&service, "schemaVersion", SERVICE_SCHEMA_VERSION)
            .map_err(am_err)?;
    }
    Ok(service)
}

pub fn write_deletion_intent(
    doc: &mut AutoCommit,
    state: &str,
    deleted_at: Option<&str>,
    actor: &str,
    at: &str,
    reason: &str,
) -> Result<(), ContractError> {
    if state != "alive" && state != "delete_requested" {
        return Err(ContractError::InvalidMutation(format!(
            "invalid deletion state {state:?}; hard delete is forbidden"
        )));
    }
    let service = ensure_service_root(doc)?;
    let deletion = submap(doc, &service, "deletion")?;
    doc.put(&deletion, "state", state).map_err(am_err)?;
    match deleted_at {
        Some(ts) => doc.put(&deletion, "deletedAt", ts).map_err(am_err)?,
        None => doc
            .put(&deletion, "deletedAt", ScalarValue::Null)
            .map_err(am_err)?,
    }
    let intent = submap(doc, &deletion, "intent")?;
    doc.put(&intent, "actor", actor).map_err(am_err)?;
    doc.put(&intent, "at", at).map_err(am_err)?;
    doc.put(&intent, "reason", reason).map_err(am_err)?;
    Ok(())
}

pub fn write_restore_deletion(
    doc: &mut AutoCommit,
    restored_at: &str,
) -> Result<(), ContractError> {
    let service = ensure_service_root(doc)?;
    let deletion = submap(doc, &service, "deletion")?;
    doc.put(&deletion, "state", "alive").map_err(am_err)?;
    doc.put(&deletion, "deletedAt", ScalarValue::Null)
        .map_err(am_err)?;
    doc.put(&deletion, "restoredAt", restored_at)
        .map_err(am_err)?;
    Ok(())
}

pub fn write_field_intent(
    doc: &mut AutoCommit,
    unit_path: &str,
    intent: &str,
    actor: &str,
    at: &str,
    status: &str,
) -> Result<(), ContractError> {
    if status != "open" && status != "applied" {
        return Err(ContractError::InvalidMutation(format!(
            "invalid fieldIntent status {status:?}"
        )));
    }
    let service = ensure_service_root(doc)?;
    let intents = submap(doc, &service, "fieldIntents")?;
    let entry = submap(doc, &intents, unit_path)?;
    doc.put(&entry, "intent", intent).map_err(am_err)?;
    doc.put(&entry, "actor", actor).map_err(am_err)?;
    doc.put(&entry, "at", at).map_err(am_err)?;
    doc.put(&entry, "status", status).map_err(am_err)?;
    Ok(())
}

pub fn write_resolution(
    doc: &mut AutoCommit,
    conflict_digest: &str,
    entry: &ResolutionEntry,
) -> Result<(), ContractError> {
    if entry.intent_id.trim().is_empty() {
        return Err(ContractError::InvalidMutation(
            "resolution requires non-empty intentId".to_string(),
        ));
    }
    if entry.seen_variant_digests.is_empty() {
        return Err(ContractError::InvalidMutation(
            "resolution requires non-empty seenVariantDigests".to_string(),
        ));
    }
    if entry.resolution_id.trim().is_empty() {
        return Err(ContractError::InvalidMutation(
            "resolution requires non-empty resolutionId".to_string(),
        ));
    }
    let service = ensure_service_root(doc)?;
    let resolution = submap(doc, &service, "resolution")?;
    let list_id = match doc.get(&resolution, conflict_digest).map_err(am_err)? {
        Some((AmValue::Object(ObjType::List), id)) => id,
        _ => doc
            .put_object(&resolution, conflict_digest, ObjType::List)
            .map_err(am_err)?,
    };

    // Idempotent on retry: avoid duplicating the same resolutionId.
    let len = doc.length(&list_id);
    for i in 0..len {
        if let Some((AmValue::Object(ObjType::Map), item_id)) =
            doc.get(&list_id, i).map_err(am_err)?
        {
            if read_str(doc, &item_id, "resolutionId")?.as_deref() == Some(&entry.resolution_id) {
                return Ok(());
            }
        }
    }

    let item = doc
        .insert_object(&list_id, len, ObjType::Map)
        .map_err(am_err)?;
    doc.put(&item, "resolutionId", entry.resolution_id.as_str())
        .map_err(am_err)?;
    doc.put(&item, "intentId", entry.intent_id.as_str())
        .map_err(am_err)?;
    let seen = doc
        .put_object(&item, "seenVariantDigests", ObjType::List)
        .map_err(am_err)?;
    for (idx, digest) in entry.seen_variant_digests.iter().enumerate() {
        doc.insert(&seen, idx, digest.as_str()).map_err(am_err)?;
    }
    doc.put(&item, "choice", entry.choice.as_str())
        .map_err(am_err)?;
    doc.put(&item, "actor", entry.actor.as_str())
        .map_err(am_err)?;
    doc.put(&item, "at", entry.at.as_str()).map_err(am_err)?;
    Ok(())
}

pub fn read_service_area(doc: &AutoCommit) -> Result<Value, ContractError> {
    match maybe_submap(doc, &ROOT, SERVICE_NAMESPACE) {
        Some(s) => read_value(doc, &AmValue::Object(ObjType::Map), &s),
        None => Ok(json!({})),
    }
}
