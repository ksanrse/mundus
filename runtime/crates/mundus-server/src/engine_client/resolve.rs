//! Local target discovery: `mundus-server.lock.json` vs Desktop
//! `engine.lock.json`.

use std::path::{Path, PathBuf};

use engine_base::auth::{self, AuthError};
use engine_base::lock_file::{self, EngineLockFile, LockFileError, ENGINE_LOCK_FILE_NAME};
use mundus_node::lock::ServerLockFile;

use crate::config::Target;
use crate::presence::{self, Presence};

#[derive(Clone, Debug)]
pub(crate) enum LocalTarget {
    Server(ServerLockFile),
    Engine {
        lock: EngineLockFile,
        data_dir: PathBuf,
    },
}

impl LocalTarget {
    pub(crate) fn kind_label(&self) -> &'static str {
        match self {
            Self::Server(_) => "mundus-server",
            Self::Engine { .. } => "mundus-engine",
        }
    }

    pub(crate) fn pid(&self) -> u32 {
        match self {
            Self::Server(lock) => lock.pid,
            Self::Engine { lock, .. } => lock.pid,
        }
    }

    pub(crate) fn http_port(&self) -> u16 {
        match self {
            Self::Server(lock) => lock.http_port,
            Self::Engine { lock, .. } => lock.http_port,
        }
    }

    pub(crate) fn is_engine(&self) -> bool {
        matches!(self, Self::Engine { .. })
    }
}

#[derive(Clone, Debug)]
pub(crate) enum TargetResolution {
    Found(LocalTarget),
    NotRunning {
        stale_server: Option<ServerLockFile>,
    },
}

/// Resolve the local target for a client subcommand:
/// 1. Explicit `--data-dir` / `MUNDUS_DATA_DIR`: check `mundus-server.lock.json`,
///    then `engine.lock.json` in that directory only.
/// 2. Default: check `mundus-server.lock.json` in the default server data dir,
///    then fall back to the platform Desktop `mundus-engine` data dir(s).
pub(crate) fn resolve_target(target: &Target) -> Result<TargetResolution, String> {
    resolve_target_in(
        &target.data_dir,
        target.explicit_data_dir,
        &desktop_engine_fallback_dirs(),
    )
}

pub(crate) fn resolve_target_in(
    data_dir: &Path,
    explicit: bool,
    engine_fallback_dirs: &[PathBuf],
) -> Result<TargetResolution, String> {
    let stale_server = match presence::check(data_dir)? {
        Presence::Running(lock) => {
            return Ok(TargetResolution::Found(LocalTarget::Server(lock)));
        }
        Presence::Stale(lock) => Some(lock),
        Presence::NotRunning => None,
    };

    if explicit {
        if let Some(lock) = check_engine_lock(data_dir)? {
            return Ok(TargetResolution::Found(LocalTarget::Engine {
                lock,
                data_dir: data_dir.to_path_buf(),
            }));
        }
        return Ok(TargetResolution::NotRunning { stale_server });
    }

    for dir in engine_fallback_dirs {
        if let Some(lock) = check_engine_lock(dir)? {
            return Ok(TargetResolution::Found(LocalTarget::Engine {
                lock,
                data_dir: dir.clone(),
            }));
        }
    }

    Ok(TargetResolution::NotRunning { stale_server })
}

fn check_engine_lock(dir: &Path) -> Result<Option<EngineLockFile>, String> {
    let path = dir.join(ENGINE_LOCK_FILE_NAME);
    if !path.exists() {
        return Ok(None);
    }
    let lock = match lock_file::read_engine(&path) {
        Ok(lock) => lock,
        Err(LockFileError::Io(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(err) => return Err(format!("failed to read {}: {err}", path.display())),
    };
    match auth::validate_pid_belongs_to_current_user(lock.pid) {
        Ok(()) | Err(AuthError::ForeignUserPid { .. }) => Ok(Some(lock)),
        Err(AuthError::PidNotFound { .. }) => Ok(None),
        Err(AuthError::Other(msg)) => Err(format!(
            "cannot confirm whether pid {} is alive: {msg}",
            lock.pid
        )),
    }
}

pub(crate) fn desktop_engine_fallback_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("Library/Application Support/Mundus"));
        }
    }
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        let trimmed = appdata.trim();
        if !trimmed.is_empty() {
            dirs.push(PathBuf::from(trimmed).join("Mundus"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                dirs.push(PathBuf::from(trimmed).join("mundus"));
            }
        } else if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                dirs.push(PathBuf::from(trimmed).join(".local/share/mundus"));
            }
        }
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                dirs.push(PathBuf::from(trimmed).join("Mundus"));
            }
        } else if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                dirs.push(PathBuf::from(trimmed).join(".config/Mundus"));
            }
        }
    }
    dirs
}
