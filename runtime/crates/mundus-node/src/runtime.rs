//! Node lifecycle: data-dir gates, singleton, Mundus Core open, identity, and
//! the delegation to the embeddable post-host-open bring-up ([`begin`]) plus
//! orderly shutdown. The bring-up itself lives in [`compose`] so a host binary
//! that embeds the node runtime (the Desktop Engine) shares one
//! implementation with the dedicated server process.

use std::sync::Arc;

use engine_base::singleton::SingletonGuard;

use crate::config::NodeConfig;
use crate::device;
use crate::guard;
use crate::host::MundusCoreHost;
use crate::lock::SINGLETON_FILE_NAME;
use crate::logging;
use crate::profile::NodeProfile;

mod background_sync;
mod compose;
mod lifecycle;
pub use compose::{begin, NodeHandle, NodeIdentity};

pub async fn run_config(config: NodeConfig, profile: &NodeProfile) -> Result<(), String> {
    guard::prepare_data_dir(&config.data_dir)?;
    if profile.refuse_desktop_dir {
        guard::refuse_desktop_data_dir(&config.data_dir)?;
    }
    let singleton_path = config.data_dir.join(SINGLETON_FILE_NAME);
    let _singleton = SingletonGuard::acquire(&singleton_path)
        .map_err(|error| format!("failed to acquire server singleton: {error}"))?;
    let _log_guard = logging::init(&config.data_dir, &config.log_level);
    if let Err(error) = data_guard::mark_official_folder(&config.data_dir) {
        tracing::warn!(%error, "cannot mark the data dir as official");
    }
    let db_path = config.data_dir.join("ark.db");
    let db_path = db_path
        .to_str()
        .ok_or_else(|| "data dir is not valid UTF-8".to_string())?;
    let mundus_core = Arc::new(MundusCoreHost::open(db_path).await?);
    let device_id = resolve_device_id(&config)?;
    let device_name = config
        .device_name
        .clone()
        .unwrap_or_else(device::resolve_device_name);
    let mut handle = begin(
        &config,
        profile,
        mundus_core.clone(),
        NodeIdentity {
            device_id,
            device_name,
        },
    )
    .await?;
    tracing::info!(http_port = handle.http_port(), "mundus-server ready");

    let wait_result = handle.wait().await;
    // Every shutdown step runs even when an earlier one failed, so the lock
    // file is removed and the database owner closed on every exit path; the
    // first failure is surfaced at the end.
    let teardown_result = handle.shutdown(mundus_core).await;
    wait_result?;
    teardown_result?;
    Ok(())
}

/// `--device-id` must agree with the persisted identity: adopt it on first
/// run, refuse a conflict, then fall through to the shared resolution.
fn resolve_device_id(config: &NodeConfig) -> Result<String, String> {
    if let Some(requested) = config.device_id.as_deref() {
        let requested = requested.trim();
        if requested.is_empty() {
            return Err("--device-id must not be empty".to_string());
        }
        let path = config.data_dir.join("mundus-device-id.txt");
        if path.exists() {
            let existing = std::fs::read_to_string(&path)
                .map_err(|error| format!("failed to read device id: {error}"))?;
            if existing.trim() != requested {
                return Err("--device-id conflicts with the persisted device id".to_string());
            }
        } else {
            std::fs::write(&path, requested)
                .map_err(|error| format!("failed to persist device id: {error}"))?;
        }
    }
    device::resolve_device_id(&config.data_dir)
}
