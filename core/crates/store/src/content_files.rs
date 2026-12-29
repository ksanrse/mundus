//! Content-addressed files kept beside the database:
//! `<data dir>/files/<first two hex chars>/<sha256>`.
//!
//! The name is computed here from the bytes that were written, and a path is
//! only ever built from a parsed [`ContentHash`]. Bytes land in a temporary
//! file first and reach the final name by an atomic rename after `fsync`.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

/// Largest file the store accepts.
pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

const DIR_NAME: &str = "files";
const TEMPORARY_PREFIX: &str = ".tmp-";
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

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
    /// The store of the data dir that holds the database at `db_path`.
    pub fn beside_database(db_path: impl AsRef<Path>) -> Self {
        let data_dir = db_path.as_ref().parent().unwrap_or(Path::new(""));
        Self {
            root: data_dir.join(DIR_NAME),
        }
    }

    pub fn path(&self, hash: &ContentHash) -> PathBuf {
        self.root.join(&hash.0[..2]).join(&hash.0)
    }

    /// Start a new file. Nothing appears under a final name until
    /// [`PendingFile::commit`]; dropping the value removes the bytes.
    pub fn begin(&self) -> Result<PendingFile, ContentFileError> {
        fs::create_dir_all(&self.root)?;
        let path = self.root.join(format!(
            "{TEMPORARY_PREFIX}{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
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
    /// with the same size is kept as it is. Blocks on `fsync`.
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
        if fs::metadata(&path).is_ok_and(|found| found.len() == stored.size_bytes) {
            return Ok(stored);
        }
        self.file.sync_all()?;
        drop(self.file);
        if let Some(shard) = path.parent() {
            fs::create_dir_all(shard)?;
            fs::rename(&self.temporary.0, &path)?;
            sync_directory(shard)?;
            sync_directory(&self.files.root)?;
        }
        Ok(stored)
    }
}

/// Make a new name durable. Windows has no portable directory flush.
fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

mod references;
pub use references::{peer_may_receive, referenced_files, REFERENCE_PREFIX};

#[cfg(test)]
mod tests;
