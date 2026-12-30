//! End-to-end CLI lifecycle tests against the real `mundus-server` binary.
//! Every test uses isolated temp dirs and loopback binds only — no real
//! Desktop profile, no personal data, no off-loopback listener. Pairing and
//! replication are covered by `scripts/headless-acceptance.mjs`; these tests
//! pin the CLI contract (exit codes, single writer, Desktop-dir refusal,
//! graceful stop) inside the cargo gate.

use std::fs::File;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_mundus-server");
const START_TIMEOUT: Duration = Duration::from_secs(60);
const EXIT_TIMEOUT: Duration = Duration::from_secs(20);

/// Kills and reaps the child on drop so a failed test never leaks a server.
struct ServerChild(Child);

impl Drop for ServerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_server(data_dir: &Path, device_id: &str, log: &Path) -> ServerChild {
    let stderr = File::create(log).expect("create server log");
    let child = Command::new(BIN)
        .args([
            "--data-dir",
            data_dir.to_str().expect("utf-8 data dir"),
            "--bind",
            "loopback",
            "--device-id",
            device_id,
            "--device-name",
            device_id,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn mundus-server");
    ServerChild(child)
}

fn wait_for_lock(data_dir: &Path) -> bool {
    let lock = data_dir.join("mundus-server.lock.json");
    let deadline = Instant::now() + START_TIMEOUT;
    while Instant::now() < deadline {
        if lock.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn wait_for_exit(child: &mut Child) -> bool {
    let deadline = Instant::now() + EXIT_TIMEOUT;
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run mundus-server CLI")
}

#[test]
fn lifecycle_status_single_writer_and_stop() {
    let dir = tempfile::tempdir().expect("temp dir");
    let data_dir = dir.path().join("a");
    let data = data_dir.to_str().expect("utf-8");
    let mut server = start_server(&data_dir, "dev-a", &dir.path().join("server.log"));
    assert!(
        wait_for_lock(&data_dir),
        "server did not write mundus-server.lock.json; log: {}",
        std::fs::read_to_string(dir.path().join("server.log")).unwrap_or_default()
    );

    // status: exit 0 with a redacted summary including sync state.
    let status = run_cli(&["status", "--data-dir", data]);
    assert_eq!(
        status.status.code(),
        Some(0),
        "status stderr: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let summary: serde_json::Value =
        serde_json::from_slice(&status.stdout).expect("status prints JSON");
    assert_eq!(summary["status"], "running");
    assert_eq!(summary["device_id"], "dev-a");
    assert_eq!(summary["sync"]["running"], true);
    assert_eq!(summary["sync"]["transport"], "iroh");
    assert!(summary["sync"]["peers"].is_array());

    // peers: exit 0 with the known-nodes list (empty until something pairs),
    // each entry carrying a copyable device_id and device name.
    let peers = run_cli(&["peers", "--data-dir", data]);
    assert_eq!(
        peers.status.code(),
        Some(0),
        "peers stderr: {}",
        String::from_utf8_lossy(&peers.stderr)
    );
    let listed: serde_json::Value =
        serde_json::from_slice(&peers.stdout).expect("peers prints JSON");
    assert!(listed["peers"].is_array());

    // Single writer: a second instance on the same dir refuses to start.
    let second = Command::new(BIN)
        .args(["--data-dir", data, "--bind", "loopback"])
        .stdin(Stdio::null())
        .output()
        .expect("run second instance");
    assert!(!second.status.success(), "second instance must not start");
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("singleton"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );

    // stop via CLI: exit 0, lock removed, process exits on its own.
    let stop = run_cli(&["stop", "--data-dir", data]);
    assert_eq!(
        stop.status.code(),
        Some(0),
        "stop stderr: {}",
        String::from_utf8_lossy(&stop.stderr)
    );
    assert!(
        wait_for_exit(&mut server.0),
        "server did not exit after CLI stop; log: {}",
        std::fs::read_to_string(dir.path().join("server.log")).unwrap_or_default()
    );
    assert!(!data_dir.join("mundus-server.lock.json").exists());

    // status after stop: exit 3 (not running).
    let status = run_cli(&["status", "--data-dir", data]);
    assert_eq!(status.status.code(), Some(3));

    // peers after stop: exit 3 as well.
    let peers = run_cli(&["peers", "--data-dir", data]);
    assert_eq!(peers.status.code(), Some(3));
}

/// Start the server on a folder that holds a desktop lock; it must refuse.
fn refusal_on_desktop_dir(lock: &str) -> String {
    let dir = tempfile::tempdir().expect("temp dir");
    let data_dir = dir.path().join("desk");
    std::fs::create_dir_all(&data_dir).expect("create dir");
    std::fs::write(data_dir.join("engine.lock.json"), lock).expect("seed desktop lock");
    let output = Command::new(BIN)
        .args(["--data-dir", data_dir.to_str().expect("utf-8")])
        .stdin(Stdio::null())
        .output()
        .expect("run server on desktop dir");
    assert!(!output.status.success(), "desktop dir must be refused");
    let created: Vec<_> = std::fs::read_dir(&data_dir)
        .expect("list dir")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(created, ["engine.lock.json"], "nothing may be created");
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn desktop_data_dir_is_refused() {
    let stderr = refusal_on_desktop_dir(r#"{"official_build":false}"#);
    assert!(stderr.contains("refusing to open"), "unexpected: {stderr}");
}

#[test]
fn an_official_or_older_programs_dir_is_refused() {
    for lock in ["{}", r#"{"official_build":true}"#] {
        let stderr = refusal_on_desktop_dir(lock);
        assert!(stderr.contains("official_build"), "unexpected: {stderr}");
    }
}

#[test]
fn client_subcommands_without_a_running_server() {
    let dir = tempfile::tempdir().expect("temp dir");
    let data = dir.path().to_str().expect("utf-8");

    let status = run_cli(&["status", "--data-dir", data]);
    assert_eq!(status.status.code(), Some(3));

    let peers = run_cli(&["peers", "--data-dir", data]);
    assert_eq!(peers.status.code(), Some(3));

    let stop = run_cli(&["stop", "--data-dir", data]);
    assert_eq!(stop.status.code(), Some(3));

    let code_file = dir.path().join("code.txt");
    std::fs::write(&code_file, "some-code").expect("write code file");
    let pair = run_cli(&[
        "pair",
        "--code-file",
        code_file.to_str().expect("utf-8"),
        "--data-dir",
        data,
    ]);
    assert_eq!(pair.status.code(), Some(3));
}

/// A SIGKILLed server leaves its lock file behind; clients must report
/// not-running (exit 3) and heal the confirmed-stale lock.
#[test]
fn stale_lock_after_sigkill_is_reported_and_healed() {
    let dir = tempfile::tempdir().expect("temp dir");
    let data_dir = dir.path().join("a");
    let data = data_dir.to_str().expect("utf-8");
    let mut server = start_server(&data_dir, "dev-a", &dir.path().join("server.log"));
    assert!(wait_for_lock(&data_dir), "server did not write its lock");

    server.0.kill().expect("SIGKILL the server");
    assert!(wait_for_exit(&mut server.0), "server did not die");
    let lock = data_dir.join("mundus-server.lock.json");
    assert!(lock.exists(), "SIGKILL leaves the lock file behind");

    let status = run_cli(&["status", "--data-dir", data]);
    assert_eq!(
        status.status.code(),
        Some(3),
        "stderr: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("not running"),
        "unexpected stdout: {}",
        String::from_utf8_lossy(&status.stdout)
    );
    assert!(!lock.exists(), "status heals the confirmed-stale lock");
}

#[test]
fn help_and_unknown_arguments() {
    let help = run_cli(&["--help"]);
    assert_eq!(help.status.code(), Some(0));
    let printed = String::from_utf8_lossy(&help.stdout);
    assert!(printed.contains("mundus-server"));
    // The polished usage documents peers and the exit-code conventions.
    assert!(printed.contains("peers"), "unexpected help: {printed}");
    assert!(printed.contains("--node"), "unexpected help: {printed}");
    assert!(printed.contains("Exit codes"), "unexpected help: {printed}");

    let bogus = run_cli(&["--auth-secret", "s"]);
    assert!(!bogus.status.success());
}
