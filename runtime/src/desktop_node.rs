//! Engine-side composition of the shared node runtime (design steps 6/8).
//!
//! The Engine embeds `mundus_node::runtime::begin` under
//! [`NodeProfile::desktop`]: the node runtime brings up its own loopback
//! control listener and `mundus-server.lock.json` next to the Engine's own
//! `engine.lock.json` (open question 1, option A incremental — node routes
//! are NOT mounted into the Engine API), and starts LAN sync in a background
//! task so sync never gates Engine readiness.
//!
//! What stays engine-side here, deliberately:
//! - the device-name source: the Engine has always resolved the name from
//!   `MUNDUS_DEVICE_NAME` or the OS computer name (`device_name::system_device_name`,
//!   macOS `scutil ComputerName` first) — NOT the kernel's `hostname` source
//!   the server profile uses. The two are not equivalent on macOS and have
//!   different fallbacks, so the Engine keeps its own (design open question 4).
//! - the device-id fallback: on resolution failure the Engine starts with the
//!   in-memory `kepler-fallback` id instead of failing setup.
//! - the privileged firewall-rule refresh: the shared crate never talks to
//!   the privileged service; the hook is injected into the profile.
//! - `MUNDUS_SKIP_SYNC` and the warn-not-fail sync policy, carried by the
//!   desktop profile's background sync start.

use std::path::Path;
use std::sync::Arc;

use mundus_node::config::{BindChoice, NodeConfig};
use mundus_node::profile::{FirewallHook, NodeProfile};
use mundus_node::runtime::{self, NodeHandle, NodeIdentity};

use crate::mundus_core_host::MundusCoreHost;

/// The composed node runtime, held for the life of the Engine process.
pub struct DesktopNode {
    pub handle: NodeHandle,
}

/// The device name the Engine always advertised: env override first, then
/// the OS computer name. See the module notes for why this is not the
/// kernel's `get_host_device_name`.
fn resolve_device_name() -> String {
    if let Some(name) = crate::brand::env("DEVICE_NAME") {
        if !name.is_empty() {
            return name;
        }
    }
    crate::device_name::system_device_name()
}

/// Ask the privileged service to refresh the firewall rule for this exe.
/// `false` covers every non-fatal outcome: not installed, older service
/// (unknown-variant error), or a refused request — the caller falls back to
/// the unprivileged bind policy. Moved verbatim from the deleted
/// `sync/bind.rs`; the privileged client stays engine-side.
async fn ensure_firewall_rule_via_service() -> bool {
    let result = tokio::task::spawn_blocking(|| {
        let status = crate::privileged::client::status();
        if !(status.installed && status.pipe_ok) {
            return Ok(false);
        }
        crate::privileged::client::ensure_engine_firewall_rule().map(|()| true)
    })
    .await;
    match result {
        Ok(Ok(ok)) => ok,
        Ok(Err(e)) => {
            tracing::info!(
                error = %e,
                "privileged service could not refresh the Engine firewall rule \
                 (older service?); using unprivileged bind policy"
            );
            false
        }
        Err(e) => {
            tracing::warn!(error = %e, "firewall-rule task join failed");
            false
        }
    }
}

/// Begin the shared node runtime on the Engine's data dir, on the same
/// in-process Mundus Core host the Engine adapter wraps.
///
/// `lock_dir` is the Engine data dir (the `engine.lock.json` parent); the
/// node runtime writes its own `mundus-server.lock.json`, peer-ticket and
/// sync-port files there under the shipped server file names.
pub async fn begin(lock_dir: &Path, host: &MundusCoreHost) -> Result<DesktopNode, String> {
    // Identity is resolved here, on the setup path, because the node
    // control plane and its lock file carry it from the start. Previously
    // the (background) sync block resolved it; the values and the fallback
    // policy are unchanged.
    let device_id = match mundus_node::device::resolve_device_id(lock_dir) {
        Ok(id) => id,
        Err(error) => {
            tracing::warn!(
                %error,
                "device_id resolve failed; fallback 'kepler-fallback'"
            );
            "kepler-fallback".to_string()
        }
    };
    let device_name = resolve_device_name();

    let config = NodeConfig {
        data_dir: lock_dir.to_path_buf(),
        bind: BindChoice::Auto,
        device_id: None,
        device_name: None,
        // The node control plane is loopback-only on an ephemeral port; its
        // bearer token is published in the mode-0600 node lock file.
        control_addr: std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        // Test ops are a server/acceptance concern; the desktop profile
        // keeps them disabled (design open question 5).
        test_ops: false,
        log_level: "info".to_string(),
    };
    let firewall_hook: FirewallHook = Arc::new(|| Box::pin(ensure_firewall_rule_via_service()));
    let profile = NodeProfile::desktop(firewall_hook, "MUNDUS_SKIP_SYNC");
    let handle = runtime::begin(
        &config,
        &profile,
        host.shared_host(),
        NodeIdentity {
            device_id,
            device_name,
        },
    )
    .await?;
    Ok(DesktopNode { handle })
}
