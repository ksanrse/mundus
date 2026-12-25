//! The client subcommands: `status`, `stop` and `pair --code-file`. They
//! discover the running server through `<data-dir>/mundus-server.lock.json`
//! and talk to its loopback control API with the bearer token from that
//! mode-0600 file. No secret ever appears in argv, env or printed output.
//!
//! Exit codes: 0 success (for `stop`, also "already stopped"), 3 the server
//! is not running, 1 any other error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::client::ControlClient;
use crate::config::{Command, Target};
use crate::lock::LOCK_FILE_NAME;

pub(crate) async fn execute(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::Status(target) => status(&target).await,
        Command::Stop(target) => stop(&target).await,
        Command::Pair(target, code_file) => pair(&target, &code_file).await,
        Command::Run(_) | Command::Help => {
            Err("internal error: expected a client subcommand".to_string())
        }
    }
}

fn lock_path(target: &Target) -> PathBuf {
    target.data_dir.join(LOCK_FILE_NAME)
}

fn not_running(target: &Target) -> ExitCode {
    println!(
        "mundus-server is not running (no {LOCK_FILE_NAME} in {})",
        target.data_dir.display()
    );
    ExitCode::from(3)
}

async fn status(target: &Target) -> Result<ExitCode, String> {
    if !lock_path(target).exists() {
        return Ok(not_running(target));
    }
    let client = ControlClient::discover(&target.data_dir)?;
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

async fn stop(target: &Target) -> Result<ExitCode, String> {
    if !lock_path(target).exists() {
        println!("mundus-server is not running");
        return Ok(ExitCode::SUCCESS);
    }
    let client = ControlClient::discover(&target.data_dir)?;
    client.post("/v1/admin/shutdown", &json!({})).await?;
    // Confirm the graceful stop: the server removes its lock file during
    // shutdown, after the ARK writer has closed.
    let lock = lock_path(target);
    let deadline = Instant::now() + Duration::from_secs(10);
    while lock.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if lock.exists() {
        return Err("server did not stop within 10s of the shutdown request".to_string());
    }
    println!("mundus-server stopped");
    Ok(ExitCode::SUCCESS)
}

async fn pair(target: &Target, code_file: &Path) -> Result<ExitCode, String> {
    if !lock_path(target).exists() {
        return Ok(not_running(target));
    }
    let code = read_code_file(code_file)?;
    let client = ControlClient::discover(&target.data_dir)?;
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
