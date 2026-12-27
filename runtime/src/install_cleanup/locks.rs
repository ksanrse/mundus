//! Preservation evidence read from disk: lock-file version references and
//! the `current.json` install pointer.

use std::path::Path;

use semver::Version;

use engine_indexes::install_layout::install_root_version;

/// Version dir names referenced by any `*.lock.json` in the data dir via
/// their `engine_version` field. Unreadable or unparseable lock files
/// reference nothing.
pub(crate) fn referenced_versions(data_dir: &Path) -> Vec<String> {
    let mut referenced = Vec::new();
    let Ok(entries) = std::fs::read_dir(data_dir) else {
        return referenced;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.ends_with(".lock.json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if let Some(engine_version) = value.get("engine_version").and_then(|v| v.as_str()) {
            referenced.push(engine_version.to_owned());
        }
    }
    referenced
}

/// `name` is referenced when a lock file's `engine_version` equals it,
/// carries it as a prefix (`<v>-nightly.N`, `<v>+meta`), or strict-parses
/// to the same version.
pub(crate) fn is_referenced(name: &str, referenced: &[String]) -> bool {
    let version = install_root_version(name);
    referenced.iter().any(|ev| {
        ev == name
            || ev.starts_with(&format!("{name}-"))
            || ev.starts_with(&format!("{name}+"))
            || (version.is_some() && install_root_version(ev) == version)
    })
}

/// The version `current.json` names; missing or invalid → `None`.
pub(crate) fn read_pointer(engine_root: &Path) -> Option<Version> {
    let bytes = std::fs::read(engine_root.join("current.json")).ok()?;
    let value = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    if value.get("schema_version").and_then(|v| v.as_u64()) != Some(1) {
        return None;
    }
    value
        .get("version")
        .and_then(|v| v.as_str())
        .and_then(install_root_version)
}
