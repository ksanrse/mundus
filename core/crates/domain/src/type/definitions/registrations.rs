use super::*;
use serde_json::Value;
use std::sync::OnceLock;

const DEFINITION_LITERALS: [&str; 14] = [
    CORE_TASK_DEFINITION,
    NOTE_DEFINITION,
    PROJECT_DEFINITION,
    TAG_DEFINITION,
    PERSON_DEFINITION,
    IMAGE_DEFINITION,
    TIME_ENTRY_DEFINITION,
    GAME_DEFINITION,
    BOOK_DEFINITION,
    FILE_DEFINITION,
    WORKOUT_DEFINITION,
    SLEEP_DEFINITION,
    BODY_MEASUREMENT_DEFINITION,
    BLOOD_PRESSURE_DEFINITION,
];

/// Return the current first-party registrations (cached after first parse).
pub fn canonical_type_registrations_ref() -> Result<&'static [TypeRegistration], String> {
    static CACHE: OnceLock<Result<Vec<TypeRegistration>, String>> = OnceLock::new();
    match CACHE.get_or_init(|| {
        DEFINITION_LITERALS
            .into_iter()
            .map(registration_from_literal)
            .collect()
    }) {
        Ok(list) => Ok(list.as_slice()),
        Err(err) => Err(err.clone()),
    }
}

/// Return the current first-party registrations.
pub fn canonical_type_registrations() -> Result<Vec<TypeRegistration>, String> {
    canonical_type_registrations_ref().map(|slice| slice.to_vec())
}

/// One author-declared version transition: a payload written at `from_version`
/// migrates onto `to_version`, the version of the definition that declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionTransition {
    pub type_id: String,
    pub from_version: String,
    pub to_version: String,
}

/// Author-declared version transitions of the canonical types. The author of a
/// new type version declares the previous versions it supersedes with the
/// optional `migratesFrom` array in the definition file; the migration
/// mechanism applies those transitions automatically instead of guessing.
pub fn canonical_version_transitions() -> Result<Vec<VersionTransition>, String> {
    let mut transitions = Vec::new();
    for raw in DEFINITION_LITERALS {
        transitions.extend(transitions_from_literal(raw)?);
    }
    Ok(transitions)
}

fn transitions_from_literal(raw: &str) -> Result<Vec<VersionTransition>, String> {
    let definition: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    let object = definition
        .as_object()
        .ok_or_else(|| "canonical definition must be a JSON object".to_owned())?;
    let type_id = object
        .get("typeId")
        .and_then(Value::as_str)
        .ok_or_else(|| "canonical definition field typeId must be a string".to_owned())?;
    let to_version = object
        .get("version")
        .and_then(Value::as_str)
        .ok_or_else(|| "canonical definition field version must be a string".to_owned())?;
    let Some(declared) = object.get("migratesFrom") else {
        return Ok(Vec::new());
    };
    let entries = declared
        .as_array()
        .ok_or_else(|| "canonical definition migratesFrom must be an array".to_owned())?;
    entries
        .iter()
        .map(|entry| {
            let from_version = entry.as_str().ok_or_else(|| {
                "canonical definition migratesFrom entries must be strings".to_owned()
            })?;
            Ok(VersionTransition {
                type_id: type_id.to_owned(),
                from_version: from_version.to_owned(),
                to_version: to_version.to_owned(),
            })
        })
        .collect()
}

/// Newest registered version of a canonical type. `None` for unknown types.
pub fn current_canonical_version(type_id: &str) -> Result<Option<String>, String> {
    Ok(canonical_type_registrations()?
        .iter()
        .filter(|r| r.type_id == type_id)
        .filter_map(|r| semver::Version::parse(&r.version).ok())
        .max()
        .map(|v| v.to_string()))
}

/// Whether `(type_id, version)` is a live canonical registration. Readers of
/// stored objects must accept every registered version — objects keep the
/// version they were written with.
pub fn is_canonical_version(type_id: &str, version: &str) -> bool {
    canonical_type_registrations()
        .map(|registrations| {
            registrations
                .iter()
                .any(|r| r.type_id == type_id && r.version == version)
        })
        .unwrap_or(false)
}

fn registration_from_literal(raw: &str) -> Result<TypeRegistration, String> {
    let definition: Value = serde_json::from_str(raw).map_err(|error| error.to_string())?;
    let object = definition
        .as_object()
        .ok_or_else(|| "canonical definition must be a JSON object".to_owned())?;
    let string = |field: &str| {
        object
            .get(field)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("canonical definition field {field} must be a string"))
    };
    let schema = object.get("schema").ok_or("missing schema")?;
    let ui_schema = object.get("uiSchema").ok_or("missing uiSchema")?;
    let content_contract = object
        .get("contentContract")
        .ok_or("missing contentContract")?;
    let relations = object.get("relations").ok_or("missing relations")?;
    let sync_policy = object.get("syncPolicy").ok_or("missing syncPolicy")?;
    let expected_hash = string("schemaHash")?;
    let actual_hash =
        canonical_schema_hash(schema, ui_schema, content_contract, relations, sync_policy)?;
    if actual_hash != expected_hash {
        return Err(format!(
            "frozen canonical hash mismatch for {}: expected {expected_hash}, got {actual_hash}",
            string("typeId")?
        ));
    }
    let aliases = object
        .get("aliases")
        .and_then(Value::as_array)
        .ok_or("canonical definition aliases must be an array")?
        .iter()
        .map(|alias| {
            let alias = alias
                .as_str()
                .ok_or("canonical definition alias must be a string")?;
            Ok(AliasRecord {
                alias: alias.to_owned(),
                canonical_type_id: string("typeId")?,
                created_at: string("createdAt")?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(TypeRegistration {
        type_id: string("typeId")?,
        name: string("name")?,
        schema_json: serde_json::to_string(schema).map_err(|error| error.to_string())?,
        ui_schema_json: serde_json::to_string(ui_schema).map_err(|error| error.to_string())?,
        content_contract_json: serde_json::to_string(content_contract)
            .map_err(|error| error.to_string())?,
        relations_json: serde_json::to_string(relations).map_err(|error| error.to_string())?,
        sync_policy_json: serde_json::to_string(sync_policy).map_err(|error| error.to_string())?,
        version: string("version")?,
        schema_hash: expected_hash,
        owner_kind: string("ownerKind")?,
        owner_id: object
            .get("ownerId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        status: string("status")?,
        base_type_id: object
            .get("baseTypeId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        aliases,
        created_at: string("createdAt")?,
    })
}

#[cfg(test)]
mod hash_guard_tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn an_optional_field_added_in_json_needs_no_rust_change() {
        // Evolving a type is a data edit: take the shipped definition, add an
        // optional property, recompute the frozen hash and register it through
        // the same path the builtin files use.
        let previous: Value = serde_json::from_str(GAME_DEFINITION).expect("game definition");
        let mut candidate = previous.clone();
        candidate["version"] = serde_json::json!("0.2.0");
        candidate["schema"]["properties"]["highlight"] = serde_json::json!({"type": "string"});
        let hash = canonical_schema_hash(
            &candidate["schema"],
            &candidate["uiSchema"],
            &candidate["contentContract"],
            &candidate["relations"],
            &candidate["syncPolicy"],
        )
        .expect("candidate hash");
        candidate["schemaHash"] = Value::String(hash.clone());

        let registration = registration_from_literal(&candidate.to_string())
            .expect("json-only definition registers");
        assert_eq!(registration.version, "0.2.0");
        assert_eq!(registration.schema_hash, hash);
        assert_ne!(
            hash,
            previous["schemaHash"].as_str().unwrap(),
            "hash must change"
        );
        crate::r#type::validation::check_additive_schema_change(
            &previous["schema"],
            &candidate["schema"],
        )
        .expect("adding an optional property is additive");
    }

    #[test]
    fn every_registered_type_version_has_a_frozen_schema_hash() {
        let expected: BTreeMap<String, String> = serde_json::from_str(include_str!(
            "../../../tests/fixtures/canonical_type_hashes.json"
        ))
        .expect("canonical hash fixture is valid JSON");
        let actual: BTreeMap<String, String> = canonical_type_registrations()
            .expect("canonical definitions load")
            .into_iter()
            .map(|registration| {
                (
                    format!("{}@{}", registration.type_id, registration.version),
                    registration.schema_hash,
                )
            })
            .collect();

        assert_eq!(
            actual, expected,
            "a registered canonical schema changed; ship a new type version and add its \
             hash to the fixture instead of editing an existing version"
        );
    }
}
