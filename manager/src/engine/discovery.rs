//! Which data directory holds the Engine this Manager talks to.

use std::path::PathBuf;

/// Where the Engine keeps its lock file, most specific first. `MUNDUS_DATA_DIR`
/// wins so a dev Manager reads the dev Engine even when one is installed.
pub fn data_dir() -> Option<PathBuf> {
    data_dirs()
        .into_iter()
        .find(|dir| dir.join("engine.lock.json").is_file())
}

/// The dir the Engine is on, or the one it would use: the env override when it
/// names an existing dir, otherwise the roaming `Mundus`. The storage page shows
/// it before an Engine has ever written a lock.
pub fn data_home() -> Option<PathBuf> {
    // The Manager writes logs and preferences here, so a refused directory is
    // no directory at all.
    pick_data_home(data_dirs(), config_root()).filter(|dir| data_guard::check(dir).is_ok())
}

/// The dir the Engine resolves when nothing overrides it — its own default,
/// before any lock file or environment variable: the roaming `Mundus`
/// (`Mundus Dev` in an unofficial build).
pub fn default_data_home() -> Option<PathBuf> {
    config_root().map(|base| base.join(data_guard::PRODUCT_DIR_NAME))
}

/// The choice `data_home` makes, split out from the environment so it can be
/// tested: the dir holding a lock wins, otherwise the most specific candidate.
pub(super) fn pick_data_home(
    mut candidates: Vec<PathBuf>,
    root: Option<PathBuf>,
) -> Option<PathBuf> {
    match candidates
        .iter()
        .position(|dir| dir.join("engine.lock.json").is_file())
    {
        Some(index) => Some(candidates.swap_remove(index)),
        None => candidates.into_iter().next(),
    }
    .or_else(|| root.map(|base| base.join(data_guard::PRODUCT_DIR_NAME)))
}

/// Every dir the Engine may be running on, most specific first.
fn data_dirs() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = env_dir("MUNDUS_DATA_DIR") {
        candidates.push(dir);
    }
    // MIGRATION(KOS-267): the pre-rename variable still names a live Engine.
    if let Some(dir) = env_dir("KOSMOS_DATA_DIR") {
        candidates.push(dir);
    }
    if let Some(base) = config_root() {
        candidates.push(base.join(data_guard::PRODUCT_DIR_NAME));
        // The pre-rename folder is the installed product's alone.
        if data_guard::OFFICIAL_BUILD {
            candidates.push(base.join("Kosmos"));
        }
    }
    candidates
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
}

/// The roaming config root, exactly as `engine_base::data_dir` resolves it:
/// `%APPDATA%` on Windows, `~/Library/Application Support` on macOS (which does
/// not honour `XDG_*`), `$XDG_CONFIG_HOME` or `~/.config` on other Unix. A third
/// scheme here would send the Manager looking for a lock file the Engine never
/// wrote.
fn config_root() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        env_value("HOME").map(|home| home.join("Library").join("Application Support"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let appdata = env_value("APPDATA");
        if appdata.is_some() {
            return appdata;
        }
        #[cfg(unix)]
        {
            if let Some(xdg) = env_value("XDG_CONFIG_HOME") {
                return Some(xdg);
            }
            if let Some(home) = env_value("HOME") {
                return Some(home.join(".config"));
            }
        }
        None
    }
}

/// An environment directory, trimmed and refused when empty.
fn env_value(name: &str) -> Option<PathBuf> {
    let value = std::env::var(name).ok()?;
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}
