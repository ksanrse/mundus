use crate::am_codec::{am_err, maybe_submap, read_value};
use crate::contract::{ConflictSet, ContractError, DocSchema};
use crate::object_ops::{includes, is_prop_excluded, PAYLOAD_KEY};
use crate::service_layout::SERVICE_NAMESPACE;
use automerge::{AutoCommit, ObjId, ReadDoc, ROOT};
use serde_json::Value;

pub fn collect_conflict_sets(
    doc: &AutoCommit,
    root: &ObjId,
    schema: &DocSchema,
    field_exclusions: &[String],
) -> Result<Vec<ConflictSet>, ContractError> {
    let mut out = Vec::new();
    let mut push_if_conflict = |unit: String, variants: Vec<Value>| -> Result<(), ContractError> {
        let mut uniq: Vec<Value> = Vec::new();
        for v in variants {
            if !uniq.contains(&v) {
                uniq.push(v);
            }
        }
        if uniq.len() > 1 {
            out.push(ConflictSet::new(unit, uniq)?);
        }
        Ok(())
    };

    let payloads = doc.get_all(&ROOT, PAYLOAD_KEY).map_err(am_err)?;
    if payloads.len() > 1 {
        let mut variants = Vec::with_capacity(payloads.len());
        for (v, id) in &payloads {
            variants.push(read_value(doc, v, id)?);
        }
        push_if_conflict("$payload".to_string(), variants)?;
    }

    let svcs = doc.get_all(&ROOT, SERVICE_NAMESPACE).map_err(am_err)?;
    if svcs.len() > 1 {
        let mut variants = Vec::with_capacity(svcs.len());
        for (v, id) in &svcs {
            variants.push(read_value(doc, v, id)?);
        }
        push_if_conflict("$_service".to_string(), variants)?;
    }

    let mut units: Vec<(String, ObjId, String)> = Vec::new();
    if includes(schema, "title") {
        units.push(("title".into(), root.clone(), "title".into()));
    }
    if includes(schema, "content") {
        units.push(("content".into(), root.clone(), "content".into()));
    }
    if includes(schema, "deletedAt") {
        units.push(("deletedAt".into(), root.clone(), "deletedAt".into()));
    }
    if let Some(service) = maybe_submap(doc, &ROOT, SERVICE_NAMESPACE) {
        if let Some(deletion) = maybe_submap(doc, &service, "deletion") {
            units.push(("_service.deletion.state".into(), deletion, "state".into()));
        }
    }
    if let Some(props) = maybe_submap(doc, root, "props") {
        for f in &schema.props {
            if f.kind.is_scalar() && !is_prop_excluded(field_exclusions, &f.name) {
                units.push((format!("props.{}", f.name), props.clone(), f.name.clone()));
            }
        }
    }
    if let Some(links) = maybe_submap(doc, root, "links") {
        for rel in doc.keys(&links) {
            units.push((format!("links.{rel}"), links.clone(), rel));
        }
    }

    for (unit, parent, key) in units {
        let all = doc.get_all(&parent, key.as_str()).map_err(am_err)?;
        let mut variants = Vec::with_capacity(all.len());
        for (v, id) in &all {
            variants.push(read_value(doc, v, id)?);
        }
        push_if_conflict(unit, variants)?;
    }

    Ok(out)
}
