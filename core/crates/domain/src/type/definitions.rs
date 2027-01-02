use super::{canonical_schema_hash, AliasRecord, TypeRegistration};

// First-party type definitions are JSON files, not Rust: a schema change is a
// data change, and the frozen hash in each file (checked by
// `registration_from_literal`) is what makes an accidental edit visible.
mod registrations;

pub(crate) const BLOOD_PRESSURE_DEFINITION: &str = include_str!("definitions/blood_pressure.json");
pub(crate) const BODY_MEASUREMENT_DEFINITION: &str =
    include_str!("definitions/body_measurement.json");
pub(crate) const BOOK_DEFINITION: &str = include_str!("definitions/book.json");
pub(crate) const CORE_TASK_DEFINITION: &str = include_str!("definitions/core_task.json");
pub(crate) const FILE_DEFINITION: &str = include_str!("definitions/file.json");
pub(crate) const GAME_DEFINITION: &str = include_str!("definitions/game.json");
pub(crate) const IMAGE_DEFINITION: &str = include_str!("definitions/image.json");
pub(crate) const NOTE_DEFINITION: &str = include_str!("definitions/note.json");
pub(crate) const PERSON_DEFINITION: &str = include_str!("definitions/person.json");
pub(crate) const PROJECT_DEFINITION: &str = include_str!("definitions/project.json");
pub(crate) const SLEEP_DEFINITION: &str = include_str!("definitions/sleep.json");
pub(crate) const TAG_DEFINITION: &str = include_str!("definitions/tag.json");
pub(crate) const TIME_ENTRY_DEFINITION: &str = include_str!("definitions/time_entry.json");
pub(crate) const WORKOUT_DEFINITION: &str = include_str!("definitions/workout.json");

pub use registrations::{
    canonical_type_registrations, canonical_type_registrations_ref, canonical_version_transitions,
    current_canonical_version, is_canonical_version, VersionTransition,
};

/// Only the live `core.task` version is written. Objects still on `0.1.0` are
/// rewritten by `r#type::migrate` before they reach a writer.
pub fn is_supported_core_task_version(version: &str) -> bool {
    version == "0.2.0"
}
