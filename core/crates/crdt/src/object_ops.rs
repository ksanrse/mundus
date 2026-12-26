use crate::am_codec::{
    am_err, maybe_submap, read_str, read_value, submap, write_field, write_open_value,
};
use crate::contract::{
    AdapterRegistration, CanonicalPayload, ContractError, CrdtMutation, DocSchema,
};
use crate::service_layout::{
    check_service_version, init_service_area, write_deletion_intent, write_field_intent,
    write_resolution, write_restore_deletion, ResolutionEntry,
};
use automerge::transaction::Transactable;
use automerge::{AutoCommit, ObjId, ObjType, ReadDoc, Value as AmValue, ROOT};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const PAYLOAD_KEY: &str = "payload";

pub fn includes(schema: &DocSchema, field: &str) -> bool {
    schema.envelope.iter().any(|f| f == field)
}

pub fn is_prop_excluded(field_exclusions: &[String], prop_name: &str) -> bool {
    let path = format!("props.{prop_name}");
    field_exclusions
        .iter()
        .any(|e| e == &path || e == prop_name)
}

pub fn seed_doc(
    doc: &mut AutoCommit,
    reg: &AdapterRegistration,
    schema: &DocSchema,
    field_exclusions: &[String],
    additional_properties: bool,
    canonical: &CanonicalPayload,
) -> Result<(), ContractError> {
    let root = doc
        .put_object(&ROOT, PAYLOAD_KEY, ObjType::Map)
        .map_err(am_err)?;
    doc.put(&root, "typeId", reg.type_id.as_str())
        .map_err(am_err)?;
    doc.put(&root, "typeVersion", reg.type_version.as_str())
        .map_err(am_err)?;
    doc.put(&root, "schemaHash", reg.schema_hash.as_str())
        .map_err(am_err)?;

    if includes(schema, "title") {
        doc.put(&root, "title", canonical.title.as_str())
            .map_err(am_err)?;
    }
    if includes(schema, "content") {
        let s = serde_json::to_string(&canonical.content_json)
            .map_err(|e| ContractError::Serialization(e.to_string()))?;
        doc.put(&root, "content", s.as_str()).map_err(am_err)?;
    }
    if includes(schema, "props") {
        let props = doc
            .put_object(&root, "props", ObjType::Map)
            .map_err(am_err)?;
        let empty = Map::new();
        let src = canonical.props_json.as_object().unwrap_or(&empty);
        for f in &schema.props {
            if is_prop_excluded(field_exclusions, &f.name) {
                continue;
            }
            if let Some(v) = src.get(&f.name).or(f.default.as_ref()) {
                write_field(doc, &props, &f.name, &f.kind, v)?;
            }
        }
        if additional_properties {
            for (k, v) in src {
                if !is_prop_excluded(field_exclusions, k)
                    && !schema.props.iter().any(|f| f.name == *k)
                {
                    write_open_value(doc, &props, k, v)?;
                }
            }
        }
    }
    if includes(schema, "links") {
        let links = doc
            .put_object(&root, "links", ObjType::Map)
            .map_err(am_err)?;
        for (rel, targets) in &canonical.links {
            let m = doc
                .put_object(&links, rel.as_str(), ObjType::Map)
                .map_err(am_err)?;
            for t in targets {
                doc.put(&m, t.as_str(), true).map_err(am_err)?;
            }
        }
    }
    if includes(schema, "createdAt") {
        doc.put(&root, "createdAt", canonical.created_at.as_str())
            .map_err(am_err)?;
    }
    if includes(schema, "updatedAt") {
        doc.put(&root, "updatedAt", canonical.updated_at.as_str())
            .map_err(am_err)?;
    }
    if includes(schema, "deletedAt") {
        if let Some(d) = &canonical.deleted_at {
            doc.put(&root, "deletedAt", d.as_str()).map_err(am_err)?;
        }
    }

    init_service_area(doc, canonical.deleted_at.as_deref())?;
    Ok(())
}

pub fn apply_doc_mutation(
    doc: &mut AutoCommit,
    root: &ObjId,
    schema: &DocSchema,
    field_exclusions: &[String],
    additional_properties: bool,
    mutation: &CrdtMutation,
) -> Result<(), ContractError> {
    check_service_version(doc)?;

    match mutation {
        CrdtMutation::SetTitle(t) => {
            if includes(schema, "title") {
                doc.put(root, "title", t.as_str()).map_err(am_err)?;
            }
        }
        CrdtMutation::SetProp { name, value } => {
            if includes(schema, "props") && !is_prop_excluded(field_exclusions, name) {
                let props = submap(doc, root, "props")?;
                if let Some(field) = schema.props.iter().find(|f| f.name == *name) {
                    write_field(doc, &props, name, &field.kind, value)?;
                } else if additional_properties {
                    write_open_value(doc, &props, name, value)?;
                } else {
                    return Err(ContractError::InvalidMutation(format!(
                        "unknown prop {name}"
                    )));
                }
            }
        }
        CrdtMutation::SetContent(v) => {
            if includes(schema, "content") {
                let s = serde_json::to_string(v)
                    .map_err(|e| ContractError::Serialization(e.to_string()))?;
                doc.put(root, "content", s.as_str()).map_err(am_err)?;
            }
        }
        CrdtMutation::SetUpdatedAt(ts) => {
            if includes(schema, "updatedAt") {
                doc.put(root, "updatedAt", ts.as_str()).map_err(am_err)?;
            }
        }
        CrdtMutation::SetDeletedAt(d) => {
            if includes(schema, "deletedAt") {
                match d {
                    Some(s) => {
                        doc.put(root, "deletedAt", s.as_str()).map_err(am_err)?;
                    }
                    None => {
                        if doc.get(root, "deletedAt").map_err(am_err)?.is_some() {
                            doc.delete(root, "deletedAt").map_err(am_err)?;
                        }
                    }
                }
            }
        }
        CrdtMutation::SetDeletionIntent {
            state,
            deleted_at,
            actor,
            at,
            reason,
        } => {
            write_deletion_intent(doc, state, deleted_at.as_deref(), actor, at, reason)?;
            if includes(schema, "deletedAt") {
                if let Some(ts) = deleted_at {
                    doc.put(root, "deletedAt", ts.as_str()).map_err(am_err)?;
                }
            }
        }
        CrdtMutation::RestoreDeletion { restored_at } => {
            write_restore_deletion(doc, restored_at)?;
            if includes(schema, "deletedAt")
                && doc.get(root, "deletedAt").map_err(am_err)?.is_some()
            {
                doc.delete(root, "deletedAt").map_err(am_err)?;
            }
        }
        CrdtMutation::SetFieldIntent {
            unit_path,
            intent,
            actor,
            at,
            status,
        } => {
            write_field_intent(doc, unit_path, intent, actor, at, status)?;
        }
        CrdtMutation::ResolveConflict {
            conflict_digest,
            resolution_id,
            intent_id,
            seen_variant_digests,
            choice,
            actor,
            at,
        } => {
            write_resolution(
                doc,
                conflict_digest,
                &ResolutionEntry {
                    resolution_id: resolution_id.clone(),
                    intent_id: intent_id.clone(),
                    seen_variant_digests: seen_variant_digests.clone(),
                    choice: choice.clone(),
                    actor: actor.clone(),
                    at: at.clone(),
                },
            )?;
        }
        CrdtMutation::AddLink { rel, target } => {
            if includes(schema, "links") {
                let links = submap(doc, root, "links")?;
                let m = submap(doc, &links, rel)?;
                doc.put(&m, target.as_str(), true).map_err(am_err)?;
            }
        }
        CrdtMutation::RemoveLink { rel, target } => {
            if includes(schema, "links") {
                if let Some(links) = maybe_submap(doc, root, "links") {
                    if let Some(m) = maybe_submap(doc, &links, rel) {
                        if doc.get(&m, target.as_str()).map_err(am_err)?.is_some() {
                            doc.delete(&m, target.as_str()).map_err(am_err)?;
                        }
                    }
                }
            }
        }
        CrdtMutation::SetUsageProp { .. } => {
            return Err(ContractError::InvalidMutation(
                "SetUsageProp is only valid for sequenced usage adapters".to_string(),
            ));
        }
    }
    Ok(())
}

pub fn project_doc(
    doc: &AutoCommit,
    root: &ObjId,
    schema: &DocSchema,
    object_id: &str,
    type_id: &str,
    type_version: &str,
) -> Result<CanonicalPayload, ContractError> {
    let title = if includes(schema, "title") {
        read_str(doc, root, "title")?.unwrap_or_default()
    } else {
        String::new()
    };
    let content_json = if includes(schema, "content") {
        match read_str(doc, root, "content")? {
            Some(s) => {
                serde_json::from_str(&s).map_err(|e| ContractError::Serialization(e.to_string()))?
            }
            None => json!({}),
        }
    } else {
        json!({})
    };
    let mut props_json = Value::Object(Map::new());
    if includes(schema, "props") {
        if let Some(props) = maybe_submap(doc, root, "props") {
            props_json = read_value(doc, &AmValue::Object(ObjType::Map), &props)?;
        }
    }
    let mut links = BTreeMap::new();
    if includes(schema, "links") {
        if let Some(l) = maybe_submap(doc, root, "links") {
            for rel in doc.keys(&l) {
                if let Some(m) = maybe_submap(doc, &l, &rel) {
                    let mut targets = Vec::new();
                    for t in doc.keys(&m) {
                        if doc.get(&m, t.clone()).map_err(am_err)?.is_some() {
                            targets.push(t);
                        }
                    }
                    links.insert(rel, targets);
                }
            }
        }
    }
    let created_at = if includes(schema, "createdAt") {
        read_str(doc, root, "createdAt")?.unwrap_or_default()
    } else {
        String::new()
    };
    let updated_at = if includes(schema, "updatedAt") {
        read_str(doc, root, "updatedAt")?.unwrap_or_default()
    } else {
        String::new()
    };
    let deleted_at = if includes(schema, "deletedAt") {
        read_str(doc, root, "deletedAt")?
    } else {
        None
    };

    Ok(CanonicalPayload {
        id: object_id.to_string(),
        type_id: type_id.to_string(),
        type_version: type_version.to_string(),
        title,
        content_json,
        props_json,
        links,
        created_at,
        updated_at,
        deleted_at,
    })
}
