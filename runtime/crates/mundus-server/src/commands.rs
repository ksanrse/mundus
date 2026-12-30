//! The client subcommands: `status`, `stop` and `pair --code-file` (the
//! `peers` listing lives in [`crate::peers`], the remote management commands
//! in [`crate::node_ops`]). They discover the running server through
//! `<data-dir>/mundus-server.lock.json` and talk to its loopback control API
//! with the bearer token from that mode-0600 file. No secret ever appears in
//! argv, env or printed output.
//!
//! Exit codes: 0 success, 3 the server is not running (no lock, or a
//! confirmed-stale lock — which is then safely removed), 4 the remote peer
//! refused or failed the management request, 1 any other error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use serde_json::json;

use mundus_node::lock::LOCK_FILE_NAME;
use mundus_node::shutdown::{CLI_STOP_TIMEOUT, GRACEFUL_SHUTDOWN_BUDGET};

use crate::client::ControlClient;
use crate::config::{Command, Target};
use crate::engine_client::{self, TargetResolution};
use crate::presence;

pub(crate) async fn execute(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::Status(target, node) => status(&target, node.as_deref()).await,
        Command::Peers(target, node) => match node {
            Some(node) => crate::node_ops::remote_peers(&target, &node).await,
            None => crate::peers::peers(&target).await,
        },
        Command::Stop(target) => stop(&target).await,
        Command::Pair(target, code_file) => pair(&target, &code_file).await,
        Command::Menu(target) => crate::menu::run(&target).await,
        Command::Run(_) | Command::Help => {
            Err("internal error: expected a client subcommand".to_string())
        }
        command => crate::node_ops::execute(command).await,
    }
}

fn lock_path(target: &Target) -> PathBuf {
    target.data_dir.join(LOCK_FILE_NAME)
}

/// Resolve what the client should do about the lock file. A confirmed-stale
/// lock (recorded pid dead) is removed — but only while the file still holds
/// exactly the validated record, so a freshly started server's lock is never
/// deleted by a racing client.
fn not_running(
    target: &Target,
    stale: Option<&mundus_node::lock::ServerLockFile>,
) -> Result<ExitCode, String> {
    match stale {
        Some(lock) => {
            let removed = presence::remove_if_unchanged(&target.data_dir, lock)?;
            println!(
                "mundus-server is not running (stale {LOCK_FILE_NAME} from pid {}{} in {})",
                lock.pid,
                if removed {
                    " — removed"
                } else {
                    " — left in place (file changed)"
                },
                target.data_dir.display()
            );
        }
        None => println!(
            "mundus-server is not running (no {LOCK_FILE_NAME} in {})",
            target.data_dir.display()
        ),
    }
    Ok(ExitCode::from(3))
}

/// Discover the running local target (`mundus-server` or desktop
/// `mundus-engine`), or report not-running (exit 3).
pub(crate) fn discover(target: &Target) -> Result<Result<ControlClient, ExitCode>, String> {
    match engine_client::resolve_target(target)? {
        TargetResolution::Found(local) => Ok(Ok(ControlClient::from_target(local))),
        TargetResolution::NotRunning { stale_server, .. } => {
            Ok(Err(not_running(target, stale_server.as_ref())?))
        }
    }
}

async fn status(target: &Target, node: Option<&str>) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    if let Some(node) = node {
        return remote_status(&client, node).await;
    }
    let health = client.get("/v1/health").await?;
    let snapshot = client.get("/v1/sync/snapshot").await?;
    let peers = snapshot
        .get("peers")
        .and_then(|peers| peers.as_array())
        .map(|peers| {
            peers
                .iter()
                .map(|peer| {
                    json!({
                        "device_id": peer.get("device_id").cloned().unwrap_or(json!(null)),
                        "device_name": peer.get("device_name").cloned().unwrap_or(json!(null)),
                        "status": peer.get("status").cloned().unwrap_or(json!(null)),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let outgoing = snapshot
        .get("outgoing_pairing")
        .filter(|outgoing| !outgoing.is_null())
        .map(
            |outgoing| json!({ "status": outgoing.get("status").cloned().unwrap_or(json!(null)) }),
        );
    let incoming = snapshot
        .get("incoming_pairing_requests")
        .and_then(|requests| requests.as_array())
        .map(|requests| {
            requests
                .iter()
                .map(|request| {
                    json!({
                        "device_id": request.get("device_id").cloned().unwrap_or(json!(null)),
                        "device_name": request.get("device_name").cloned().unwrap_or(json!(null)),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let summary = json!({
        "status": "running",
        "pid": health.get("pid").cloned().unwrap_or(json!(null)),
        "device_id": health.get("device_id").cloned().unwrap_or(json!(null)),
        "transport": health.get("transport").cloned().unwrap_or(json!(null)),
        "http_port": health.get("http_port").cloned().unwrap_or(json!(null)),
        "sync": {
            "running": snapshot.get("running").cloned().unwrap_or(json!(false)),
            "transport": snapshot.get("transport").cloned().unwrap_or(json!(null)),
            "peers": peers,
            "incoming_pairing_requests": incoming,
            "outgoing_pairing": outgoing,
        },
        "last_error": health.get("last_error").cloned().unwrap_or(json!(null)),
    });
    // Redact before printing: device names and error strings are
    // user-controlled and must not leak emails, home paths or tokens.
    let printed = serde_json::to_string_pretty(&summary).unwrap_or_else(|_| summary.to_string());
    println!("{}", engine_base::observability::redact_text(&printed));
    Ok(ExitCode::SUCCESS)
}

/// Ask a paired peer for its status over the P2P management channel. The
/// result envelope is printed either way (redacted); the exit code carries
/// the outcome: 0 on success, 4 when the remote side refused or failed the
/// request (unauthorized, unknown_operation, bad_request, target_error,
/// capability_missing, peer_offline, timeout).
async fn remote_status(client: &ControlClient, node: &str) -> Result<ExitCode, String> {
    let (status, value) = client
        .post_raw("/v1/node/status", &json!({ "node": node }))
        .await?;
    let printed = serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string());
    println!("{}", engine_base::observability::redact_text(&printed));
    match status {
        200 if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) => {
            Ok(ExitCode::SUCCESS)
        }
        400 | 403 | 502 | 504 => Ok(ExitCode::from(4)),
        other => Err(format!(
            "control API returned HTTP {other} for a node status request"
        )),
    }
}

async fn stop(target: &Target) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    if client.target().is_engine() {
        return Err("mundus-server is not running (desktop mundus-engine is active — stop it from the Mundus desktop app or tray)".to_string());
    }
    client.post("/v1/admin/shutdown", &json!({})).await?;
    // Confirm the graceful stop: the server removes its lock file during
    // shutdown, after the Mundus Core writer has closed. The deadline safely exceeds
    // the server's worst-case bounded graceful path (see shutdown.rs).
    let lock = lock_path(target);
    let deadline = Instant::now() + CLI_STOP_TIMEOUT;
    while lock.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    if lock.exists() {
        return Err(format!(
            "server did not stop within {CLI_STOP_TIMEOUT:?} of the shutdown request \
             (worst-case graceful path is {GRACEFUL_SHUTDOWN_BUDGET:?})"
        ));
    }
    println!("mundus-server stopped");
    Ok(ExitCode::SUCCESS)
}

async fn pair(target: &Target, code_file: &Path) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    let code = read_code_file(code_file)?;
    let result = client
        .post("/v1/sync/pair/connect", &json!({ "pairing_code": code }))
        .await?;
    // The kernel answers {"status": "pending", "endpoint": ...}; the code
    // itself is never echoed back or printed.
    println!("pairing initiated: {result}");
    println!("waiting for the Manager to confirm the pairing on its side");
    Ok(ExitCode::SUCCESS)
}

/// Read the Manager's pairing code from an owner-only file. On Unix the
/// file must not be readable by group/other (mode 0600); the code itself
/// stays out of argv, shell history and logs.
fn read_code_file(path: &Path) -> Result<String, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path)
            .map_err(|error| format!("failed to stat code file {}: {error}", path.display()))?
            .permissions()
            .mode()
            & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!(
                "code file {} is readable by group/other (mode {mode:o}); \
                 re-create it owner-only, e.g. `install -m 600 /dev/stdin {}`",
                path.display(),
                path.display()
            ));
        }
    }
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("failed to read code file {}: {error}", path.display()))?;
    let code = raw.trim();
    if code.is_empty() {
        return Err(format!("code file {} is empty", path.display()));
    }
    Ok(code.to_string())
}

#[cfg(test)]
mod tests {
    use super::read_code_file;

    fn write_code_file(dir: &tempfile::TempDir, content: &str) -> std::path::PathBuf {
        let path = dir.path().join("code.txt");
        std::fs::write(&path, content).expect("write code file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("owner-only permissions");
        }
        path
    }

    #[test]
    fn reads_a_trimmed_code() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_code_file(&dir, "  some-code\n");
        assert_eq!(read_code_file(&path).expect("code reads"), "some-code");
    }

    #[test]
    fn rejects_an_empty_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_code_file(&dir, "  \n");
        assert!(read_code_file(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_group_or_other_readable_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("code.txt");
        std::fs::write(&path, "some-code").expect("write code file");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .expect("loosen permissions");
        let error = read_code_file(&path).expect_err("0644 code file refused");
        assert!(error.contains("owner-only"), "unexpected: {error}");

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .expect("tighten permissions");
        assert_eq!(read_code_file(&path).expect("0600 code reads"), "some-code");
    }
}
