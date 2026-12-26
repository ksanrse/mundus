use crate::contract::{ContentMode, ContractError, FieldKind, PropField, ReferenceDecl};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const RICHTEXT_TYPES: [&str; 6] = [
    "core.note",
    "core.project",
    "core.tag",
    "core.person",
    "core.time-entry",
    "core.book",
];

pub const RICHTEXT_MEDIA_TYPE: &str = "application/vnd.kosmos.richtext+json";

/// Resolves an alias using the explicit alias table only.
/// Never performs name-based legacy->core auto-mapping (e.g. `workout_obj` != `core.workout`).
pub fn resolve_alias(type_id: &str, alias_map: &BTreeMap<String, String>) -> String {
    alias_map
        .get(type_id)
        .cloned()
        .unwrap_or_else(|| type_id.to_string())
}

/// Security gate for `syncPolicy` (default deny when missing or unclear).
pub fn parse_sync_policy(
    type_id: &str,
    raw: &str,
) -> Result<(Vec<String>, Vec<String>), ContractError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ContractError::SyncPolicyBlocked {
            type_id: type_id.to_string(),
            reason: "missing syncPolicy".to_string(),
        });
    }
    let policy: Value =
        serde_json::from_str(trimmed).map_err(|e| ContractError::SyncPolicyBlocked {
            type_id: type_id.to_string(),
            reason: format!("invalid syncPolicy JSON: {e}"),
        })?;
    let obj = policy
        .as_object()
        .ok_or_else(|| ContractError::SyncPolicyBlocked {
            type_id: type_id.to_string(),
            reason: "syncPolicy must be a JSON object".to_string(),
        })?;

    let scope = obj
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if scope != "shared" && scope != "sync" {
        return Err(ContractError::SyncPolicyBlocked {
            type_id: type_id.to_string(),
            reason: format!("syncPolicy scope {scope:?} is not shared"),
        });
    }

    if type_id == "blocklist_obj" || type_id.ends_with(".blocklist_obj") {
        let verified = obj
            .get("verified")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || obj
                .get("allowlisted")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if !verified {
            return Err(ContractError::SyncPolicyBlocked {
                type_id: type_id.to_string(),
                reason: "blocklist_obj requires explicit verified/allowlisted syncPolicy"
                    .to_string(),
            });
        }
    }

    let include: Vec<String> = obj
        .get("include")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if include.is_empty() {
        return Err(ContractError::SyncPolicyBlocked {
            type_id: type_id.to_string(),
            reason: "syncPolicy.include must be a non-empty array".to_string(),
        });
    }

    let exclude: Vec<String> = obj
        .get("exclude")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    Ok((include, exclude))
}

pub fn detect_content_mode(type_id: &str, content_contract_raw: &str) -> ContentMode {
    if RICHTEXT_TYPES.contains(&type_id) {
        return ContentMode::Atomic;
    }
    if let Ok(v) = serde_json::from_str::<Value>(content_contract_raw) {
        if v.get("mediaType").and_then(Value::as_str) == Some(RICHTEXT_MEDIA_TYPE) {
            return ContentMode::Atomic;
        }
    }
    ContentMode::Atomic
}

pub fn kind_of(prop: &Value) -> Result<FieldKind, ContractError> {
    match prop.get("type") {
        Some(Value::String(s)) => match s.as_str() {
            "string" => Ok(FieldKind::Str),
            "integer" => Ok(FieldKind::Int),
            "number" => Ok(FieldKind::Float),
            "boolean" => Ok(FieldKind::Bool),
            "array" => {
                let items = prop.get("items").cloned().unwrap_or_else(|| json!({}));
                Ok(FieldKind::List(Box::new(kind_of(&items)?)))
            }
            "object" => Ok(FieldKind::Map),
            other => Err(ContractError::InvalidSchema(format!(
                "unsupported schema type {other:?}"
            ))),
        },
        Some(Value::Array(types)) => {
            let non_null: Vec<&Value> = types
                .iter()
                .filter(|t| t.as_str() != Some("null"))
                .collect();
            let has_null = types.iter().any(|t| t.as_str() == Some("null"));
            if has_null && non_null.len() == 1 {
                let mut inner = serde_json::Map::new();
                inner.insert("type".to_string(), non_null[0].clone());
                if let Some(items) = prop.get("items") {
                    inner.insert("items".to_string(), items.clone());
                }
                Ok(FieldKind::Null(Box::new(kind_of(&Value::Object(inner))?)))
            } else {
                Err(ContractError::InvalidSchema(
                    "unsupported type union".to_string(),
                ))
            }
        }
        None => {
            if prop.get("enum").is_some() {
                Ok(FieldKind::Str)
            } else {
                Err(ContractError::InvalidSchema(
                    "property without type or enum".to_string(),
                ))
            }
        }
        _ => Err(ContractError::InvalidSchema(
            "malformed type keyword".to_string(),
        )),
    }
}

pub struct ParsedSchema {
    pub props: Vec<PropField>,
    pub additional_properties: bool,
    pub required: Vec<String>,
}

pub fn parse_prop_fields(schema_raw: &str) -> Result<ParsedSchema, ContractError> {
    let schema: Value = serde_json::from_str(schema_raw)
        .map_err(|e| ContractError::InvalidSchema(format!("invalid schema_json: {e}")))?;
    let empty_props = serde_json::Map::new();
    let props_obj = match schema.get("properties") {
        None => &empty_props,
        Some(v) => v.as_object().ok_or_else(|| {
            ContractError::InvalidSchema("schema.properties must be an object".into())
        })?,
    };
    let mut props = Vec::with_capacity(props_obj.len());
    for (name, p) in props_obj {
        props.push(PropField {
            name: name.clone(),
            kind: kind_of(p)?,
            default: p.get("default").cloned(),
        });
    }
    let additional_properties = schema
        .get("additionalProperties")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Ok(ParsedSchema {
        props,
        additional_properties,
        required,
    })
}

pub fn parse_references(raw: &str) -> Result<Vec<ReferenceDecl>, ContractError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let val: Value = serde_json::from_str(trimmed)
        .map_err(|e| ContractError::InvalidSchema(format!("invalid relations_json: {e}")))?;
    let Some(arr) = val.as_array() else {
        return Ok(Vec::new());
    };
    let mut refs = Vec::with_capacity(arr.len());
    for r in arr {
        refs.push(ReferenceDecl {
            rel_type: r
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            target_type_id: r
                .get("targetTypeId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            min: r.get("min").and_then(Value::as_u64),
            max: r.get("max").and_then(Value::as_u64),
            props_path: r.get("path").and_then(Value::as_str).map(str::to_owned),
        });
    }
    Ok(refs)
}

pub fn validate_props(
    props: &Value,
    fields: &[PropField],
    required: &[String],
    additional_properties: bool,
) -> Result<(), ContractError> {
    let obj = props
        .as_object()
        .ok_or_else(|| ContractError::ValidationFailed("props must be a JSON object".into()))?;
    if !additional_properties {
        for key in obj.keys() {
            if !fields.iter().any(|f| f.name == *key) {
                return Err(ContractError::ValidationFailed(format!(
                    "unknown prop {key:?} with additionalProperties=false"
                )));
            }
        }
    }
    for req in required {
        if !obj.contains_key(req) {
            return Err(ContractError::ValidationFailed(format!(
                "missing required prop {req:?}"
            )));
        }
    }
    for (k, v) in obj {
        if let Some(field) = fields.iter().find(|f| f.name == *k) {
            validate_kind(k, &field.kind, v)?;
        }
    }
    Ok(())
}

fn validate_kind(name: &str, kind: &FieldKind, v: &Value) -> Result<(), ContractError> {
    let ok = match kind {
        FieldKind::Str => v.is_string(),
        FieldKind::Int => v.is_i64(),
        FieldKind::Float => v.is_number(),
        FieldKind::Bool => v.is_boolean(),
        FieldKind::Null(inner) => v.is_null() || validate_kind(name, inner, v).is_ok(),
        FieldKind::List(_) => v.is_array(),
        FieldKind::Map => v.is_object(),
    };
    if ok {
        Ok(())
    } else {
        Err(ContractError::ValidationFailed(format!(
            "prop {name:?} has invalid type"
        )))
    }
}
