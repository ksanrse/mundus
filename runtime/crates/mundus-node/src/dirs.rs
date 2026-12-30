//! Data-directory resolution for the server.
//!
//! The default is deliberately NOT the Desktop Engine profile: exactly one
//! SQLite writer may own a data dir, so the server lives in its own dir
//! (`~/.local/share/mundus-server` on Linux and macOS, matching the packaging
//! contract in `docs/linux-server.md`; `%LOCALAPPDATA%\mundus-server` on
//! Windows). Resolution order: `--data-dir` flag, then the `MUNDUS_DATA_DIR`
//! environment variable (the systemd unit pins it), then the default.

use std::path::PathBuf;

/// Directory name under the platform data root. Distinct from the Desktop
/// Engine's `Mundus` config dir on purpose.
/// An unofficial build appends `-dev` and refuses the official directory.
pub(crate) const SERVER_DIR_NAME: &str = data_guard::SERVER_DIR_NAME;

pub fn resolve_data_dir(flag: Option<&str>) -> Result<PathBuf, String> {
    data_guard::DataPath::new(requested_data_dir(flag)?)
        .map(data_guard::DataPath::into_path_buf)
        .map_err(|refused| refused.to_string())
}

fn requested_data_dir(flag: Option<&str>) -> Result<PathBuf, String> {
    if let Some(flag) = flag {
        let trimmed = flag.trim();
        if trimmed.is_empty() {
            return Err("--data-dir requires a non-empty value".to_string());
        }
        return Ok(PathBuf::from(trimmed));
    }
    if let Some(env) = engine_base::brand::env("DATA_DIR") {
        return Ok(PathBuf::from(env));
    }
    default_data_dir()
}

pub(crate) fn default_data_dir() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let trimmed = local.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join(SERVER_DIR_NAME));
            }
        }
        Err("LOCALAPPDATA is not set; pass --data-dir explicitly".to_string())
    }
    #[cfg(not(windows))]
    {
        // Linux and macOS share ~/.local/share/mundus-server so the packaging
        // contract stays identical across Unix hosts.
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed).join(SERVER_DIR_NAME));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return Ok(PathBuf::from(trimmed)
                    .join(".local")
                    .join("share")
                    .join(SERVER_DIR_NAME));
            }
        }
        Err("HOME is not set; pass --data-dir explicitly".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_data_dir;
    #[cfg(unix)]
    use super::{default_data_dir, SERVER_DIR_NAME};
    use std::sync::Mutex;

    /// Serializes tests that mutate process-wide env vars.
    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    #[test]
    fn flag_wins_over_env_and_default() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("MUNDUS_DATA_DIR", "/tmp/from-env");
        let resolved = resolve_data_dir(Some("/tmp/from-flag")).expect("flag resolves");
        assert_eq!(resolved.to_str(), Some("/tmp/from-flag"));
        std::env::remove_var("MUNDUS_DATA_DIR");
    }

    #[test]
    fn env_beats_default() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("MUNDUS_DATA_DIR", "/tmp/from-env");
        let resolved = resolve_data_dir(None).expect("env resolves");
        assert_eq!(resolved.to_str(), Some("/tmp/from-env"));
        std::env::remove_var("MUNDUS_DATA_DIR");
    }

    #[test]
    fn empty_flag_is_rejected() {
        assert!(resolve_data_dir(Some("   ")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unix_default_is_local_share_mundus_server() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("MUNDUS_DATA_DIR");
        std::env::remove_var("XDG_DATA_HOME");
        let home = std::env::var("HOME").expect("HOME set in test env");
        let resolved = default_data_dir().expect("default resolves");
        assert_eq!(
            resolved,
            std::path::PathBuf::from(home)
                .join(".local")
                .join("share")
                .join(SERVER_DIR_NAME)
        );
        assert_eq!(SERVER_DIR_NAME, "mundus-server-dev");
    }

    #[cfg(unix)]
    #[test]
    fn xdg_data_home_is_respected() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("MUNDUS_DATA_DIR");
        std::env::set_var("XDG_DATA_HOME", "/tmp/xdg-data");
        let resolved = default_data_dir().expect("default resolves");
        assert_eq!(
            resolved,
            std::path::PathBuf::from("/tmp/xdg-data").join(SERVER_DIR_NAME)
        );
        std::env::remove_var("XDG_DATA_HOME");
    }
}
