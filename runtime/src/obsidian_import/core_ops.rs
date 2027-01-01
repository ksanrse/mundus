//! Batch Mundus Core object & link helpers for the Obsidian importer.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::mundus_core_host::MundusCoreHost;

use super::types::ImportJobStatus;

pub enum UpsertOutcome {
    Created,
    Updated,
    Unchanged,
}

pub async fn preload_objects(
    host: &MundusCoreHost,
    type_ids: &[&str],
) -> Result<HashMap<String, Value>, String> {
    let mut map = HashMap::new();
    for type_id in type_ids {
        let resp = host
            .request("objects.list", json!({ "typeId": type_id }))
            .await
            .map_err(|e| format!("objects.list failed for {type_id}: {e}"))?;
        if !resp.ok {
            return Err(format!(
                "objects.list failed for {type_id}: {}",
                resp.error.unwrap_or_else(|| "unknown error".to_owned())
            ));
        }
        if let Some(items) = resp.data.as_array() {
            for item in items {
                if let Some(id) = item.get("id").and_then(Value::as_str) {
                    map.insert(id.to_owned(), item.clone());
                }
            }
        }
    }
    Ok(map)
}

pub async fn preload_link_ids(host: &MundusCoreHost) -> Result<HashSet<String>, String> {
    let resp = host
        .request("links.list", json!({}))
        .await
        .map_err(|e| format!("links.list failed: {e}"))?;
    if !resp.ok {
        return Err(format!(
            "links.list failed: {}",
            resp.error.unwrap_or_else(|| "unknown error".to_owned())
        ));
    }
    let mut ids = HashSet::new();
    if let Some(items) = resp.data.as_array() {
        for item in items {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                ids.insert(id.to_owned());
            }
        }
    }
    Ok(ids)
}

pub fn classify_object_change(
    existing: Option<&Value>,
    title: &str,
    content_json: &Value,
    props_json: &Value,
    expected_created_at: Option<&str>,
) -> UpsertOutcome {
    let Some(row) = existing else {
        return UpsertOutcome::Created;
    };
    let same_title = row.get("title").and_then(Value::as_str) == Some(title);
    let same_content = row.get("contentJson") == Some(content_json);
    let same_props = row.get("propsJson") == Some(props_json);
    let same_created = expected_created_at
        .is_none_or(|expected| row.get("createdAt").and_then(Value::as_str) == Some(expected));
    if same_title && same_content && same_props && same_created {
        UpsertOutcome::Unchanged
    } else {
        UpsertOutcome::Updated
    }
}

pub async fn upsert_objects_batch(host: &MundusCoreHost, objects: &[Value]) -> Result<(), String> {
    if objects.is_empty() {
        return Ok(());
    }
    let resp = host
        .request("objects.batch", json!({ "objects": objects }))
        .await
        .map_err(|e| format!("objects.batch transport failed: {e}"))?;
    if !resp.ok {
        return Err(format!(
            "objects.batch failed: {}",
            resp.error.unwrap_or_else(|| "unknown error".to_owned())
        ));
    }
    Ok(())
}

pub async fn upsert_links_batch(host: &MundusCoreHost, links: &[Value]) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    let resp = host
        .request("links.batch", json!({ "object_links": links }))
        .await
        .map_err(|e| format!("links.batch transport failed: {e}"))?;
    if !resp.ok {
        return Err(format!(
            "links.batch failed: {}",
            resp.error.unwrap_or_else(|| "unknown error".to_owned())
        ));
    }
    Ok(())
}

pub fn deterministic_id(prefix: &str, seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let digest = hasher.finalize();
    let hex_part: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{prefix}:{hex_part}")
}

pub fn truncate_description(plain: &str, max_chars: usize) -> Option<String> {
    let trimmed = plain.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(max_chars).collect())
}

pub fn update_progress(
    slot: &Arc<Mutex<Option<ImportJobStatus>>>,
    phase: &str,
    current: usize,
    total: usize,
    current_file: String,
) {
    if let Ok(mut guard) = slot.lock() {
        if let Some(status) = guard.as_mut() {
            status.phase = phase.to_owned();
            status.current = current;
            status.total = total;
            status.current_file = current_file;
        }
    }
}
