use crate::contract::{ContractError, FieldKind};
use automerge::transaction::Transactable;
use automerge::{ActorId, AutoCommit, ObjId, ObjType, ReadDoc, ScalarValue, Value as AmValue};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub fn am_err(e: impl std::fmt::Display) -> ContractError {
    ContractError::Automerge(e.to_string())
}

pub fn actor_id_from_str(actor: &str) -> ActorId {
    let digest = Sha256::digest(actor.as_bytes());
    ActorId::from(&digest[..16])
}

pub fn submap(doc: &mut AutoCommit, root: &ObjId, key: &str) -> Result<ObjId, ContractError> {
    if let Some((AmValue::Object(ObjType::Map), id)) = doc.get(root, key).map_err(am_err)? {
        return Ok(id);
    }
    doc.put_object(root, key, ObjType::Map).map_err(am_err)
}

pub fn maybe_submap(doc: &AutoCommit, root: &ObjId, key: &str) -> Option<ObjId> {
    match doc.get(root, key).ok()? {
        Some((AmValue::Object(ObjType::Map), id)) => Some(id),
        _ => None,
    }
}

pub fn scalar_to_json(s: &ScalarValue) -> Value {
    match s {
        ScalarValue::Str(v) => Value::String(v.to_string()),
        ScalarValue::Int(v) => json!(v),
        ScalarValue::Uint(v) => json!(v),
        ScalarValue::F64(v) => json!(v),
        ScalarValue::Boolean(v) => json!(v),
        ScalarValue::Timestamp(v) => json!(v),
        ScalarValue::Null => Value::Null,
        ScalarValue::Bytes(v) => Value::String(format!("bytes:{}", v.len())),
        other => Value::String(format!("scalar:{other:?}")),
    }
}

pub fn scalar_str(s: &ScalarValue) -> String {
    match s {
        ScalarValue::Str(v) => v.to_string(),
        other => format!("{other:?}"),
    }
}

pub fn read_value(doc: &AutoCommit, v: &AmValue, id: &ObjId) -> Result<Value, ContractError> {
    match v {
        AmValue::Scalar(s) => Ok(scalar_to_json(s)),
        AmValue::Object(ObjType::Map) => {
            let mut m = Map::new();
            for k in doc.keys(id) {
                if let Some((v2, id2)) = doc.get(id, k.clone()).map_err(am_err)? {
                    m.insert(k, read_value(doc, &v2, &id2)?);
                }
            }
            Ok(Value::Object(m))
        }
        AmValue::Object(ObjType::List) => {
            let mut arr = Vec::new();
            for i in 0..doc.length(id) {
                if let Some((v2, id2)) = doc.get(id, i).map_err(am_err)? {
                    arr.push(read_value(doc, &v2, &id2)?);
                }
            }
            Ok(Value::Array(arr))
        }
        AmValue::Object(other) => Err(ContractError::Automerge(format!(
            "unsupported automerge object type {other:?}"
        ))),
    }
}

pub fn read_str(
    doc: &AutoCommit,
    parent: &ObjId,
    key: &str,
) -> Result<Option<String>, ContractError> {
    match doc.get(parent, key).map_err(am_err)? {
        None => Ok(None),
        Some((AmValue::Scalar(s), _)) if matches!(s.as_ref(), ScalarValue::Null) => Ok(None),
        Some((AmValue::Scalar(s), _)) => Ok(Some(scalar_str(&s))),
        Some(_) => Err(ContractError::Automerge(format!(
            "expected scalar at {key}"
        ))),
    }
}

pub fn write_field(
    doc: &mut AutoCommit,
    parent: &ObjId,
    name: &str,
    kind: &FieldKind,
    v: &Value,
) -> Result<(), ContractError> {
    match kind {
        FieldKind::Str => {
            let s = v.as_str().ok_or_else(|| {
                ContractError::ValidationFailed(format!("prop {name} must be string"))
            })?;
            doc.put(parent, name, s).map_err(am_err)?;
        }
        FieldKind::Int => {
            let i = v.as_i64().ok_or_else(|| {
                ContractError::ValidationFailed(format!("prop {name} must be integer"))
            })?;
            doc.put(parent, name, i).map_err(am_err)?;
        }
        FieldKind::Float => {
            let f = v.as_f64().ok_or_else(|| {
                ContractError::ValidationFailed(format!("prop {name} must be number"))
            })?;
            doc.put(parent, name, f).map_err(am_err)?;
        }
        FieldKind::Bool => {
            let b = v.as_bool().ok_or_else(|| {
                ContractError::ValidationFailed(format!("prop {name} must be boolean"))
            })?;
            doc.put(parent, name, b).map_err(am_err)?;
        }
        FieldKind::Null(inner) => {
            if v.is_null() {
                doc.put(parent, name, ScalarValue::Null).map_err(am_err)?;
            } else {
                write_field(doc, parent, name, inner, v)?;
            }
        }
        FieldKind::List(inner) => {
            if doc.get(parent, name).map_err(am_err)?.is_some() {
                doc.delete(parent, name).map_err(am_err)?;
            }
            let arr = v.as_array().ok_or_else(|| {
                ContractError::ValidationFailed(format!("prop {name} must be array"))
            })?;
            let list = doc
                .put_object(parent, name, ObjType::List)
                .map_err(am_err)?;
            for (i, item) in arr.iter().enumerate() {
                write_list_item(doc, &list, i, inner, item, name)?;
            }
        }
        FieldKind::Map => {
            if doc.get(parent, name).map_err(am_err)?.is_some() {
                doc.delete(parent, name).map_err(am_err)?;
            }
            let m = doc.put_object(parent, name, ObjType::Map).map_err(am_err)?;
            let obj = v.as_object().ok_or_else(|| {
                ContractError::ValidationFailed(format!("prop {name} must be object"))
            })?;
            for (k, val) in obj {
                write_open_value(doc, &m, k, val)?;
            }
        }
    }
    Ok(())
}

fn write_list_item(
    doc: &mut AutoCommit,
    list: &ObjId,
    idx: usize,
    inner: &FieldKind,
    item: &Value,
    prop_name: &str,
) -> Result<(), ContractError> {
    match inner {
        FieldKind::Str => {
            let s = item.as_str().ok_or_else(|| {
                ContractError::ValidationFailed(format!("list item in {prop_name} must be string"))
            })?;
            doc.insert(list, idx, s).map_err(am_err)?;
        }
        FieldKind::Int => {
            let n = item.as_i64().ok_or_else(|| {
                ContractError::ValidationFailed(format!("list item in {prop_name} must be integer"))
            })?;
            doc.insert(list, idx, n).map_err(am_err)?;
        }
        FieldKind::Float => {
            let n = item.as_f64().ok_or_else(|| {
                ContractError::ValidationFailed(format!("list item in {prop_name} must be number"))
            })?;
            doc.insert(list, idx, n).map_err(am_err)?;
        }
        FieldKind::Bool => {
            let b = item.as_bool().ok_or_else(|| {
                ContractError::ValidationFailed(format!("list item in {prop_name} must be boolean"))
            })?;
            doc.insert(list, idx, b).map_err(am_err)?;
        }
        FieldKind::Map => {
            let obj = item.as_object().ok_or_else(|| {
                ContractError::ValidationFailed(format!("list item in {prop_name} must be object"))
            })?;
            let m = doc.insert_object(list, idx, ObjType::Map).map_err(am_err)?;
            for (k, v) in obj {
                write_open_value(doc, &m, k, v)?;
            }
        }
        FieldKind::Null(_) | FieldKind::List(_) => {
            insert_open_value(doc, list, idx, item)?;
        }
    }
    Ok(())
}

pub fn write_open_value(
    doc: &mut AutoCommit,
    parent: &ObjId,
    key: &str,
    v: &Value,
) -> Result<(), ContractError> {
    match v {
        Value::Null => {
            doc.put(parent, key, ScalarValue::Null).map_err(am_err)?;
        }
        Value::Bool(b) => {
            doc.put(parent, key, *b).map_err(am_err)?;
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                doc.put(parent, key, i).map_err(am_err)?;
            } else {
                let f = n
                    .as_f64()
                    .ok_or_else(|| ContractError::Serialization("invalid JSON number".into()))?;
                doc.put(parent, key, f).map_err(am_err)?;
            }
        }
        Value::String(s) => {
            doc.put(parent, key, s.as_str()).map_err(am_err)?;
        }
        Value::Array(arr) => {
            let list = doc.put_object(parent, key, ObjType::List).map_err(am_err)?;
            for (i, item) in arr.iter().enumerate() {
                insert_open_value(doc, &list, i, item)?;
            }
        }
        Value::Object(o) => {
            let m = doc.put_object(parent, key, ObjType::Map).map_err(am_err)?;
            for (k2, v2) in o {
                write_open_value(doc, &m, k2, v2)?;
            }
        }
    }
    Ok(())
}

fn insert_open_value(
    doc: &mut AutoCommit,
    list: &ObjId,
    idx: usize,
    v: &Value,
) -> Result<(), ContractError> {
    match v {
        Value::Null => {
            doc.insert(list, idx, ScalarValue::Null).map_err(am_err)?;
        }
        Value::Bool(b) => {
            doc.insert(list, idx, *b).map_err(am_err)?;
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                doc.insert(list, idx, i).map_err(am_err)?;
            } else {
                let f = n
                    .as_f64()
                    .ok_or_else(|| ContractError::Serialization("invalid JSON number".into()))?;
                doc.insert(list, idx, f).map_err(am_err)?;
            }
        }
        Value::String(s) => {
            doc.insert(list, idx, s.as_str()).map_err(am_err)?;
        }
        Value::Array(arr) => {
            let nested = doc
                .insert_object(list, idx, ObjType::List)
                .map_err(am_err)?;
            for (i, item) in arr.iter().enumerate() {
                insert_open_value(doc, &nested, i, item)?;
            }
        }
        Value::Object(o) => {
            let m = doc.insert_object(list, idx, ObjType::Map).map_err(am_err)?;
            for (k, v2) in o {
                write_open_value(doc, &m, k, v2)?;
            }
        }
    }
    Ok(())
}
