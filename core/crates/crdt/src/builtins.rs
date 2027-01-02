use crate::contract::ContractError;
use crate::object_adapter::ObjectTypeAdapter;
use domain::r#type::definitions::canonical_type_registrations;
use std::collections::BTreeMap;

pub const PHASE2_BUILTIN_OBJECT_TYPES: [&str; 13] = [
    "core.note",
    "core.project",
    "core.tag",
    "core.person",
    "core.book",
    "core.time-entry",
    "core.file",
    "core.workout",
    "core.sleep",
    "core.body-measurement",
    "core.blood-pressure",
    "core.image",
    "core.game",
];

/// Builds `ObjectTypeAdapter` instances for all Phase 2 built-in object types
/// (`M3`–`M7`) from `domain::r#type::definitions`. `core.task` (`M2`) is
/// excluded here because it uses `TaskCrdtAdapter`.
pub fn builtin_object_adapters() -> Result<Vec<ObjectTypeAdapter>, ContractError> {
    let regs = canonical_type_registrations().map_err(ContractError::InvalidSchema)?;
    let empty_aliases = BTreeMap::new();
    let mut adapters = Vec::with_capacity(PHASE2_BUILTIN_OBJECT_TYPES.len());
    for type_id in PHASE2_BUILTIN_OBJECT_TYPES {
        let reg = regs
            .iter()
            .find(|r| r.type_id == type_id)
            .ok_or_else(|| ContractError::InvalidSchema(format!("missing builtin {type_id}")))?;
        adapters.push(ObjectTypeAdapter::from_type_registration(
            reg,
            &empty_aliases,
            Vec::new(),
        )?);
    }
    Ok(adapters)
}
