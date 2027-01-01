//! Directory traversal and note/image classification shared by scan and run.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::config::{normalize_rel_folder, read_vault_config};
use super::dates::{
    folder_matches_prefix, has_journal_tag, is_default_template_folder,
    is_known_journal_folder_name, parse_date_from_stem, period_from_tags, ParsedDate,
};
use super::frontmatter::{split_frontmatter, Frontmatter};
use super::images::{classify_image_ext, MAX_IMAGE_BYTES};
use super::types::{ObsidianVaultConfig, PeriodKind, SkippedEntry, SkippedSummary};
use super::wikilinks::quick_scan_refs;

#[derive(Debug, Clone)]
pub struct WalkedNote {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub folder: String,
    pub stem: String,
    pub title: String,
    pub size_bytes: u64,
    pub raw_body: String,
    pub frontmatter: Frontmatter,
    pub parsed_stem: Option<ParsedDate>,
    pub period: Option<PeriodKind>,
    pub suggested_journal: bool,
    pub maybe_journal: bool,
    pub reason: Option<String>,
    pub tags: Vec<String>,
    pub links_count: usize,
    pub embeds_count: usize,
    pub wiki_targets: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct WalkedImage {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub file_name: String,
    pub ext: String,
    pub mime_type: &'static str,
    pub size_bytes: u64,
    pub over_limit: bool,
}

#[derive(Debug, Clone)]
pub struct VaultWalk {
    pub vault_root: PathBuf,
    pub vault_name: String,
    pub config: ObsidianVaultConfig,
    pub notes: Vec<WalkedNote>,
    pub images: Vec<WalkedImage>,
    pub skipped: SkippedSummary,
}

pub fn walk_vault(vault_path: &Path) -> Result<VaultWalk, String> {
    if !vault_path.is_dir() {
        return Err(format!(
            "Vault folder does not exist: {}",
            vault_path.display()
        ));
    }
    let vault_root = std::fs::canonicalize(vault_path).unwrap_or_else(|_| vault_path.to_path_buf());
    let vault_name = vault_root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Vault")
        .to_owned();
    let config = read_vault_config(&vault_root);

    let mut notes = Vec::new();
    let mut images = Vec::new();
    let mut skipped = SkippedSummary::default();
    let mut dirs = vec![vault_root.clone()];

    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut sorted: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        sorted.sort();
        for path in sorted {
            let Some(name) = path
                .file_name()
                .and_then(|s| s.to_str())
                .map(ToOwned::to_owned)
            else {
                continue;
            };
            if name.starts_with('.') {
                skipped.hidden += 1;
                continue;
            }
            let Ok(rel) = path.strip_prefix(&vault_root) else {
                continue;
            };
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                if is_template_path(&rel_str, &config) {
                    skipped.templates += 1;
                } else if is_script_folder(&name) {
                    skipped.scripts += 1;
                } else {
                    dirs.push(path);
                }
                continue;
            }
            if is_template_path(&rel_str, &config) {
                skipped.templates += 1;
                continue;
            }
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            let size_bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

            if ext == "md" {
                if let Some(note) = read_walked_note(&path, &rel_str, size_bytes, &config) {
                    notes.push(note);
                }
            } else if let Some(mime_type) = classify_image_ext(&ext) {
                let over_limit = size_bytes > MAX_IMAGE_BYTES;
                images.push(WalkedImage {
                    abs_path: path,
                    rel_path: rel_str,
                    file_name: name,
                    ext,
                    mime_type,
                    size_bytes,
                    over_limit,
                });
            } else if matches!(ext.as_str(), "js" | "ts" | "css" | "mjs" | "cjs") {
                skipped.scripts += 1;
            } else if skipped.unsupported.len() < 100 {
                skipped.unsupported.push(SkippedEntry {
                    rel_path: rel_str,
                    reason: if ext.is_empty() {
                        "file without extension".to_owned()
                    } else {
                        format!("unsupported .{ext}")
                    },
                });
            }
        }
    }

    apply_folder_date_heuristic(&mut notes);
    notes.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    images.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));

    Ok(VaultWalk {
        vault_root,
        vault_name,
        config,
        notes,
        images,
        skipped,
    })
}

fn read_walked_note(
    abs_path: &Path,
    rel_path: &str,
    size_bytes: u64,
    config: &ObsidianVaultConfig,
) -> Option<WalkedNote> {
    let raw = std::fs::read_to_string(abs_path).ok()?;
    let (frontmatter, body) = split_frontmatter(&raw);
    let body = body.to_owned();
    let stem = abs_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_owned();
    let folder = rel_path
        .rsplit_once('/')
        .map(|(f, _)| f.to_owned())
        .unwrap_or_default();
    let title = frontmatter.title.clone().unwrap_or_else(|| stem.clone());

    let (refs, inline_tags) = quick_scan_refs(&body);
    let mut tags = frontmatter.tags.clone();
    for t in inline_tags {
        if !tags.iter().any(|e| e.eq_ignore_ascii_case(&t)) {
            tags.push(t);
        }
    }
    let links_count = refs.iter().filter(|r| !r.is_embed).count();
    let embeds_count = refs.iter().filter(|r| r.is_embed).count();
    let wiki_targets: Vec<String> = refs
        .into_iter()
        .filter(|r| !r.is_embed)
        .map(|r| r.target)
        .collect();

    let parsed_stem = parse_date_from_stem(&stem, config.daily_format.as_deref());
    let period = parsed_stem
        .as_ref()
        .map(|p| p.period)
        .or_else(|| period_from_tags(&tags));
    let (suggested_journal, maybe_journal, reason) =
        classify_note(&folder, parsed_stem.as_ref(), period, &tags, config);

    Some(WalkedNote {
        abs_path: abs_path.to_path_buf(),
        rel_path: rel_path.to_owned(),
        folder,
        stem,
        title,
        size_bytes,
        raw_body: body,
        frontmatter,
        parsed_stem,
        period,
        suggested_journal,
        maybe_journal,
        reason,
        tags,
        links_count,
        embeds_count,
        wiki_targets,
    })
}

fn classify_note(
    folder: &str,
    parsed_stem: Option<&ParsedDate>,
    period: Option<PeriodKind>,
    tags: &[String],
    config: &ObsidianVaultConfig,
) -> (bool, bool, Option<String>) {
    if let Some(p) = period {
        if p != PeriodKind::Daily {
            return (false, false, Some(format!("периодическая ({p:?})")));
        }
    }
    if let Some(daily_dir) = &config.daily_folder {
        if folder_matches_prefix(folder, daily_dir) {
            return (
                true,
                false,
                Some("папка Daily Notes из .obsidian".to_owned()),
            );
        }
    }
    if folder.split('/').any(is_known_journal_folder_name) {
        return (true, false, Some("название папки дневника".to_owned()));
    }
    if period == Some(PeriodKind::Daily) && has_journal_tag(tags) {
        return (true, false, Some("тег дневника и дата".to_owned()));
    }
    if parsed_stem.is_some_and(|p| p.period == PeriodKind::Daily) {
        return (false, true, Some("имя файла — дата".to_owned()));
    }
    if has_journal_tag(tags) {
        return (false, true, Some("тег дневника".to_owned()));
    }
    (false, false, None)
}

fn apply_folder_date_heuristic(notes: &mut [WalkedNote]) {
    let mut counts: HashMap<String, (usize, usize)> = HashMap::new();
    for note in notes.iter() {
        let entry = counts.entry(note.folder.clone()).or_insert((0, 0));
        entry.0 += 1;
        if note
            .parsed_stem
            .as_ref()
            .is_some_and(|p| p.period == PeriodKind::Daily)
        {
            entry.1 += 1;
        }
    }
    for note in notes.iter_mut() {
        if note.suggested_journal || note.period.is_some_and(|p| p != PeriodKind::Daily) {
            continue;
        }
        if let Some(&(total, dated)) = counts.get(&note.folder) {
            if total >= 3 && dated * 5 >= total * 4 {
                note.maybe_journal = true;
                if note.reason.is_none() {
                    note.reason = Some("большинство файлов в папке названы датами".to_owned());
                }
            }
        }
    }
}

fn is_template_path(rel_path: &str, config: &ObsidianVaultConfig) -> bool {
    is_default_template_folder(rel_path)
        || config
            .template_folders
            .iter()
            .any(|tpl| folder_matches_prefix(rel_path, &normalize_rel_folder(tpl)))
}

fn is_script_folder(name: &str) -> bool {
    matches!(
        name.to_lowercase().as_str(),
        "scripts" | "node_modules" | ".trash"
    )
}
