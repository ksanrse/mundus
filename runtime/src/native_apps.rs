//! Installed native GPUI apps live in `<product-local>/Apps/<id>/<version>` —
//! outside the package store because the artifacts are plain release zips
//! (an executable at the archive root), not package manifests. The app list
//! is hardcoded (`NATIVE_APPS`); the Engine asks each app's own GitHub
//! Releases for the latest tag and verifies downloaded bytes against the
//! release's `SHA256SUMS.txt` (`native_apps::releases`).
//!
//! `install.json` inside each `<id>` dir is the `current` pointer (a small
//! JSON record, not a symlink): a new version extracts and verifies in
//! staging, then the pointer flips atomically and the previous version is
//! dropped. Any failure before the flip leaves the old install untouched.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use zip::ZipArchive;

use crate::lock_file::{retry_io, write_owner_only_json};

/// Archive limits shared with the old package store; native app releases are
/// plain zip/tar.gz artifacts, not package archives.
pub const MAX_ARCHIVE: u64 = 128 * 1024 * 1024;
pub const MAX_EXPANDED: u64 = 512 * 1024 * 1024;
pub const MAX_ENTRIES: usize = 512;

pub fn normalize_path(path: &Path) -> Option<String> {
    let value = path.to_string_lossy().replace('\\', "/");
    let value = value.trim_end_matches('/');
    let mut components = Vec::new();
    for component in value.split('/') {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.contains(':')
            || component.ends_with('.')
            || component.ends_with(' ')
            || is_reserved_name(component)
        {
            return None;
        }
        components.push(component);
    }
    (!components.is_empty()).then(|| components.join("/"))
}

pub fn is_reserved_name(component: &str) -> bool {
    let name = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(['.', ' '])
        .to_ascii_uppercase();
    matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || name
            .strip_prefix("COM")
            .or_else(|| name.strip_prefix("LPT"))
            .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
}

const STATE_FORMAT_VERSION: u32 = 1;
const INSTALL_FILE: &str = "install.json";
static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn unique_temp_name(prefix: &str) -> String {
    let counter = TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{prefix}{}{counter}-{nanos:x}", std::process::id())
}

#[derive(Debug, Error)]
pub enum NativeAppError {
    #[error("io: {0}")]
    Io(#[from] io::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("archive: {0}")]
    Archive(&'static str),
    #[error("hash mismatch")]
    HashMismatch,
    #[error("size mismatch")]
    SizeMismatch,
    #[error("state: {0}")]
    State(String),
    #[error("invalid: {0}")]
    Invalid(&'static str),
    #[error("app is running")]
    Running,
}

pub type Result<T> = std::result::Result<T, NativeAppError>;

mod descriptor;
#[cfg(test)]
pub(crate) use descriptor::TEST_APP;
pub use descriptor::{
    app_descriptor, host_app_target, NativeAppDescriptor, ReleaseTarget, NATIVE_APPS,
};

/// Everything the install flow needs to place a version on disk. The sha256
/// comes from the release's `SHA256SUMS.txt` — never from the archive itself.
pub struct NativeInstallSpec {
    pub id: String,
    pub version: String,
    pub executable: String,
    pub sha256: String,
    pub size: u64,
    pub repository: String,
    pub release_tag: String,
}

/// The `current` pointer + audit record: `<root>/<id>/install.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativeAppInstall {
    pub schema_version: u32,
    pub id: String,
    /// Installed (and current) version.
    pub version: String,
    /// Executable path inside the version dir, copied from the descriptor.
    pub executable: String,
    /// sha256/size of the archive that produced this install.
    pub sha256: String,
    pub size: u64,
    pub repository: String,
    pub release_tag: String,
    pub installed_at: u64,
}

impl NativeAppInstall {
    fn valid(&self) -> bool {
        self.schema_version == STATE_FORMAT_VERSION
            && valid_app_id(&self.id)
            && semver::Version::parse(&self.version).is_ok()
            && valid_record_executable(&self.executable)
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && self.size > 0
    }
}

/// Record-hygiene check for ids read back from `install.json`. Anything not
/// in the descriptor table is rejected earlier at the `apps.*` boundary; this
/// guard keeps a tampered or malformed record from ever naming a path —
/// including the `.`/`..` segments that would escape the app dir.
fn valid_app_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('.')
        && value.bytes().any(|byte| byte != b'.')
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
}

fn valid_record_executable(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && !value.starts_with('/')
        && !value.contains('\\')
        && !value.contains('\0')
        && !value.contains('%')
        && executable_suffix_ok(value)
        && value.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.contains(':')
                && !part.ends_with('.')
                && !part.ends_with(' ')
                && !is_reserved_name(part)
        })
}

/// Record-hygiene suffix rule for the installable executable: Windows
/// installs always land a `*.exe`; unix targets install `.app` bundle
/// members or a bare binary, so only the segment rules above apply.
#[cfg(windows)]
fn executable_suffix_ok(value: &str) -> bool {
    value.to_ascii_lowercase().ends_with(".exe")
}

#[cfg(not(windows))]
fn executable_suffix_ok(_value: &str) -> bool {
    true
}

/// `%LOCALAPPDATA%\Mundus\Apps` — the single product-local root every native
/// app installs under.
pub fn native_apps_root() -> Result<PathBuf> {
    crate::data_dir::mundus_local_data_dir()
        .map(|dir| dir.join("Apps"))
        .ok_or(NativeAppError::Invalid("no local data root"))
}

/// Open the store at the product-local root.
pub fn default_store() -> Result<NativeAppStore> {
    NativeAppStore::new(native_apps_root()?)
}

/// Component ids that moved with the product rename, old → new.
///
/// The install directory is the id, so a rename is a directory move — see
/// [`NativeAppStore::migrate_renamed_ids`]. Kept here rather than in a
/// migration script: every start re-runs it, and a locked app is retried.
pub const RENAMED_IDS: &[(&str, &str)] = &[("com.kosmos.dictation", "computer.mundus.dictation")];

/// Components the product no longer has. Their install directory is deleted on
/// start: with no descriptor and no manifest, nothing can list, launch or
/// uninstall it, so leaving it is dead weight. User data stays untouched.
pub const RETIRED_IDS: &[&str] = &["com.kosmos.memoria", "computer.mundus.memoria"];

/// The manifest a plugin install keeps beside `install.json`.
const PLUGIN_FILE: &str = "plugin.json";

/// Rewrites the `id` field of an installed record, when the file is there and
/// names something else. Anything unreadable is left as it is: a broken record
/// already fails closed (`read_record` treats it as absent).
fn rewrite_id(path: &Path, id: &str) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return;
    };
    let Some(object) = value.as_object_mut() else {
        return;
    };
    if object.get("id").and_then(|value| value.as_str()) == Some(id) {
        return;
    }
    object.insert("id".into(), serde_json::Value::String(id.to_owned()));
    if let Ok(text) = serde_json::to_vec_pretty(&value) {
        let _ = fs::write(path, text);
    }
}

/// A running executable cannot be opened for write on Windows — the loader
/// maps the image with sharing that denies it. Anything else (including a
/// missing file) is not treated as "in use".
#[cfg(windows)]
fn exe_in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
    match fs::OpenOptions::new()
        .write(true)
        .share_mode(SHARE_ALL)
        .open(path)
    {
        Ok(_) => false,
        Err(error) => matches!(error.raw_os_error(), Some(32 | 5)),
    }
}

#[cfg(not(windows))]
fn exe_in_use(_path: &Path) -> bool {
    // Unix semantics unlink an in-use inode safely; no probe needed.
    false
}

pub struct NativeAppStore {
    root: PathBuf,
    mutation: Mutex<()>,
}

impl NativeAppStore {
    /// Open (creating) the store root — the write-path constructor.
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root)?;
        let store = Self {
            root,
            mutation: Mutex::new(()),
        };
        store.sweep_stale_leftovers();
        // The product rename moved its own component ids; an install made
        // under the old id would otherwise sit in the Apps root as a directory
        // nothing looks for any more.
        store.migrate_renamed_ids();
        // Components the product dropped: their install goes, their data stays.
        store.retire_removed_components();
        Ok(store)
    }

    /// Open the store root without creating it — the read-path constructor
    /// for lookups (tray menu) that must not materialize the Apps dir.
    pub fn at(root: PathBuf) -> Self {
        Self {
            root,
            mutation: Mutex::new(()),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn app_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    fn state_path(&self, id: &str) -> PathBuf {
        self.app_dir(id).join(INSTALL_FILE)
    }

    pub fn migrate_renamed_ids(&self) {
        for (old, new) in RENAMED_IDS {
            let from = self.app_dir(old);
            let to = self.app_dir(new);
            if !from.is_dir() {
                continue;
            }
            if to.exists() {
                tracing::warn!(
                    target: "native_apps",
                    old,
                    new,
                    "both the renamed and the previous install exist; left alone"
                );
                continue;
            }
            if let Err(error) = fs::rename(&from, &to) {
                tracing::warn!(
                    target: "native_apps",
                    old,
                    new,
                    %error,
                    "install rename failed; will retry on the next start"
                );
                continue;
            }
            for file in [INSTALL_FILE, PLUGIN_FILE] {
                rewrite_id(&to.join(file), new);
            }
            tracing::info!(target: "native_apps", old, new, "install renamed");
        }
    }

    pub fn retire_removed_components(&self) {
        for id in RETIRED_IDS {
            let dir = self.app_dir(id);
            if !dir.is_dir() {
                continue;
            }
            match fs::remove_dir_all(&dir) {
                Ok(()) => tracing::info!(
                    target: "native_apps",
                    id,
                    "retired component removed"
                ),
                Err(error) => tracing::warn!(
                    target: "native_apps",
                    id,
                    %error,
                    "retired component is in use; will retry on the next start"
                ),
            }
        }
    }

    fn read_record(&self, id: &str) -> Result<Option<NativeAppInstall>> {
        let path = self.state_path(id);
        match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<NativeAppInstall>(&bytes) {
                Ok(record) if record.valid() && record.id == id => Ok(Some(record)),
                _ => Ok(None),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn current(&self, id: &str) -> Result<Option<NativeAppInstall>> {
        self.read_record(id)
    }

    pub fn list(&self) -> Vec<NativeAppInstall> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut records = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(id) = path.file_name().and_then(|v| v.to_str()) else {
                continue;
            };
            if let Ok(Some(record)) = self.read_record(id) {
                records.push(record);
            }
        }
        records.sort_by(|a, b| a.id.cmp(&b.id));
        records
    }

    pub fn executable_path(&self, id: &str) -> Option<PathBuf> {
        let record = self.current(id).ok().flatten()?;
        let exe = self
            .app_dir(id)
            .join(&record.version)
            .join(&record.executable);
        exe.is_file().then_some(exe)
    }

    fn record_executable_path(&self, record: &NativeAppInstall) -> PathBuf {
        self.app_dir(&record.id)
            .join(&record.version)
            .join(&record.executable)
    }

    pub fn app_is_running(&self, id: &str) -> Result<bool> {
        let Some(record) = self.current(id)? else {
            return Ok(false);
        };
        let exe = self.record_executable_path(&record);
        Ok(exe.is_file() && exe_in_use(&exe))
    }

    pub fn executable_for(&self, desc: &NativeAppDescriptor) -> Option<PathBuf> {
        #[cfg(not(test))]
        if let Some(path) = crate::brand::env_os(desc.env_override).map(PathBuf::from) {
            if path.is_file() {
                return Some(path);
            }
        }
        self.executable_path(desc.id)
    }

    pub fn uninstall(&self, id: &str) -> Result<()> {
        let _guard = self.mutation.lock().unwrap_or_else(|e| e.into_inner());
        if !valid_app_id(id) {
            return Err(NativeAppError::Invalid("app id"));
        }
        let app_dir = self.app_dir(id);
        if app_dir.parent() != Some(self.root.as_path()) {
            return Err(NativeAppError::Invalid("app id"));
        }
        if self.app_is_running(id)? {
            return Err(NativeAppError::Running);
        }
        if !app_dir.exists() {
            return Ok(());
        }
        let tombstone = self.root.join(unique_temp_name(".tombstone-"));
        match retry_io(|| fs::rename(&app_dir, &tombstone)) {
            Ok(()) => {
                if let Err(error) = fs::remove_dir_all(&tombstone) {
                    tracing::warn!(
                        target: "native_apps",
                        %id,
                        %error,
                        "app dir tombstoned; deferred sweep will reclaim it"
                    );
                }
                Ok(())
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                Err(NativeAppError::Running)
            }
            Err(error) => Err(error.into()),
        }
    }
}

pub mod releases;

mod install;
mod launch;
mod shortcuts;
#[cfg(test)]
use launch::foreground_grant_target;
pub use launch::{spawn_detached, spawn_detached_with};
#[cfg(test)]
use shortcuts::{link_path, link_points_at, same_path};
pub use shortcuts::{reconcile_shortcuts, start_menu_dir, sync_shortcut};

#[cfg(test)]
#[path = "native_apps/launch_tests.rs"]
mod launch_tests;

#[cfg(test)]
#[path = "native_apps/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "native_apps/shortcuts_tests.rs"]
mod shortcuts_tests;
