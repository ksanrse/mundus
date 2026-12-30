//! Content-addressed files kept beside the database:
//! `<data dir>/files/<first two hex chars>/<sha256>`.
//!
//! The name is computed here from the bytes that were written, and a path is
//! only ever built from a parsed [`ContentHash`]. Bytes land in a temporary
//! file first and reach the final name by an atomic rename after `fsync`.

use data_guard::LiveDataRefused;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// Largest file the store accepts.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

const DIR_NAME: &str = "files";
const TEMPORARY_PREFIX: &str = ".tmp-";
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);
/// Held while an already stored file is claimed by a new write, or removed.
static REUSE_OR_REMOVE: Mutex<()> = Mutex::new(());
/// Held while a backup collects its files or the backup pool is pruned: no
/// stored file is removed in the meantime.
static BACKUP_HOLD: Mutex<()> = Mutex::new(());

pub(crate) fn hold_for_backup() -> MutexGuard<'static, ()> {
    BACKUP_HOLD
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

fn reuse_or_remove() -> MutexGuard<'static, ()> {
    REUSE_OR_REMOVE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// Restart the file's unneeded time: `true` if the file is there and marked.
fn mark_written(path: &Path, size_bytes: u64) -> bool {
    let _held = reuse_or_remove();
    let marked = || -> io::Result<bool> {
        let file = OpenOptions::new().write(true).open(path)?;
        if file.metadata()?.len() != size_bytes {
            return Ok(false);
        }
        file.set_modified(SystemTime::now())?;
        Ok(true)
    };
    marked().unwrap_or(false)
}

/// Changes each time the file is written or written again.
fn mark_of(path: &Path) -> io::Result<i64> {
    let written = fs::metadata(path)?.modified()?;
    let since = written.duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok(i64::try_from(since.as_nanos()).unwrap_or(i64::MAX))
}

/// A sha256 written as exactly 64 lowercase hex characters.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentHash(String);

impl ContentHash {
    pub fn parse(value: &str) -> Option<Self> {
        let hex = value.len() == 64
            && value
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        hex.then(|| Self(value.to_owned()))
    }

    fn from_digest(digest: &[u8]) -> Self {
        Self(digest.iter().map(|byte| format!("{byte:02x}")).collect())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ContentFileError {
    #[error("file is empty")]
    Empty,
    #[error("file exceeds {MAX_FILE_BYTES} bytes")]
    TooLarge,
    #[error("file content does not match its address")]
    HashMismatch,
    #[error("file storage failed: {0}")]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFile {
    pub hash: ContentHash,
    pub size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ContentFiles {
    root: PathBuf,
}

impl ContentFiles {
    /// A store in any directory; the backup pool is one.
    pub(crate) fn at(root: PathBuf) -> Result<Self, LiveDataRefused> {
        data_guard::check(&root)?;
        Ok(Self { root })
    }

    /// The store of the data dir that holds the database at `db_path`.
    pub fn beside_database(db_path: impl AsRef<Path>) -> Result<Self, LiveDataRefused> {
        let data_dir = db_path.as_ref().parent().unwrap_or(Path::new(""));
        Self::at(data_dir.join(DIR_NAME))
    }

    pub fn path(&self, hash: &ContentHash) -> PathBuf {
        self.root.join(&hash.0[..2]).join(&hash.0)
    }

    fn temporary_path(&self) -> PathBuf {
        self.root.join(format!(
            "{TEMPORARY_PREFIX}{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// Copy the file from `source` unless it is already here and intact.
    /// `false` when `source` has no intact copy either. The copy is a clone
    /// where the file system can (APFS), never a hard link: damage to one
    /// copy must not reach the other.
    pub(crate) fn adopt(&self, source: &Self, hash: &ContentHash) -> io::Result<bool> {
        if holds(&self.path(hash), hash)? {
            return Ok(true);
        }
        fs::create_dir_all(&self.root)?;
        let temporary = Temporary(self.temporary_path());
        match fs::copy(source.path(hash), &temporary.0) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
        if !holds(&temporary.0, hash)? {
            return Ok(false);
        }
        OpenOptions::new()
            .write(true)
            .open(&temporary.0)?
            .sync_all()?;
        self.publish(&temporary, &self.path(hash))?;
        Ok(true)
    }

    fn publish(&self, temporary: &Temporary, path: &Path) -> io::Result<()> {
        if let Some(shard) = path.parent() {
            fs::create_dir_all(shard)?;
            fs::rename(&temporary.0, path)?;
            sync_directory(shard)?;
            sync_directory(&self.root)?;
        }
        Ok(())
    }

    /// Start a new file. Nothing appears under a final name until
    /// [`PendingFile::commit`]; dropping the value removes the bytes.
    pub fn begin(&self) -> Result<PendingFile, ContentFileError> {
        fs::create_dir_all(&self.root)?;
        let path = self.temporary_path();
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(PendingFile {
            files: self.clone(),
            temporary: Temporary(path),
            file,
            hasher: Sha256::new(),
            size_bytes: 0,
        })
    }

    /// Every stored file with its write mark. Other names are left alone.
    pub(crate) fn list(&self) -> io::Result<Vec<(ContentHash, i64)>> {
        let mut found = Vec::new();
        let shards = match fs::read_dir(&self.root) {
            Ok(shards) => shards,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
            Err(error) => return Err(error),
        };
        for shard in shards {
            let shard = shard?;
            if !shard.file_type()?.is_dir() {
                continue;
            }
            for entry in fs::read_dir(shard.path())? {
                let name = entry?.file_name();
                if let Some(hash) = name.to_str().and_then(ContentHash::parse) {
                    let mark = mark_of(&self.path(&hash))?;
                    found.push((hash, mark));
                }
            }
        }
        Ok(found)
    }

    /// Remove the file unless it has been written again since `mark`.
    pub(crate) fn remove_unwritten(&self, hash: &ContentHash, mark: i64) -> io::Result<bool> {
        let _no_backup = match BACKUP_HOLD.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            // The cleanup runs inside a write transaction and must not wait.
            Err(TryLockError::WouldBlock) => return Ok(false),
        };
        let _held = reuse_or_remove();
        let path = self.path(hash);
        if mark_of(&path)? != mark {
            return Ok(false);
        }
        fs::remove_file(path)?;
        Ok(true)
    }

    /// Remove what interrupted writes left behind. Only for startup of the one
    /// host that owns the data dir, before it accepts any write.
    pub fn remove_leftovers(&self) -> io::Result<()> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(TEMPORARY_PREFIX)
            {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    }
}

/// Removes the temporary file unless the rename already took it away.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub struct PendingFile {
    files: ContentFiles,
    temporary: Temporary,
    file: File,
    hasher: Sha256,
    size_bytes: u64,
}

impl PendingFile {
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), ContentFileError> {
        let size_bytes = self.size_bytes.saturating_add(bytes.len() as u64);
        if size_bytes > MAX_FILE_BYTES {
            return Err(ContentFileError::TooLarge);
        }
        self.file.write_all(bytes)?;
        self.hasher.update(bytes);
        self.size_bytes = size_bytes;
        Ok(())
    }

    /// [`Self::commit`] that keeps the file only if it is the one asked for.
    pub fn commit_expecting(self, expected: &ContentHash) -> Result<StoredFile, ContentFileError> {
        if ContentHash::from_digest(&self.hasher.clone().finalize()) != *expected {
            return Err(ContentFileError::HashMismatch);
        }
        self.commit()
    }

    /// Flush and move the bytes to their content address. A file already there
    /// with the same size is kept and marked as written now. Blocks on `fsync`.
    pub fn commit(self) -> Result<StoredFile, ContentFileError> {
        if self.size_bytes == 0 {
            return Err(ContentFileError::Empty);
        }
        let hash = ContentHash::from_digest(&self.hasher.finalize());
        let path = self.files.path(&hash);
        let stored = StoredFile {
            hash,
            size_bytes: self.size_bytes,
        };
        if mark_written(&path, stored.size_bytes) {
            return Ok(stored);
        }
        self.file.sync_all()?;
        drop(self.file);
        self.files.publish(&self.temporary, &path)?;
        Ok(stored)
    }
}

/// Whether there is a file at `path` with exactly the bytes of `hash`.
fn holds(path: &Path, hash: &ContentHash) -> io::Result<bool> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(ContentHash::from_digest(&hasher.finalize()) == *hash)
}

/// Make a new name durable. Windows has no portable directory flush.
fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

mod cleanup;
mod references;
pub use crate::snapshot::prune_backup_files;
pub(crate) use cleanup::all_references;
pub use cleanup::{collect_unneeded, CleanupReport};
pub use references::{peer_grant, referenced_files, REFERENCE_PREFIX};

#[cfg(test)]
mod tests;
