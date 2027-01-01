//! Three-pass idempotent Obsidian vault importer into Mundus Core + `ContentFiles`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::{SecondsFormat, Utc};
use kernel::content_files::ContentFiles;
use serde_json::{json, Value};

use crate::mundus_core_host::MundusCoreHost;

use super::core_ops::{
    classify_object_change, deterministic_id, preload_link_ids, preload_objects,
    truncate_description, update_progress, upsert_links_batch, upsert_objects_batch, UpsertOutcome,
};
use super::types::{ImportJobStatus, ImportReport, RunRequest};
use super::walk::{walk_vault, WalkedImage};
use super::wikilinks::{push_unique, VaultLookup};
use super::workers::{convert_notes_parallel, process_images_parallel};

const OBJECT_BATCH_SIZE: usize = 150;
const LINK_BATCH_SIZE: usize = 300;

pub async fn run_import(
    request: RunRequest,
    host: Arc<MundusCoreHost>,
    content_files: ContentFiles,
    status_slot: Arc<Mutex<Option<ImportJobStatus>>>,
    cancel_flag: Arc<AtomicBool>,
) -> Result<ImportReport, String> {
    let started = Instant::now();
    update_progress(&status_slot, "scanning", 0, 0, String::new());
    let walk = walk_vault(Path::new(&request.vault_path))?;
    let vault_key = walk.vault_root.to_string_lossy().into_owned();

    let journal_set: HashSet<String> = request
        .journal_paths
        .iter()
        .map(|p| p.replace('\\', "/"))
        .collect();

    let total_steps = walk.images.len() + walk.notes.len();
    let mut report = ImportReport {
        vault_path: vault_key.clone(),
        skipped_templates: walk.skipped.templates,
        skipped_unsupported: walk.skipped.unsupported.len(),
        ..ImportReport::default()
    };

    let existing_objects = preload_objects(&host, &["core.note", "core.tag", "core.image"]).await?;
    let existing_links = preload_link_ids(&host).await?;

    let mut lookup = VaultLookup::default();
    let mut note_ids: HashMap<String, String> = HashMap::with_capacity(walk.notes.len());
    for note in &walk.notes {
        let id = deterministic_id("obsidian:note", &format!("{vault_key}\0{}", note.rel_path));
        lookup.register_note(&note.rel_path, &note.stem, &note.frontmatter.aliases, &id);
        note_ids.insert(note.rel_path.clone(), id);
    }

    // Pass 1: store images in ContentFiles in parallel + batch upsert core.image@0.1.0.
    let mut valid_images: Vec<WalkedImage> = Vec::with_capacity(walk.images.len());
    for img in &walk.images {
        if img.over_limit {
            report.images_skipped_over_limit += 1;
        } else {
            valid_images.push(img.clone());
        }
    }
    let stored_images = process_images_parallel(
        valid_images,
        content_files,
        status_slot.clone(),
        cancel_flag.clone(),
        total_steps,
    )
    .await?;

    let now_rfc = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut seen_image_ids: HashSet<String> = HashSet::with_capacity(stored_images.len());
    let mut image_writes: Vec<Value> = Vec::new();
    for item in stored_images {
        let address = format!("mundus://image/{}", item.sha256);
        lookup.register_image(&item.rel_path, &item.file_name, &address);
        report.images_stored_bytes += item.stored_bytes;
        report.images_stored += 1;

        let image_id = format!("image:{}", item.sha256);
        if seen_image_ids.insert(image_id.clone()) {
            let resolution = match (item.width, item.height) {
                (Some(w), Some(h)) => Some(format!("{w}x{h}")),
                _ => None,
            };
            let props = json!({
                "fileName": item.file_name,
                "mimeType": item.mime_type,
                "sizeBytes": item.stored_bytes,
                "width": item.width,
                "height": item.height,
                "resolution": resolution,
                "altText": "",
                "extensions": { "sha256": item.sha256 }
            });
            let content = json!({});
            let outcome = classify_object_change(
                existing_objects.get(&image_id),
                &item.file_name,
                &content,
                &props,
                None,
            );
            if !matches!(outcome, UpsertOutcome::Unchanged) {
                let created_at = existing_objects
                    .get(&image_id)
                    .and_then(|r| r.get("createdAt"))
                    .and_then(Value::as_str)
                    .unwrap_or(&now_rfc);
                image_writes.push(json!({
                    "id": image_id,
                    "typeId": "core.image",
                    "typeVersion": "0.1.0",
                    "title": item.file_name,
                    "contentJson": content,
                    "propsJson": props,
                    "createdAt": created_at,
                    "updatedAt": now_rfc,
                    "deletedAt": null
                }));
            }
        }
    }
    for chunk in image_writes.chunks(OBJECT_BATCH_SIZE) {
        upsert_objects_batch(&host, chunk).await?;
    }

    // Pass 2: convert markdown in parallel, diff against preloaded objects, batch upsert.
    let img_done = walk.images.len();
    let converted_notes = convert_notes_parallel(
        walk.notes,
        note_ids,
        journal_set,
        request,
        lookup,
        cancel_flag.clone(),
    )
    .await?;

    let mut object_writes: Vec<Value> = Vec::new();
    let mut created_tags: HashSet<String> = HashSet::new();
    let mut pending_links: Vec<Value> = Vec::new();
    let mut seen_link_ids: HashSet<String> = HashSet::new();
    let mut pending_related: Vec<(String, String)> = Vec::new();

    for (pos, work) in converted_notes.into_iter().enumerate() {
        let note = &work.converted;
        for missing in &note.unresolved_links {
            push_unique(&mut report.unresolved_links, missing);
        }
        let props = json!({
            "kind": if work.is_journal { "journal" } else { "note" },
            "description": truncate_description(&note.plain_text, 240)
        });
        let title = &work.converted_title;
        let outcome = classify_object_change(
            existing_objects.get(&work.note_id),
            title,
            &note.doc,
            &props,
            Some(&work.created_at),
        );
        match outcome {
            UpsertOutcome::Created => report.created += 1,
            UpsertOutcome::Updated => report.updated += 1,
            UpsertOutcome::Unchanged => report.unchanged += 1,
        }
        if !matches!(outcome, UpsertOutcome::Unchanged) {
            object_writes.push(json!({
                "id": work.note_id,
                "typeId": "core.note",
                "typeVersion": "0.2.0",
                "title": title,
                "contentJson": note.doc,
                "propsJson": props,
                "createdAt": work.created_at,
                "updatedAt": work.updated_at,
                "deletedAt": null
            }));
        }
        if work.is_journal {
            report.journal_imported += 1;
        } else {
            report.notes_imported += 1;
        }

        for tag in &note.tags {
            let tag_key = tag.trim().to_lowercase();
            if tag_key.is_empty() {
                continue;
            }
            let tag_id = deterministic_id("tag:obsidian", &tag_key);
            if created_tags.insert(tag_id.clone()) {
                let tag_content = json!({ "type": "doc", "content": [{ "type": "paragraph" }] });
                let tag_props = json!({ "color": null, "extensions": {} });
                let tag_outcome = classify_object_change(
                    existing_objects.get(&tag_id),
                    tag.trim(),
                    &tag_content,
                    &tag_props,
                    None,
                );
                if matches!(tag_outcome, UpsertOutcome::Created) {
                    report.tags_created += 1;
                }
                if !matches!(tag_outcome, UpsertOutcome::Unchanged) {
                    let created_at = existing_objects
                        .get(&tag_id)
                        .and_then(|r| r.get("createdAt"))
                        .and_then(Value::as_str)
                        .unwrap_or(&now_rfc);
                    object_writes.push(json!({
                        "id": tag_id,
                        "typeId": "core.tag",
                        "typeVersion": "0.1.0",
                        "title": tag.trim(),
                        "contentJson": tag_content,
                        "propsJson": tag_props,
                        "createdAt": created_at,
                        "updatedAt": now_rfc,
                        "deletedAt": null
                    }));
                }
            }
            let link_id =
                deterministic_id("link:obsidian", &format!("{}\0tag\0{tag_id}", work.note_id));
            if seen_link_ids.insert(link_id.clone()) && !existing_links.contains(&link_id) {
                pending_links.push(json!({
                    "id": link_id,
                    "sourceObjectId": work.note_id,
                    "targetObjectId": tag_id,
                    "linkType": "tag",
                    "createdAt": now_rfc
                }));
                report.links_created += 1;
            }
        }

        for target_id in &note.related_note_ids {
            if target_id != &work.note_id {
                pending_related.push((work.note_id.clone(), target_id.clone()));
            }
        }
        if pos % 50 == 0 {
            update_progress(
                &status_slot,
                "notes",
                img_done + pos,
                total_steps,
                work.rel_path,
            );
        }
    }

    let total_batches = object_writes.len().div_ceil(OBJECT_BATCH_SIZE).max(1);
    for (idx, chunk) in object_writes.chunks(OBJECT_BATCH_SIZE).enumerate() {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        upsert_objects_batch(&host, chunk).await?;
        let progress = img_done + ((idx + 1) * (total_steps - img_done)) / total_batches;
        update_progress(&status_slot, "notes", progress, total_steps, String::new());
    }

    // Pass 3: batch upsert note -> note related links and tag links.
    update_progress(
        &status_slot,
        "links",
        total_steps,
        total_steps,
        String::new(),
    );
    for (src, dst) in pending_related {
        let link_id = deterministic_id("link:obsidian", &format!("{src}\0related\0{dst}"));
        if seen_link_ids.insert(link_id.clone()) && !existing_links.contains(&link_id) {
            pending_links.push(json!({
                "id": link_id,
                "sourceObjectId": src,
                "targetObjectId": dst,
                "linkType": "related",
                "createdAt": now_rfc
            }));
            report.links_created += 1;
        }
    }
    for chunk in pending_links.chunks(LINK_BATCH_SIZE) {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        upsert_links_batch(&host, chunk).await?;
    }

    report.duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    update_progress(
        &status_slot,
        "done",
        total_steps,
        total_steps,
        String::new(),
    );
    Ok(report)
}
