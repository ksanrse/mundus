//! Stable device identity for the server, compatible with the Desktop
//! Engine's files: the same `mundus-device-id.txt` in the data dir, the same
//! `MUNDUS_DEVICE_ID` / `MUNDUS_DEVICE_NAME` / `MUNDUS_SPACE_ID` env overrides.

use std::path::Path;

use engine_base::auth;

pub(crate) fn resolve_space_id() -> String {
    engine_base::brand::env("SPACE_ID")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "mundus-default".to_string())
}

pub(crate) fn resolve_device_name() -> String {
    if let Some(name) = engine_base::brand::env("DEVICE_NAME") {
        if !name.is_empty() {
            return name;
        }
    }
    kernel::get_host_device_name()
}

/// The persisted device id: env override, then `mundus-device-id.txt` in the
/// data dir (created on first run), so identity survives restarts and matches
/// what the Desktop Engine would write in the same dir. Public so a host
/// binary that composes the node runtime (the Desktop Engine) resolves the
/// same identity the shared sync start would use.
pub fn resolve_device_id(data_dir: &Path) -> Result<String, String> {
    if let Some(id) = engine_base::brand::env("DEVICE_ID") {
        if !id.is_empty() {
            return Ok(id);
        }
    }
    let id_path = data_dir.join("mundus-device-id.txt");
    if !id_path.exists() {
        // MIGRATION(KOS-267): remove after 2026-11-01. Adopt the Kosmos-era
        // file name in place so the sync identity survives the rebrand.
        let legacy_path = data_dir.join("kepler-device-id.txt");
        if legacy_path.exists() {
            std::fs::rename(&legacy_path, &id_path)
                .map_err(|error| format!("failed to adopt legacy device id: {error}"))?;
        }
    }
    if id_path.exists() {
        let raw = std::fs::read_to_string(&id_path)
            .map_err(|error| format!("failed to read device id: {error}"))?;
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    let token = auth::generate_token();
    let short: String = token.chars().take(16).collect();
    std::fs::create_dir_all(data_dir)
        .map_err(|error| format!("failed to create data dir: {error}"))?;
    std::fs::write(&id_path, &short)
        .map_err(|error| format!("failed to persist device id: {error}"))?;
    Ok(short)
}

#[cfg(test)]
mod tests {
    use super::resolve_device_id;
    use std::sync::Mutex;

    /// Serializes tests that mutate process-wide env vars.
    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    #[test]
    fn device_id_persists_across_calls() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("MUNDUS_DEVICE_ID");
        let dir = tempfile::tempdir().expect("temp dir");
        let first = resolve_device_id(dir.path()).expect("first id");
        let second = resolve_device_id(dir.path()).expect("second id");
        assert_eq!(first, second);
        assert_eq!(first.len(), 16);
        assert!(dir.path().join("mundus-device-id.txt").exists());
    }

    #[test]
    fn existing_device_id_file_is_adopted() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("MUNDUS_DEVICE_ID");
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("mundus-device-id.txt"), "device-42\n")
            .expect("seed id file");
        assert_eq!(
            resolve_device_id(dir.path()).expect("id resolves"),
            "device-42"
        );
    }
}
