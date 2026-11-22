use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::{
    base_url, build_client, default_support_dir, platform_support_dir, read_discovery,
    DiscoveryRecord, SETTINGS_FILENAME,
};

pub const MODEL_FORMATS: [&str; 4] = ["gguf", "coreml", "mlx", "onnx"];

#[derive(Debug, Serialize, Deserialize)]
struct VerifiedReceipt {
    bytes: u64,
    sha256: String,
    modified_ns: u128,
}

pub fn ensure_hex_parakeet_ultra_enabled() {
    let support_dir = default_support_dir();
    let _ = ensure_parakeet_ultra_on_disk(&support_dir);
    if let Ok(record) = read_discovery(&support_dir) {
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let client = build_client();
                let _ = ensure_parakeet_ultra_live(&client, &record).await;
            });
        }
    }
}

pub fn ensure_parakeet_ultra_on_disk(support_dir: &Path) -> Result<bool, String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    let already = root
        .get("labs")
        .and_then(Value::as_object)
        .and_then(|labs| labs.get("parakeet_ultra"))
        .and_then(Value::as_bool)
        == Some(true);
    if already {
        return Ok(false);
    }
    let labs = root
        .entry("labs".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !labs.is_object() {
        *labs = Value::Object(Map::new());
    }
    if let Some(labs_obj) = labs.as_object_mut() {
        labs_obj.insert("parakeet_ultra".to_owned(), Value::Bool(true));
    }
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex settings failed: {e}"))?;
    Ok(true)
}

pub(crate) async fn ensure_parakeet_ultra_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
) -> Result<(), String> {
    send_settings_set_live(client, record, "labs.parakeet_ultra", "true").await
}

pub fn read_hex_enable_on_launch(support_dir: &Path) -> Option<bool> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let root = read_settings_object(&path);
    root.get("enable_on_launch").and_then(Value::as_bool)
}

pub fn set_hex_enable_on_launch_on_disk(support_dir: &Path, enabled: bool) -> Result<(), String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    root.insert("enable_on_launch".to_owned(), Value::Bool(enabled));
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex enable_on_launch failed: {e}"))
}

pub(crate) async fn set_hex_enable_on_launch_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    enabled: bool,
) -> Result<(), String> {
    let value = if enabled { "true" } else { "false" };
    send_settings_set_live(client, record, "enable_on_launch", value).await
}

async fn send_settings_set_live(
    client: &reqwest::Client,
    record: &DiscoveryRecord,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "settings-set",
            "key": key,
            "value": value,
        }))
        .send()
        .await
        .map_err(|e| format!("Hex settings-set failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Hex settings-set HTTP {}", resp.status()));
    }
    Ok(())
}

pub async fn set_launch_on_login(
    support_dir: &Path,
    data_dir: &Path,
    mundus_hotkey: &str,
    enabled: bool,
) -> Result<super::HexStatus, String> {
    set_hex_enable_on_launch_on_disk(support_dir, enabled)?;
    if let Ok(record) = read_discovery(support_dir) {
        let client = build_client();
        if super::verify_health(&client, &record).await.is_ok() {
            let _ = set_hex_enable_on_launch_live(&client, &record, enabled).await;
        }
    }
    Ok(super::probe_status_with_data_dir(support_dir, Some(data_dir), mundus_hotkey).await)
}

pub fn persist_selected_model_on_disk(support_dir: &Path, model_id: &str) -> Result<(), String> {
    let path = support_dir.join(SETTINGS_FILENAME);
    let mut root = read_settings_object(&path);
    let transcription = root
        .entry("transcription".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if !transcription.is_object() {
        *transcription = Value::Object(Map::new());
    }
    if let Some(obj) = transcription.as_object_mut() {
        obj.insert("model".to_owned(), Value::String(model_id.to_owned()));
    }
    engine_base::lock_file::write_owner_only_json(&path, &Value::Object(root))
        .map_err(|e| format!("write Hex model setting failed: {e}"))
}

fn read_settings_object(path: &Path) -> Map<String, Value> {
    let Ok(bytes) = fs::read(path) else {
        return Map::new();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub fn resolve_mundus_models_root(mundus_data_dir: &Path) -> PathBuf {
    let is_roaming_default =
        engine_base::data_dir::mundus_config_dir().ok().as_deref() == Some(mundus_data_dir);
    if is_roaming_default {
        if let Some(local) = engine_base::data_dir::mundus_local_data_dir() {
            return local.join("models");
        }
    }
    mundus_data_dir.join("models")
}

pub fn resolve_mundus_format_dir(mundus_data_dir: &Path, format: &str) -> PathBuf {
    resolve_mundus_models_root(mundus_data_dir).join(format)
}

pub fn resolve_mundus_models_dir(mundus_data_dir: &Path) -> PathBuf {
    resolve_mundus_format_dir(mundus_data_dir, "gguf")
}

pub fn resolve_hex_models_dir(hex_support_dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let env_override =
            std::env::var_os("HEX_APPLICATION_SUPPORT_DIR").is_some_and(|v| !v.is_empty());
        if !env_override && hex_support_dir == platform_support_dir() {
            if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
                let candidate = PathBuf::from(local).join("hex").join("models");
                if candidate.is_dir() {
                    return candidate;
                }
            }
        }
    }
    let _ = platform_support_dir;
    hex_support_dir.join("models")
}

pub fn sync_shared_models(mundus_data_dir: &Path) {
    sync_shared_models_in(mundus_data_dir, &default_support_dir());
}

pub fn sync_shared_models_in(mundus_data_dir: &Path, hex_support_dir: &Path) {
    // TODO(unified-dictation): extend bidirectional settings and model alias sync
    // when additional dictation providers (e.g. Handy) are added.
    let mundus_gguf = resolve_mundus_models_dir(mundus_data_dir);
    let _ = fs::create_dir_all(&mundus_gguf);
    migrate_legacy_dictation_models(mundus_data_dir);

    let hex_models = resolve_hex_models_dir(hex_support_dir);
    if let (Ok(canon_hex), Ok(canon_gguf)) = (
        fs::canonicalize(&hex_models),
        fs::canonicalize(&mundus_gguf),
    ) {
        if canon_hex == canon_gguf {
            ensure_all_gguf_receipts(&mundus_gguf);
            return;
        }
    }

    #[cfg(unix)]
    if try_link_hex_dir_to_mundus(&hex_models, &mundus_gguf) {
        ensure_all_gguf_receipts(&mundus_gguf);
        return;
    }

    sync_files_bidirectionally(&mundus_gguf, &hex_models);
}

#[cfg(unix)]
fn try_link_hex_dir_to_mundus(hex_models: &Path, mundus_gguf: &Path) -> bool {
    if has_active_download(hex_models) {
        return false;
    }
    match hex_models.symlink_metadata() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = hex_models.parent() {
                if fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            std::os::unix::fs::symlink(mundus_gguf, hex_models).is_ok()
        }
        Err(_) => false,
        Ok(meta) if meta.file_type().is_symlink() => false,
        Ok(meta) if meta.file_type().is_dir() => {
            copy_hex_regular_files_to_mundus(hex_models, mundus_gguf);
            if has_active_download(hex_models) {
                return false;
            }
            let Some(parent) = hex_models.parent() else {
                return false;
            };
            let staging = parent.join(format!(
                ".models.migrating.{}.{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            if fs::rename(hex_models, &staging).is_err() {
                return false;
            }
            if std::os::unix::fs::symlink(mundus_gguf, hex_models).is_ok() {
                let _ = fs::remove_dir_all(&staging);
                return true;
            }
            let _ = fs::rename(&staging, hex_models);
            false
        }
        Ok(_) => false,
    }
}

#[cfg(unix)]
fn copy_hex_regular_files_to_mundus(hex_models: &Path, mundus_gguf: &Path) {
    let Ok(entries) = fs::read_dir(hex_models) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_download_temp_name(name) {
            continue;
        }
        let dst = mundus_gguf.join(name);
        if dst.symlink_metadata().is_err() {
            let _ = link_or_copy_file(&path, &dst);
        }
    }
}

fn sync_files_bidirectionally(mundus_gguf: &Path, hex_models: &Path) {
    for (name, src) in list_gguf_files(mundus_gguf) {
        let dst = hex_models.join(&name);
        if dst.symlink_metadata().is_err() && link_model_file(&src, &dst).is_ok() {
            let src_receipt = receipt_path(&src);
            let dst_receipt = receipt_path(&dst);
            ensure_verified_receipt(&src, Some(&src_receipt), &dst_receipt);
        }
    }
    for (name, src) in list_gguf_files(hex_models) {
        let dst = mundus_gguf.join(&name);
        if dst.symlink_metadata().is_err() && link_model_file(&src, &dst).is_ok() {
            let src_receipt = receipt_path(&src);
            if src_receipt.is_file() {
                let _ = fs::copy(&src_receipt, receipt_path(&dst));
            }
        }
    }
    ensure_all_gguf_receipts(mundus_gguf);
}

fn migrate_legacy_dictation_models(mundus_data_dir: &Path) {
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

fn is_active_download_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".part") || lower.ends_with(".tmp") || lower.ends_with(".download")
}

fn is_download_temp_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(".download.lock") || is_active_download_file(name)
}

#[cfg(unix)]
fn has_active_download(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(is_active_download_file)
    })
}

fn ensure_all_gguf_receipts(dir: &Path) {
    for (_, path) in list_gguf_files(dir) {
        let receipt = receipt_path(&path);
        ensure_verified_receipt(&path, None, &receipt);
    }
}

fn list_gguf_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.to_ascii_lowercase().ends_with(".gguf") {
            out.push((name.to_owned(), path));
        }
    }
    out
}

fn receipt_path(gguf: &Path) -> PathBuf {
    let name = gguf
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("model.gguf");
    gguf.with_file_name(format!("{name}.verified.json"))
}

fn link_or_copy_file(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::hard_link(src, dst).is_ok() {
        return Ok(());
    }
    fs::copy(src, dst).map(|_| ())
}

fn link_model_file(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::hard_link(src, dst) {
        Ok(()) => Ok(()),
        #[cfg(unix)]
        Err(_) => std::os::unix::fs::symlink(src, dst),
        #[cfg(not(unix))]
        Err(err) => Err(err),
    }
}

fn ensure_verified_receipt(gguf: &Path, src_receipt: Option<&Path>, dst_receipt: &Path) {
    if dst_receipt.exists() {
        return;
    }
    if let Some(src) = src_receipt.filter(|p| p.is_file()) {
        let _ = fs::copy(src, dst_receipt);
        return;
    }
    let Ok(meta) = fs::metadata(gguf) else {
        return;
    };
    let Ok(sha256) = engine_base::file_hash::file_sha256(gguf) else {
        return;
    };
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let receipt = VerifiedReceipt {
        bytes: meta.len(),
        sha256,
        modified_ns,
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&receipt) {
        let _ = fs::write(dst_receipt, &bytes);
        if let Some(src) = src_receipt {
            if !src.exists() {
                let _ = fs::write(src, &bytes);
            }
        }
    }
}
