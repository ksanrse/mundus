use super::scanner;
use super::store::FileStore;
use super::IndexedFile;
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn start(roots: &[PathBuf], store: Arc<FileStore>) -> Option<RecommendedWatcher> {
    if roots.is_empty() {
        return None;
    }
    if !watcher_enabled() {
        tracing::info!(
            target: "file_index",
            "recursive file watcher disabled; index updates on startup/manual rescan"
        );
        return None;
    }
    let event_store = store.clone();
    let mut watcher = match RecommendedWatcher::new(
        move |event| handle_event(event, &event_store),
        Config::default(),
    ) {
        Ok(watcher) => watcher,
        Err(e) => {
            tracing::warn!(target: "file_index", error = %e, "watcher init failed");
            return None;
        }
    };
    for root in roots {
        if let Err(e) = watcher.watch(root, RecursiveMode::Recursive) {
            tracing::warn!(
                target: "file_index",
                root = %root.to_string_lossy(),
                error = %e,
                "watch root failed"
            );
        }
    }
    Some(watcher)
}

fn watcher_enabled() -> bool {
    watcher_enabled_from(std::env::var("MUNDUS_FILE_INDEX_WATCHER").ok().as_deref())
}

fn watcher_enabled_from(value: Option<&str>) -> bool {
    value == Some("1")
}

fn handle_event(event: notify::Result<Event>, store: &FileStore) {
    let event = match event {
        Ok(event) => event,
        Err(e) => {
            tracing::warn!(target: "file_index", error = %e, "watcher event failed");
            return;
        }
    };
    let opts = match scan_options(store) {
        Ok(opts) => opts,
        Err(e) => {
            tracing::warn!(target: "file_index", error = %e, "watcher settings load failed");
            return;
        }
    };
    // Regression C1 (2026-05-24): events queued before restart_watcher may
    // originate from a now-removed scope. Re-read active roots per-event
    // and drop anything outside them — otherwise watcher re-inserts files
    // the user just removed.
    let roots = match store.roots() {
        Ok(roots) => roots.into_iter().map(PathBuf::from).collect::<Vec<_>>(),
        Err(e) => {
            tracing::warn!(target: "file_index", error = %e, "watcher roots load failed");
            return;
        }
    };
    for path in event.paths {
        apply_path(&path, &opts, &roots, store);
    }
}

fn apply_path(path: &Path, opts: &super::ScanOptions, roots: &[PathBuf], store: &FileStore) {
    let Some(owning_root) = roots.iter().find(|root| {
        path == root.as_path() || path.starts_with(root) || {
            // Case-insensitive prefix check for Windows.
            let path_norm = path.to_string_lossy().to_lowercase();
            let root_norm = root
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_lowercase();
            !root_norm.is_empty()
                && (path_norm == root_norm
                    || path_norm.starts_with(&format!("{root_norm}\\"))
                    || path_norm.starts_with(&format!("{root_norm}/")))
        }
    }) else {
        return;
    };
    let raw_path = path.to_string_lossy().into_owned();
    // Use root-relative filtering so paths under tempdirs under %TEMP% =
    // C:\Users\...\AppData\Local\Temp don't get nuked by the **/AppData/**
    // default ignore pattern. Scanner does the same via should_index_path_for_root.
    let relative = path.strip_prefix(owning_root).unwrap_or(path);
    if !scanner::should_index_with_options(relative, opts) {
        let _ = store.remove_tree(&raw_path);
        return;
    }
    if path.is_file() {
        if let Some(file) = indexed_file(path) {
            let _ = store.upsert(&file);
        }
        return;
    }
    if !path.exists() {
        let _ = store.remove_tree(&raw_path);
    }
}

fn scan_options(store: &FileStore) -> super::Result<super::ScanOptions> {
    Ok(super::ScanOptions {
        exclude_noisy_folders: store.exclude_noisy_folders()?,
        respect_gitignore: store.respect_gitignore()?,
        include_hidden: store.include_hidden()?,
        ntfs_accelerated: store.ntfs_accelerated()?,
        ignore_patterns: store.ignore_patterns()?,
    })
}

fn indexed_file(path: &Path) -> Option<IndexedFile> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let mtime = path
        .metadata()
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|mtime| mtime.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|mtime| mtime.as_secs() as i64)
        .unwrap_or_default();
    Some(IndexedFile {
        path: path.to_string_lossy().into_owned(),
        name,
        mtime,
    })
}

#[cfg(test)]
mod tests {
    use super::super::ScanOptions;
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn recursive_watcher_is_opt_in() {
        // Regression: 2026-06-06. Watching broad persisted roots recursively
        // (for example a whole drive) can keep mundus-engine hot forever from
        // ambient filesystem churn. Startup/manual rescan is the default path.
        assert!(!watcher_enabled_from(None));
        assert!(!watcher_enabled_from(Some("0")));
        assert!(watcher_enabled_from(Some("1")));
    }

    #[test]
    fn apply_path_drops_events_from_removed_roots() {
        // Regression C1 (2026-05-24): events queued before restart_watcher may
        // originate from a now-removed scope. apply_path re-reads the active
        // roots per event and drops anything outside them, so the watcher
        // cannot re-insert files the user just removed.
        let data = tempdir().unwrap();
        let active_root = tempdir().unwrap();
        let removed_root = tempdir().unwrap();
        let store = FileStore::open(&data.path().join("files.db")).unwrap();
        // include_hidden: tempfile leaves are dot-dirs (.tmpXXXX); with
        // hidden filtering on, a full path under one is rejected before the
        // roots membership check is what decides the outcome. This test
        // targets the roots check, so hidden filtering stays off.
        let opts = ScanOptions {
            exclude_noisy_folders: true,
            respect_gitignore: true,
            include_hidden: true,
            ntfs_accelerated: false,
            ignore_patterns: Vec::new(),
        };
        let roots = vec![active_root.path().to_path_buf()];

        let stale = removed_root.path().join("stale-note.md");
        std::fs::write(&stale, "v1").unwrap();
        apply_path(&stale, &opts, &roots, &store);
        assert!(store.search("stale-note", 10).unwrap().is_empty());

        // Positive control: the same call applies an event from an active
        // root, so the drop above is selective rather than drop-everything.
        let fresh = active_root.path().join("fresh-note.md");
        std::fs::write(&fresh, "v1").unwrap();
        apply_path(&fresh, &opts, &roots, &store);
        assert_eq!(store.search("fresh-note", 10).unwrap().len(), 1);
    }
}
