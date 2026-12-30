//! Periodic storage maintenance.
//!
//! Three duties, all off the hot path:
//!   * content files nothing has referred to for 30 days (`files.cleanup`);
//!   * `usage_sync_log` compaction in ark.db — the superseded-ref rule lives
//!     in kernel (`compact_usage_sync_log` op); here we only drive it in
//!     bounded batches with a pause between calls, so the serial Mundus Core worker
//!     stays responsive and no write lock is held across the sweep;
//!   * `file-index.db` prune + bounded VACUUM (policy in
//!     `file_index::maintenance`), on a blocking thread.
//!
//! The pass runs at most once per `MUNDUS_STORAGE_MAINTENANCE_HOURS`
//! (default 24): the last-run timestamp lives in sync_kv under
//! `mundus.last_storage_maintenance_ts`, so restarts don't re-run it.
//! Failures are logged and retried on the next interval — like db_backup,
//! nothing here gates startup.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::json;
use tokio::task::JoinHandle;

use crate::file_index::FileIndex;
use crate::mundus_core_host::MundusCoreHost;

const LAST_RUN_KEY: &str = "mundus.last_storage_maintenance_ts";
const COMPACT_BATCH_LIMIT: i64 = 2_000;
/// Hard bound on batches per pass: a pathological log that never drains
/// yields to the next interval instead of looping forever.
const COMPACT_MAX_BATCHES: usize = 500;
const COMPACT_BATCH_PAUSE_MS: u64 = 200;

fn interval_hours() -> u64 {
    std::env::var("MUNDUS_STORAGE_MAINTENANCE_HOURS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(24)
}

fn initial_delay_ms() -> u64 {
    std::env::var("MUNDUS_STORAGE_MAINTENANCE_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(180_000)
}

async fn read_last_run(mundus_core: &MundusCoreHost) -> Option<DateTime<Utc>> {
    let resp = mundus_core
        .request("kv.get", json!({ "key": LAST_RUN_KEY }))
        .await
        .ok()?;
    DateTime::parse_from_rfc3339(resp.data.as_str()?)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

async fn write_last_run(mundus_core: &MundusCoreHost) {
    let _ = mundus_core
        .request(
            "kv.set",
            json!({ "key": LAST_RUN_KEY, "value": Utc::now().to_rfc3339() }),
        )
        .await;
}

/// The device id our usage writes are stamped with (the tracker's stable
/// `usage-tracker-<uuid>`). `None` means the tracker has never written —
/// no origin gets the journal-head bound, every one is bounded by its
/// contiguous cursor. The `get_sync_kv` error propagates: a failed read
/// must surface as a maintenance failure, not silently pin own refs.
async fn own_usage_device_id(mundus_core: &MundusCoreHost) -> Result<Option<String>, String> {
    let resp = mundus_core
        .request("kv.get", json!({ "key": "usage_tracker.device_id" }))
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "get_sync_kv failed".into()));
    }
    Ok(resp
        .data
        .as_str()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty()))
}

fn compact_params(own_device_id: Option<&str>) -> serde_json::Value {
    let mut params = json!({ "batch_limit": COMPACT_BATCH_LIMIT });
    if let Some(id) = own_device_id {
        params["device_id"] = json!(id);
    }
    params
}

async fn compact_usage_sync_log(mundus_core: &MundusCoreHost) -> Result<u64, String> {
    let params = compact_params(own_usage_device_id(mundus_core).await?.as_deref());
    let mut total = 0_u64;
    for _ in 0..COMPACT_MAX_BATCHES {
        let resp = mundus_core
            .request("usage.log.compact", params.clone())
            .await
            .map_err(|e| e.to_string())?;
        if !resp.ok {
            return Err(resp.error.unwrap_or_else(|| "compact failed".into()));
        }
        total += resp.data["deleted"].as_u64().unwrap_or(0);
        if !resp.data["has_more"].as_bool().unwrap_or(false) {
            return Ok(total);
        }
        tokio::time::sleep(std::time::Duration::from_millis(COMPACT_BATCH_PAUSE_MS)).await;
    }
    Err(format!(
        "usage_sync_log compaction hit the {COMPACT_MAX_BATCHES}-batch bound"
    ))
}

async fn cleanup_content_files(mundus_core: &MundusCoreHost) -> Result<(), String> {
    let resp = mundus_core
        .request("files.cleanup", json!({}))
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok {
        return Err(resp.error.unwrap_or_else(|| "cleanup failed".into()));
    }
    let removed = resp.data["removed"].as_u64().unwrap_or(0);
    if removed > 0 {
        tracing::info!(removed, "unneeded content files removed");
    }
    Ok(())
}

pub fn spawn(mundus_core: Arc<MundusCoreHost>, file_index: Arc<FileIndex>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let interval = std::time::Duration::from_secs(interval_hours() * 3600);
        let mut wait = std::time::Duration::from_millis(initial_delay_ms());
        loop {
            tokio::time::sleep(wait).await;
            wait = interval;
            let due = match read_last_run(&mundus_core).await {
                Some(last) => {
                    Utc::now().signed_duration_since(last)
                        >= chrono::Duration::hours(interval_hours() as i64)
                }
                None => true,
            };
            if !due {
                continue;
            }
            match compact_usage_sync_log(&mundus_core).await {
                Ok(0) => {}
                Ok(deleted) => {
                    tracing::info!(deleted, "usage_sync_log compaction done")
                }
                Err(e) => tracing::warn!(error = %e, "usage_sync_log compaction failed"),
            }
            let index = file_index.clone();
            match tokio::task::spawn_blocking(move || index.run_maintenance()).await {
                Ok(Ok(report))
                    if report.removed_stale
                        + report.removed_out_of_roots
                        + report.removed_orphan_fts
                        > 0
                        || report.vacuumed =>
                {
                    tracing::info!(
                        removed_stale = report.removed_stale,
                        removed_out_of_roots = report.removed_out_of_roots,
                        removed_orphan_fts = report.removed_orphan_fts,
                        vacuumed = report.vacuumed,
                        "file-index maintenance done"
                    );
                }
                Ok(Ok(_)) => {}
                Ok(Err(e)) => tracing::warn!(error = %e, "file-index maintenance failed"),
                Err(e) => tracing::warn!(error = %e, "file-index maintenance task failed"),
            }
            if let Err(e) = cleanup_content_files(&mundus_core).await {
                tracing::warn!(error = %e, "content file cleanup failed");
            }
            write_last_run(&mundus_core).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_params_omit_device_id_when_the_tracker_never_wrote() {
        // No `usage_tracker.device_id` key → no `device_id` on the wire:
        // kernel then bounds every origin by its contiguous cursor.
        assert!(compact_params(None).get("device_id").is_none());
        assert_eq!(
            compact_params(Some("usage-tracker-abc"))["device_id"],
            "usage-tracker-abc"
        );
    }
}
