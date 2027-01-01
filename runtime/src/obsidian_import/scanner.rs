//! Builds the interactive `ScanPlan` summary for `import.obsidian.scan`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Instant;

use super::dates::{format_period_boundary, parse_frontmatter_datetime, resolve_timestamps};
use super::types::{
    FileCandidate, FolderCandidate, ImageInventory, PeriodKind, PeriodPlacement,
    PeriodicBucketSummary, ScanPlan, ScanStats,
};
use super::walk::{walk_vault, WalkedImage};
use super::wikilinks::{clean_link_target, normalize_target};

pub fn scan_vault(vault_path: &Path) -> Result<ScanPlan, String> {
    let started = Instant::now();
    let walk = walk_vault(vault_path)?;

    let mut known_targets: HashSet<String> = HashSet::new();
    for note in &walk.notes {
        let norm = normalize_target(&note.rel_path);
        known_targets.insert(norm.strip_suffix(".md").unwrap_or(&norm).to_owned());
        known_targets.insert(note.stem.trim().to_lowercase());
        for alias in &note.frontmatter.aliases {
            known_targets.insert(alias.trim().to_lowercase());
        }
    }

    let mut folder_map: BTreeMap<String, FolderCandidate> = BTreeMap::new();
    let mut files = Vec::with_capacity(walk.notes.len());
    let mut periodic_buckets: HashMap<PeriodKind, (usize, String, String, String)> = HashMap::new();
    let mut all_tags: HashSet<String> = HashSet::new();
    let mut total_links = 0usize;
    let mut unresolved_links = 0usize;
    let mut suggested_journal_count = 0usize;
    let mut maybe_journal_count = 0usize;

    for note in &walk.notes {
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
        let (resolved_date, _, date_source) = resolve_timestamps(
            note.parsed_stem.as_ref(),
            PeriodPlacement::End,
            fm_created,
            fm_updated,
            &note.abs_path,
        );

        for tag in &note.tags {
            all_tags.insert(tag.to_lowercase());
        }
        total_links += note.links_count;
        for target in &note.wiki_targets {
            let clean = clean_link_target(target);
            let no_ext = clean.strip_suffix(".md").unwrap_or(&clean);
            let leaf = no_ext.rsplit('/').next().unwrap_or(no_ext);
            if !known_targets.contains(no_ext) && !known_targets.contains(leaf) {
                unresolved_links += 1;
            }
        }

        if let Some(period) = note.period {
            if period != PeriodKind::Daily {
                if let Some(parsed) = &note.parsed_stem {
                    let start_s = format_period_boundary(parsed.start_date);
                    let end_s = format_period_boundary(parsed.end_date);
                    periodic_buckets
                        .entry(period)
                        .and_modify(|e| e.0 += 1)
                        .or_insert_with(|| (1, note.title.clone(), start_s, end_s));
                }
            }
        }

        if note.suggested_journal {
            suggested_journal_count += 1;
        } else if note.maybe_journal {
            maybe_journal_count += 1;
        }

        let folder_entry =
            folder_map
                .entry(note.folder.clone())
                .or_insert_with(|| FolderCandidate {
                    path: note.folder.clone(),
                    name: if note.folder.is_empty() {
                        "(корень хранилища)".to_owned()
                    } else {
                        note.folder
                            .rsplit('/')
                            .next()
                            .unwrap_or(&note.folder)
                            .to_owned()
                    },
                    file_count: 0,
                    suggested_journal_count: 0,
                    maybe_journal: false,
                    reason: None,
                });
        folder_entry.file_count += 1;
        if note.suggested_journal {
            folder_entry.suggested_journal_count += 1;
            if folder_entry.reason.is_none() {
                folder_entry.reason = note.reason.clone();
            }
        }
        if note.maybe_journal {
            folder_entry.maybe_journal = true;
            if folder_entry.reason.is_none() {
                folder_entry.reason = note.reason.clone();
            }
        }

        files.push(FileCandidate {
            rel_path: note.rel_path.clone(),
            title: note.title.clone(),
            folder: note.folder.clone(),
            suggested_journal: note.suggested_journal,
            maybe_journal: note.maybe_journal,
            reason: note.reason.clone(),
            period: note.period,
            resolved_date,
            date_source: date_source.to_owned(),
            size_bytes: note.size_bytes,
            tags_count: note.tags.len(),
            links_count: note.links_count,
            embeds_count: note.embeds_count,
        });
    }

    let mut periodic_summary = Vec::new();
    for kind in [
        PeriodKind::Weekly,
        PeriodKind::Monthly,
        PeriodKind::Quarterly,
        PeriodKind::Yearly,
    ] {
        if let Some((count, sample_title, sample_start_date, sample_end_date)) =
            periodic_buckets.remove(&kind)
        {
            periodic_summary.push(PeriodicBucketSummary {
                kind,
                count,
                sample_title,
                sample_start_date,
                sample_end_date,
            });
        }
    }

    let images = summarize_images(&walk.images);
    let total_markdown = files.len();

    Ok(ScanPlan {
        vault_path: walk.vault_root.to_string_lossy().into_owned(),
        vault_name: walk.vault_name,
        config: walk.config,
        folders: folder_map.into_values().collect(),
        files,
        periodic_summary,
        images,
        skipped: walk.skipped,
        stats: ScanStats {
            total_markdown,
            suggested_journal_count,
            maybe_journal_count,
            regular_notes_count: total_markdown.saturating_sub(suggested_journal_count),
            total_links,
            unresolved_links,
            total_tags: all_tags.len(),
            scan_duration_ms: started.elapsed().as_millis() as u64,
        },
    })
}

fn summarize_images(images: &[WalkedImage]) -> ImageInventory {
    let mut inv = ImageInventory::default();
    for img in images {
        inv.total_count += 1;
        inv.total_bytes += img.size_bytes;
        if img.over_limit {
            inv.over_limit_count += 1;
        }
    }
    inv
}
