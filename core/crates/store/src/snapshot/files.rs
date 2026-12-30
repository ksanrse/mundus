//! Content files of the backups. A backup is the database; the files it
//! refers to are kept once each in `files/` next to it, and `<id>.files.json`
//! names them. A backup without that list needs none.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::content_files::{all_references, hold_for_backup, ContentFiles, ContentHash};

const LIST_SUFFIX: &str = ".files.json";
const POOL_DIR: &str = "files";

#[derive(Serialize, Deserialize)]
struct FileList {
    files: Vec<String>,
    /// Referred to, but not in the data dir when the backup was made.
    missing: Vec<String>,
}

fn pool(backups: &Path) -> Result<ContentFiles, String> {
    ContentFiles::at(backups.join(POOL_DIR)).map_err(|refused| refused.to_string())
}

pub(super) fn remove_list(backups: &Path, id: &str) {
    let _ = fs::remove_file(backups.join(format!("{id}{LIST_SUFFIX}")));
}

fn stored(files: &ContentFiles) -> Result<BTreeSet<ContentHash>, String> {
    let listed = files.list().map_err(|error| error.to_string())?;
    Ok(listed.into_iter().map(|(hash, _)| hash).collect())
}

/// Put what `snapshot` refers to into the pool and write the list, before the
/// backup is published. Returns the files that could not be had.
pub(super) fn keep_files(
    snapshot: &Connection,
    live: &ContentFiles,
    backups: &Path,
    id: &str,
) -> Result<Vec<String>, String> {
    // A database too damaged to say what it needs keeps every stored file.
    let needed = match all_references(snapshot) {
        Ok(needed) => needed,
        Err(error) => {
            eprintln!("[backup] cannot read file references, keeping all files: {error}");
            stored(live)?
        }
    };
    if needed.is_empty() {
        remove_list(backups, id);
        return Ok(Vec::new());
    }
    let pool = pool(backups)?;
    let mut list = FileList {
        files: Vec::new(),
        missing: Vec::new(),
    };
    for hash in needed {
        let kept = pool
            .adopt(live, &hash)
            .map_err(|error| format!("backup of file {hash} failed: {error}"))?;
        if kept {
            list.files.push(hash.to_string());
        } else {
            eprintln!("[backup] {id}: file {hash} is not available");
            list.missing.push(hash.to_string());
        }
    }
    write_list(backups, id, &list).map_err(|error| format!("backup file list failed: {error}"))?;
    Ok(list.missing)
}

fn write_list(backups: &Path, id: &str, list: &FileList) -> io::Result<()> {
    let staged = backups.join(format!(
        ".ark-backup-files-{:016x}.tmp",
        rand::random::<u64>()
    ));
    let result = (|| {
        let mut file = fs::File::create(&staged)?;
        file.write_all(&serde_json::to_vec(list)?)?;
        file.sync_all()?;
        fs::rename(&staged, backups.join(format!("{id}{LIST_SUFFIX}")))
    })();
    let _ = fs::remove_file(&staged);
    result
}

fn read_list(path: &Path) -> Result<FileList, String> {
    let bytes = fs::read(path).map_err(|error| format!("cannot read {path:?}: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("cannot read {path:?}: {error}"))
}

/// Return the files of the backup `id` to the data dir, before its database is
/// restored. Returns the ones neither place has intact.
pub(super) fn bring_back(
    live: &ContentFiles,
    backups: &Path,
    id: &str,
) -> Result<Vec<String>, String> {
    let path = backups.join(format!("{id}{LIST_SUFFIX}"));
    if !path.try_exists().map_err(|error| error.to_string())? {
        return Ok(Vec::new());
    }
    let pool = pool(backups)?;
    let wanted = match read_list(&path) {
        // A missing one may have arrived from another device since.
        Ok(list) => list
            .files
            .into_iter()
            .chain(list.missing)
            .filter_map(|value| ContentHash::parse(&value))
            .collect(),
        Err(error) => {
            eprintln!("[backup] {error}; returning every pooled file");
            stored(&pool)?
        }
    };
    let mut missing = Vec::new();
    for hash in wanted {
        let returned = live
            .adopt(&pool, &hash)
            .map_err(|error| format!("restore of file {hash} failed: {error}"))?;
        if !returned {
            eprintln!("[backup] {id}: file {hash} cannot be restored");
            missing.push(hash.to_string());
        }
    }
    Ok(missing)
}

/// Remove pooled files that no backup in `backups` lists. If any list cannot
/// be read, nothing is removed. Returns the number of files removed.
pub fn prune_backup_files(backups: &Path) -> Result<usize, String> {
    let _held = hold_for_backup();
    // Before anything is read: a refused dir is left as it is.
    let pool = pool(backups)?;
    let failed = |error: io::Error| format!("backup file pruning failed: {error}");
    let mut needed = BTreeSet::new();
    let mut orphans = Vec::new();
    for entry in fs::read_dir(backups).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(LIST_SUFFIX))
        else {
            continue;
        };
        let alive = backups.join(id).try_exists().map_err(failed)?
            || backups
                .join(format!("{id}.gz"))
                .try_exists()
                .map_err(failed)?;
        if alive {
            needed.extend(read_list(&entry.path())?.files);
        } else {
            orphans.push(entry.path());
        }
    }
    for orphan in orphans {
        fs::remove_file(orphan).map_err(failed)?;
    }
    let mut removed = 0;
    for hash in stored(&pool)? {
        if !needed.contains(hash.as_str()) {
            fs::remove_file(pool.path(&hash)).map_err(failed)?;
            removed += 1;
        }
    }
    pool.remove_leftovers().map_err(failed)?;
    Ok(removed)
}

#[cfg(test)]
mod tests;
