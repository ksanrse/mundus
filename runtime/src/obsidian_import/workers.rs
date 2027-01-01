//! Parallel image ingestion and markdown conversion worker pools for Obsidian import.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use kernel::content_files::{ContentFiles, ContentHash};
use sha2::{Digest, Sha256};

use super::core_ops::update_progress;
use super::dates::{parse_frontmatter_datetime, resolve_timestamps};
use super::images::prepare_image_for_import;
use super::markdown::{convert_markdown, ConvertedMarkdown};
use super::types::{ImportJobStatus, PeriodKind, PeriodPlacement, PeriodicRule, RunRequest};
use super::walk::{WalkedImage, WalkedNote};
use super::wikilinks::VaultLookup;

const MAX_WORKERS: usize = 8;

pub struct StoredImageWork {
    pub rel_path: String,
    pub file_name: String,
    pub mime_type: String,
    pub sha256: String,
    pub stored_bytes: u64,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub struct ConvertedNoteItem {
    pub index: usize,
    pub rel_path: String,
    pub note_id: String,
    pub converted_title: String,
    pub is_journal: bool,
    pub created_at: String,
    pub updated_at: String,
    pub converted: ConvertedMarkdown,
}

pub async fn process_images_parallel(
    images: Vec<WalkedImage>,
    content_files: ContentFiles,
    status_slot: Arc<Mutex<Option<ImportJobStatus>>>,
    cancel_flag: Arc<AtomicBool>,
    total_steps: usize,
) -> Result<Vec<StoredImageWork>, String> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    tokio::task::spawn_blocking(move || {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().min(MAX_WORKERS))
            .unwrap_or(4)
            .min(images.len());
        let next_idx = AtomicUsize::new(0);
        let done_count = AtomicUsize::new(0);
        let results: Mutex<Vec<(usize, StoredImageWork)>> =
            Mutex::new(Vec::with_capacity(images.len()));
        let first_err: Mutex<Option<String>> = Mutex::new(None);

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let images_ref = &images;
                let files_ref = &content_files;
                let next_ref = &next_idx;
                let done_ref = &done_count;
                let results_ref = &results;
                let err_ref = &first_err;
                let slot_ref = &status_slot;
                let cancel_ref = &cancel_flag;
                scope.spawn(move || loop {
                    if cancel_ref.load(Ordering::Relaxed) {
                        if let Ok(mut guard) = err_ref.lock() {
                            guard.get_or_insert_with(|| "cancelled".to_owned());
                        }
                        return;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= images_ref.len() {
                        return;
                    }
                    let img = &images_ref[idx];
                    match store_single_image(img, files_ref) {
                        Ok(item) => {
                            let done = done_ref.fetch_add(1, Ordering::Relaxed) + 1;
                            update_progress(
                                slot_ref,
                                "images",
                                done,
                                total_steps,
                                img.rel_path.clone(),
                            );
                            if let Ok(mut guard) = results_ref.lock() {
                                guard.push((idx, item));
                            }
                        }
                        Err(e) => {
                            if let Ok(mut guard) = err_ref.lock() {
                                guard.get_or_insert(e);
                            }
                            return;
                        }
                    }
                });
            }
        });

        if let Some(err) = first_err.into_inner().ok().flatten() {
            return Err(err);
        }
        let mut items = results
            .into_inner()
            .map_err(|_| "image results lock poisoned".to_owned())?;
        items.sort_by_key(|(idx, _)| *idx);
        Ok(items.into_iter().map(|(_, item)| item).collect())
    })
    .await
    .map_err(|e| format!("image worker pool failed: {e}"))?
}

fn store_single_image(
    img: &WalkedImage,
    content_files: &ContentFiles,
) -> Result<StoredImageWork, String> {
    let prepared = prepare_image_for_import(img)?;
    let byte_len = prepared.bytes.len() as u64;
    let digest = Sha256::digest(&prepared.bytes);
    let sha_hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();

    let already_stored = ContentHash::parse(&sha_hex).is_some_and(|hash| {
        content_files
            .path(&hash)
            .metadata()
            .is_ok_and(|meta| meta.len() == byte_len)
    });

    let (sha256, stored_bytes) = if already_stored {
        (sha_hex, byte_len)
    } else {
        let mut pending = content_files
            .begin()
            .map_err(|e| format!("content_files.begin failed: {e}"))?;
        pending
            .write(&prepared.bytes)
            .map_err(|e| format!("content_files.write failed: {e}"))?;
        let committed = pending
            .commit()
            .map_err(|e| format!("content_files.commit failed: {e}"))?;
        (committed.hash.as_str().to_owned(), committed.size_bytes)
    };

    Ok(StoredImageWork {
        rel_path: img.rel_path.clone(),
        file_name: prepared.file_name,
        mime_type: prepared.mime_type,
        sha256,
        stored_bytes,
        width: prepared.width,
        height: prepared.height,
    })
}

pub async fn convert_notes_parallel(
    notes: Vec<WalkedNote>,
    note_ids: HashMap<String, String>,
    journal_set: HashSet<String>,
    request: RunRequest,
    lookup: VaultLookup,
    cancel_flag: Arc<AtomicBool>,
) -> Result<Vec<ConvertedNoteItem>, String> {
    if notes.is_empty() {
        return Ok(Vec::new());
    }
    tokio::task::spawn_blocking(move || {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get().min(MAX_WORKERS))
            .unwrap_or(4)
            .min(notes.len());
        let next_idx = AtomicUsize::new(0);
        let results: Mutex<Vec<ConvertedNoteItem>> = Mutex::new(Vec::with_capacity(notes.len()));
        let cancelled = AtomicBool::new(false);

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let notes_ref = &notes;
                let ids_ref = &note_ids;
                let journal_ref = &journal_set;
                let req_ref = &request;
                let lookup_ref = &lookup;
                let next_ref = &next_idx;
                let results_ref = &results;
                let cancel_ref = &cancel_flag;
                let cancelled_ref = &cancelled;
                scope.spawn(move || loop {
                    if cancel_ref.load(Ordering::Relaxed) {
                        cancelled_ref.store(true, Ordering::Relaxed);
                        return;
                    }
                    let idx = next_ref.fetch_add(1, Ordering::Relaxed);
                    if idx >= notes_ref.len() {
                        return;
                    }
                    let note = &notes_ref[idx];
                    let Some(note_id) = ids_ref.get(&note.rel_path) else {
                        continue;
                    };
                    let (is_journal, placement) = resolve_note_kind(note, journal_ref, req_ref);
                    let fm_created = note
                        .frontmatter
                        .created_raw
                        .as_deref()
                        .and_then(parse_frontmatter_datetime);
                    let fm_updated = note
                        .frontmatter
                        .updated_raw
                        .as_deref()
                        .and_then(parse_frontmatter_datetime);
                    let (created_at, updated_at, _) = resolve_timestamps(
                        note.parsed_stem.as_ref(),
                        placement,
                        fm_created,
                        fm_updated,
                        &note.abs_path,
                    );
                    let converted = convert_markdown(&note.raw_body, &note.frontmatter, lookup_ref);
                    let item = ConvertedNoteItem {
                        index: idx,
                        rel_path: note.rel_path.clone(),
                        note_id: note_id.clone(),
                        converted_title: note.title.clone(),
                        is_journal,
                        created_at,
                        updated_at,
                        converted,
                    };
                    if let Ok(mut guard) = results_ref.lock() {
                        guard.push(item);
                    }
                });
            }
        });

        if cancelled.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        let mut items = results
            .into_inner()
            .map_err(|_| "note results lock poisoned".to_owned())?;
        items.sort_by_key(|item| item.index);
        Ok(items)
    })
    .await
    .map_err(|e| format!("note worker pool failed: {e}"))?
}

fn resolve_note_kind(
    note: &WalkedNote,
    journal_set: &HashSet<String>,
    request: &RunRequest,
) -> (bool, PeriodPlacement) {
    let in_journal_set = journal_set.contains(&note.rel_path);
    let Some(parsed) = &note.parsed_stem else {
        return (in_journal_set, PeriodPlacement::Start);
    };
    let rule: &PeriodicRule = match parsed.period {
        PeriodKind::Daily => return (in_journal_set, PeriodPlacement::Start),
        PeriodKind::Weekly => &request.periodic.weekly,
        PeriodKind::Monthly => &request.periodic.monthly,
        PeriodKind::Quarterly => &request.periodic.quarterly,
        PeriodKind::Yearly => &request.periodic.yearly,
    };
    if rule.as_journal {
        (true, rule.placement)
    } else {
        (false, PeriodPlacement::Start)
    }
}
