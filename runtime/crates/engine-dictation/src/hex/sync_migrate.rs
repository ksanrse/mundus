use std::fs;
use std::io;
use std::path::Path;

use super::{resolve_mundus_format_dir, resolve_mundus_models_root};

pub(super) fn migrate_legacy_dictation_models(mundus_data_dir: &Path) {
    let root = resolve_mundus_models_root(mundus_data_dir);
    let legacy_dir = root.join("dictation");
    if !legacy_dir.is_dir() {
        return;
    }
    let gguf_dir = resolve_mundus_format_dir(mundus_data_dir, "gguf");
    let _ = fs::create_dir_all(&gguf_dir);
    let Ok(entries) = fs::read_dir(&legacy_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if path.is_file() && (lower.ends_with(".gguf") || lower.ends_with(".verified.json")) {
            let _ = move_entry_no_overwrite(&path, &gguf_dir.join(name));
        } else if path.is_dir() && dir_contains_extension(&path, "onnx") {
            let onnx_dir = resolve_mundus_format_dir(mundus_data_dir, "onnx");
            if fs::create_dir_all(&onnx_dir).is_ok() {
                let _ = move_entry_no_overwrite(&path, &onnx_dir.join(name));
            }
        }
    }
    if fs::read_dir(&legacy_dir).is_ok_and(|mut it| it.next().is_none()) {
        let _ = fs::remove_dir(&legacy_dir);
    }
}

fn dir_contains_extension(dir: &Path, ext: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && dir_contains_extension(&path, ext) {
            return true;
        }
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            return true;
        }
    }
    false
}

fn move_entry_no_overwrite(src: &Path, dst: &Path) -> io::Result<()> {
    if dst.symlink_metadata().is_ok() {
        return Ok(());
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(err) if src.is_file() => {
            if fs::hard_link(src, dst).is_ok() || fs::copy(src, dst).is_ok() {
                fs::remove_file(src)
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}
