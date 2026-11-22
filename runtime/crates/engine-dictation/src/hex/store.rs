use std::fs;
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use super::hotkey::read_model_from_settings_file;
use super::sync::{
    resolve_hex_models_dir, resolve_mundus_models_root, sync_shared_models_in, MODEL_FORMATS,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelEntry {
    pub id: String,
    pub name: String,
    pub file_name: String,
    pub format: String,
    pub path: String,
    pub size_bytes: u64,
    pub active: bool,
    pub system: bool,
    pub deletable: bool,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LocalModelsInventory {
    pub root: String,
    pub total_bytes: u64,
    pub formats: Vec<String>,
    pub models: Vec<LocalModelEntry>,
}

pub fn list_local_models(data_dir: &Path, hex_support_dir: &Path) -> LocalModelsInventory {
    list_local_models_with_active(data_dir, hex_support_dir, None)
}

pub fn list_local_models_with_active(
    data_dir: &Path,
    hex_support_dir: &Path,
    active_override: Option<&str>,
) -> LocalModelsInventory {
    sync_shared_models_in(data_dir, hex_support_dir);
    let root = resolve_mundus_models_root(data_dir);
    let active_model = active_override
        .map(str::to_owned)
        .or_else(|| read_model_from_settings_file(hex_support_dir));

    let format_dirs = collect_format_dirs(&root);
    let mut models = Vec::new();
    let mut formats = Vec::new();

    for format in format_dirs {
        let dir = root.join(&format);
        let entries = scan_format_dir(&dir, &format, active_model.as_deref());
        if !entries.is_empty() || MODEL_FORMATS.contains(&format.as_str()) {
            if !entries.is_empty() {
                formats.push(format);
            }
            models.extend(entries);
        }
    }

    models.sort_by(|a, b| {
        a.system
            .cmp(&b.system)
            .then_with(|| (!a.active).cmp(&!b.active))
            .then_with(|| format_rank(&a.format).cmp(&format_rank(&b.format)))
            .then_with(|| a.format.cmp(&b.format))
            .then_with(|| b.size_bytes.cmp(&a.size_bytes))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let total_bytes = models.iter().map(|m| m.size_bytes).sum();
    LocalModelsInventory {
        root: root.display().to_string(),
        total_bytes,
        formats,
        models,
    }
}

pub fn delete_local_model(
    data_dir: &Path,
    hex_support_dir: &Path,
    model_id: &str,
) -> Result<LocalModelsInventory, String> {
    let (format, entry_name) = parse_model_id(model_id)?;
    if entry_name.to_ascii_lowercase().starts_with("silero-vad") {
        return Err("Системную модель VAD удалить нельзя".to_owned());
    }

    let root = resolve_mundus_models_root(data_dir);
    let canon_root = fs::canonicalize(&root).map_err(|_| "Каталог моделей не найден".to_owned())?;
    let format_dir = root.join(&format);
    let canon_parent =
        fs::canonicalize(&format_dir).map_err(|_| format!("Модель '{model_id}' не найдена"))?;
    if !canon_parent.starts_with(&canon_root) || canon_parent == canon_root {
        return Err("Некорректный путь модели".to_owned());
    }

    let target = canon_parent.join(&entry_name);
    let meta =
        fs::symlink_metadata(&target).map_err(|_| format!("Модель '{model_id}' не найдена"))?;
    if meta.file_type().is_dir() {
        fs::remove_dir_all(&target).map_err(|e| format!("Не удалось удалить модель: {e}"))?;
    } else {
        fs::remove_file(&target).map_err(|e| format!("Не удалось удалить модель: {e}"))?;
    }

    let sidecar = canon_parent.join(format!("{entry_name}.verified.json"));
    if sidecar.symlink_metadata().is_ok() {
        let _ = fs::remove_file(&sidecar);
    }

    if format == "gguf" {
        let hex_models = resolve_hex_models_dir(hex_support_dir);
        let same_dir = fs::canonicalize(&hex_models)
            .ok()
            .is_some_and(|p| p == canon_parent);
        if !same_dir && hex_models.is_dir() {
            remove_if_exists(&hex_models.join(&entry_name));
            remove_if_exists(&hex_models.join(format!("{entry_name}.verified.json")));
        }
    }

    Ok(list_local_models(data_dir, hex_support_dir))
}

fn parse_model_id(model_id: &str) -> Result<(String, String), String> {
    let trimmed = model_id.trim();
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() != 2 {
        return Err("Некорректный идентификатор модели".to_owned());
    }
    let format = parts[0];
    let name = parts[1];
    validate_segment(format)?;
    validate_segment(name)?;
    Ok((format.to_owned(), name.to_owned()))
}

fn validate_segment(seg: &str) -> Result<(), String> {
    if seg.is_empty()
        || seg.starts_with('.')
        || seg.contains("..")
        || seg.contains('/')
        || seg.contains('\\')
        || seg.contains('\0')
    {
        return Err("Некорректный идентификатор модели".to_owned());
    }
    let mut comps = Path::new(seg).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err("Некорректный идентификатор модели".to_owned()),
    }
}

fn remove_if_exists(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

fn collect_format_dirs(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for known in MODEL_FORMATS {
        if root.join(known).is_dir() {
            out.push(known.to_owned());
        }
    }
    let Ok(entries) = fs::read_dir(root) else {
        return out;
    };
    let mut extra = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with('.') || name == "dictation" || MODEL_FORMATS.contains(&name.as_str()) {
            continue;
        }
        if has_visible_model_entry(&entry.path()) {
            extra.push(name);
        }
    }
    extra.sort();
    out.extend(extra);
    out
}

fn has_visible_model_entry(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| !is_ignored_entry(name))
    })
}

fn scan_format_dir(dir: &Path, format: &str, active_model: Option<&str>) -> Vec<LocalModelEntry> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        if is_ignored_entry(&file_name) {
            continue;
        }
        let is_dir = path.is_dir();
        let size_bytes = entry_size_bytes(&path);
        let lower = file_name.to_ascii_lowercase();
        let system = lower.starts_with("silero-vad");
        let deletable = !system;
        let active =
            !system && active_model.is_some_and(|active| model_matches_active(&file_name, active));
        let name = friendly_model_name(&file_name);
        out.push(LocalModelEntry {
            id: format!("{format}/{file_name}"),
            name,
            file_name,
            format: format.to_owned(),
            path: path.display().to_string(),
            size_bytes,
            active,
            system,
            deletable,
            is_dir,
        });
    }
    out
}

fn is_ignored_entry(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with('.')
        || lower.ends_with(".verified.json")
        || lower.ends_with(".tmp")
        || lower.ends_with(".part")
        || lower.ends_with(".download")
        || lower == ".download.lock"
}

fn entry_size_bytes(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.file_type().is_symlink() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| entry_size_bytes(&entry.path()))
        .sum()
}

fn format_rank(format: &str) -> usize {
    MODEL_FORMATS
        .iter()
        .position(|f| *f == format)
        .unwrap_or(MODEL_FORMATS.len())
}

fn strip_model_extension(name: &str) -> &str {
    for ext in [
        ".gguf",
        ".onnx",
        ".coreml",
        ".mlmodelc",
        ".mlx",
        ".safetensors",
        ".bin",
    ] {
        if let Some(stem) = name.strip_suffix(ext).or_else(|| {
            name.to_ascii_lowercase()
                .ends_with(ext)
                .then(|| &name[..name.len() - ext.len()])
        }) {
            return stem;
        }
    }
    name
}

fn is_quant_suffix(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "f16" | "f32" | "fp16" | "fp32" | "bf16" | "int8" | "int4"
    ) {
        return true;
    }
    let bytes = lower.as_bytes();
    bytes.len() >= 2 && bytes[0] == b'q' && bytes[1].is_ascii_digit()
}

fn strip_quant_suffix(stem: &str) -> &str {
    if let Some((head, tail)) = stem.rsplit_once('-') {
        if !head.is_empty() && is_quant_suffix(tail) {
            return head;
        }
    }
    if let Some((head, tail)) = stem.rsplit_once('_') {
        if !head.is_empty() && is_quant_suffix(tail) {
            return head;
        }
    }
    stem
}

fn normalize_key(raw: &str) -> String {
    let stem = strip_quant_suffix(strip_model_extension(raw.trim()));
    stem.to_ascii_lowercase()
        .replace(['_', ' '], "-")
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn model_matches_active(file_name: &str, active: &str) -> bool {
    let norm_file = normalize_key(file_name);
    let norm_active = normalize_key(active);
    if norm_file.is_empty() || norm_active.is_empty() {
        return false;
    }
    norm_file == norm_active
        || norm_file.starts_with(&format!("{norm_active}-"))
        || norm_active.starts_with(&format!("{norm_file}-"))
}

fn friendly_model_name(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    if lower.starts_with("silero-vad") {
        return "Silero VAD (системная)".to_owned();
    }
    let norm = normalize_key(file_name);
    if norm == "parakeet-ultra" || norm.starts_with("parakeet-ultra-") {
        return "Parakeet Ultra".to_owned();
    }
    if norm == "parakeet-unified-en" || norm.starts_with("parakeet-unified-en-") {
        return "Parakeet Unified English".to_owned();
    }
    let clean = strip_quant_suffix(strip_model_extension(file_name));
    let words: Vec<String> = clean
        .split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(capitalize_token)
        .collect();
    if words.is_empty() {
        file_name.to_owned()
    } else {
        words.join(" ")
    }
}

fn capitalize_token(token: &str) -> String {
    let lower = token.to_ascii_lowercase();
    if lower.starts_with('v') && lower[1..].chars().all(|c| c.is_ascii_digit() || c == '.') {
        return lower;
    }
    if lower.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return lower;
    }
    let mut chars = token.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}
