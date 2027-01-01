//! Obsidian vault importer: RPC operations `import.obsidian.*` and background job state.

pub mod config;
pub mod core_ops;
pub mod date_parsers;
pub mod dates;
pub mod frontmatter;
pub mod images;
pub mod markdown;
pub mod markdown_blocks;
pub mod runner;
pub mod scanner;
pub mod types;
pub mod walk;
pub mod wikilinks;
pub mod workers;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_bench;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kernel::content_files::ContentFiles;
use serde_json::{json, Value};

use crate::mundus_core_host::MundusCoreHost;

use self::config::discover_local_vaults;
use self::runner::run_import;
use self::scanner::scan_vault;
use self::types::{ImportJobStatus, RunRequest};

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Default)]
pub struct ObsidianImportState {
    status: Arc<Mutex<Option<ImportJobStatus>>>,
    cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl ObsidianImportState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current_status(&self) -> Option<ImportJobStatus> {
        self.status.lock().ok().and_then(|g| g.clone())
    }

    pub fn request_cancel(&self) -> bool {
        if let Ok(guard) = self.cancel.lock() {
            if let Some(flag) = guard.as_ref() {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
        }
        false
    }
}

pub fn is_obsidian_import_operation(op: &str) -> bool {
    op.starts_with("import.obsidian.")
}

pub async fn handle_operation(
    operation: &str,
    params: Value,
    host: Arc<MundusCoreHost>,
    data_dir: &Path,
    state: &ObsidianImportState,
) -> Result<Value, String> {
    match operation {
        "import.obsidian.vaults" => {
            let vaults = tokio::task::spawn_blocking(discover_local_vaults)
                .await
                .map_err(|e| format!("vault discovery failed: {e}"))?;
            serde_json::to_value(json!({ "vaults": vaults })).map_err(|e| e.to_string())
        }
        "import.obsidian.scan" => {
            let vault_path = required_vault_path(&params)?;
            let plan = tokio::task::spawn_blocking(move || scan_vault(&vault_path))
                .await
                .map_err(|e| format!("scan worker failed: {e}"))??;
            serde_json::to_value(plan).map_err(|e| e.to_string())
        }
        "import.obsidian.run" => {
            let request: RunRequest = serde_json::from_value(params)
                .map_err(|e| format!("invalid import.obsidian.run params: {e}"))?;
            if request.vault_path.trim().is_empty() {
                return Err("vaultPath is required".to_owned());
            }
            let content_files = ContentFiles::beside_database(data_dir.join("ark.db"))
                .map_err(|e| format!("failed to open content file store: {e}"))?;

            let job_id = format!("obs-{}", NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed));
            let cancel_flag = Arc::new(AtomicBool::new(false));
            {
                let mut status_guard = state
                    .status
                    .lock()
                    .map_err(|_| "import state lock poisoned".to_owned())?;
                if status_guard.as_ref().is_some_and(|s| s.status == "running") {
                    return Err("an Obsidian import is already running".to_owned());
                }
                *status_guard = Some(ImportJobStatus {
                    job_id: job_id.clone(),
                    status: "running".to_owned(),
                    phase: "starting".to_owned(),
                    current: 0,
                    total: 0,
                    current_file: String::new(),
                    report: None,
                    error: None,
                });
            }
            if let Ok(mut cancel_guard) = state.cancel.lock() {
                *cancel_guard = Some(cancel_flag.clone());
            }

            let status_slot = state.status.clone();
            if request.sync_mode {
                let res = run_import(
                    request,
                    host,
                    content_files,
                    status_slot.clone(),
                    cancel_flag,
                )
                .await;
                finalize_job(&status_slot, &res);
                let report = res?;
                return serde_json::to_value(report).map_err(|e| e.to_string());
            }

            tokio::spawn(async move {
                let res = run_import(
                    request,
                    host,
                    content_files,
                    status_slot.clone(),
                    cancel_flag,
                )
                .await;
                finalize_job(&status_slot, &res);
            });

            Ok(json!({ "jobId": job_id, "status": "running" }))
        }
        "import.obsidian.status" => match state.current_status() {
            Some(status) => serde_json::to_value(status).map_err(|e| e.to_string()),
            None => Ok(json!({
                "jobId": "",
                "status": "idle",
                "phase": "",
                "current": 0,
                "total": 0,
                "currentFile": "",
                "report": null,
                "error": null
            })),
        },
        "import.obsidian.cancel" => {
            let cancelled = state.request_cancel();
            Ok(json!({ "cancelled": cancelled }))
        }
        other => Err(format!("unknown obsidian import operation {other}")),
    }
}

fn required_vault_path(params: &Value) -> Result<PathBuf, String> {
    let raw = params
        .get("vaultPath")
        .or_else(|| params.get("vault_path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "vaultPath is required".to_owned())?;
    Ok(PathBuf::from(raw))
}

fn finalize_job(
    slot: &Arc<Mutex<Option<ImportJobStatus>>>,
    result: &Result<self::types::ImportReport, String>,
) {
    if let Ok(mut guard) = slot.lock() {
        if let Some(status) = guard.as_mut() {
            match result {
                Ok(report) => {
                    status.status = "done".to_owned();
                    status.phase = "done".to_owned();
                    status.report = Some(report.clone());
                    status.error = None;
                }
                Err(err) if err == "cancelled" => {
                    status.status = "cancelled".to_owned();
                    status.phase = "cancelled".to_owned();
                    status.error = Some("Импорт отменён".to_owned());
                }
                Err(err) => {
                    status.status = "error".to_owned();
                    status.phase = "error".to_owned();
                    status.error = Some(err.clone());
                }
            }
        }
    }
}
