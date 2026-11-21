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
    let url = format!("{}/control", base_url(record.port));
    let resp = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({
            "version": 4,
            "command": "settings-set",
            "key": "labs.parakeet_ultra",
            "value": "true",
        }))
        .send()
        .await
        .map_err(|e| format!("Hex settings-set failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Hex settings-set HTTP {}", resp.status()));
    }
    Ok(())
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

pub fn sync_shared_models(mundus_data_dir: &Path) {
    sync_shared_models_in(mundus_data_dir, &default_support_dir());
}

pub fn sync_shared_models_in(mundus_data_dir: &Path, hex_support_dir: &Path) {
    // TODO(unified-dictation): extend bidirectional settings and model alias sync
    // when additional dictation providers (e.g. Handy) are added.
    let mundus_models = resolve_mundus_models_dir(mundus_data_dir);
    let hex_models = resolve_hex_models_dir(hex_support_dir);

    for (name, src) in list_gguf_files(&mundus_models) {
        let dst = hex_models.join(&name);
        if dst.symlink_metadata().is_err() && link_model_file(&src, &dst).is_ok() {
            let src_receipt = receipt_path(&src);
            let dst_receipt = receipt_path(&dst);
            ensure_verified_receipt(&src, Some(&src_receipt), &dst_receipt);
        }
    }

    for (name, src) in list_gguf_files(&hex_models) {
        let dst = mundus_models.join(&name);
        if dst.symlink_metadata().is_err() && link_model_file(&src, &dst).is_ok() {
            let src_receipt = receipt_path(&src);
            if src_receipt.is_file() {
                let _ = fs::copy(&src_receipt, receipt_path(&dst));
            }
        }
    }
}

pub fn resolve_mundus_models_dir(mundus_data_dir: &Path) -> PathBuf {
    let is_roaming_default =
        engine_base::data_dir::mundus_config_dir().ok().as_deref() == Some(mundus_data_dir);
    if is_roaming_default {
        if let Some(local) = engine_base::data_dir::mundus_local_data_dir() {
            return local.join("models/dictation");
        }
    }
    mundus_data_dir.join("models/dictation")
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
