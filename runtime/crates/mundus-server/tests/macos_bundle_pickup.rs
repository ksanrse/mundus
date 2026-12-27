//! macOS .app auto-pickup E2E: the STAGED server binary, run with a fresh
//! temp profile, no MUNDUS_* env vars and no repo cwd, must pre-install the
//! bundled official packages from `Contents/Resources/connectors-bundle`
//! through the macOS resolution fallback — proof that a clean Mac user gets
//! hevy + huawei-health installed from the shipment bundle with zero manual
//! steps (the reviewer NO-GO on the regular user DMG shipping no bundle).
//!
//! The test stages the .app layout exactly like `package-macos-dmg.mjs`
//! does (binary in `Contents/MacOS/`, bundle in `Contents/Resources/`),
//! builds the bundle with the REAL build script (no fixture), then runs the
//! staged binary and reads the connector list off the loopback control API.
//!
//! macOS only: the .app layout and the staged-binary contract are a macOS
//! shipment concern, so off-macOS this file compiles to no tests.

#![cfg(target_os = "macos")]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("create dir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("dir entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

/// Build the bundle with the REAL build script — exactly as the packagers
/// run it — and arrange the output the way `stageMacosApp` stages it:
/// `Contents/Resources/connectors-bundle/{catalog.json, dist/<id>/...}`.
fn stage_bundle(resources: &Path, work: &Path) {
    let dist = work.join("dist");
    let build = Command::new("node")
        .arg(repo_root().join("scripts").join("build-connectors.mjs"))
        .arg("--out")
        .arg(&dist)
        .arg("--skip-tests")
        .current_dir(repo_root())
        .output()
        .expect("spawn node build");
    assert!(
        build.status.success(),
        "connector build failed: {}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let bundle = resources.join("connectors-bundle");
    std::fs::create_dir_all(bundle.join("dist")).expect("bundle dist dir");
    std::fs::copy(dist.join("catalog.json"), bundle.join("catalog.json")).expect("catalog");
    for entry in std::fs::read_dir(&dist).expect("read dist") {
        let entry = entry.expect("dist entry");
        if entry.file_type().expect("file type").is_dir() {
            copy_dir(&entry.path(), &bundle.join("dist").join(entry.file_name()));
        }
    }
}

/// One GET against the loopback control API, same request shape the
/// server's own client uses (content-length framing, connection close).
fn try_connectors_list(port: u16, token: &str) -> Result<serde_json::Value, String> {
    let mut stream =
        TcpStream::connect(("127.0.0.1", port)).map_err(|error| format!("connect: {error}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| format!("read timeout: {error}"))?;
    let request = format!(
        "GET /v1/connectors HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|error| format!("write: {error}"))?;
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|error| format!("read: {error}"))?;
    let text = String::from_utf8(raw).map_err(|error| format!("utf8: {error}"))?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "no header/body split".to_string())?;
    if !head.starts_with("HTTP/1.1 200") {
        return Err(format!(
            "status line: {}",
            head.lines().next().unwrap_or("")
        ));
    }
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|error| format!("body json: {error}"))?;
    // The control plane wraps every route payload in {ok, data} (the
    // dispatch in control.rs); unwrap it exactly like the server's own
    // client does, so the returned value is the route payload itself.
    if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
        Ok(value
            .get("data")
            .cloned()
            .unwrap_or(serde_json::Value::Null))
    } else {
        Err(value
            .get("error")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("control operation failed")
            .to_string())
    }
}

/// Poll the lock file and the control plane until the connectors list
/// answers — bring-up pre-installs the bundle before the plane binds, so a
/// answering list already reflects the pre-install.
fn wait_for_connectors(data_dir: &Path, child: &mut Child) -> Result<serde_json::Value, String> {
    let lock = data_dir.join("mundus-server.lock.json");
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut last_error = "no lock file yet".to_string();
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!("staged server exited early: {status}"));
        }
        if let Ok(text) = std::fs::read_to_string(&lock) {
            if let Ok(lock) = serde_json::from_str::<serde_json::Value>(&text) {
                let port = lock["http_port"].as_u64().unwrap_or(0) as u16;
                let token = lock["auth_token"].as_str().unwrap_or("").to_string();
                if port > 0 && !token.is_empty() {
                    match try_connectors_list(port, &token) {
                        Ok(list) => return Ok(list),
                        Err(error) => last_error = error,
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!(
        "control plane did not answer within 90s (last error: {last_error})"
    ))
}

#[test]
fn staged_app_bundle_auto_installs_into_a_clean_profile() {
    let temp = tempfile::tempdir().expect("tempdir");
    let app = temp.path().join("Mundus.app");
    let macos_dir = app.join("Contents").join("MacOS");
    let resources = app.join("Contents").join("Resources");
    std::fs::create_dir_all(&macos_dir).expect("MacOS dir");
    std::fs::create_dir_all(&resources).expect("Resources dir");

    // The STAGED server binary: the exact cargo-built binary, copied into
    // the .app layout like package-macos-dmg.mjs stages it.
    let staged_bin = macos_dir.join("mundus-server");
    std::fs::copy(env!("CARGO_BIN_EXE_mundus-server"), &staged_bin).expect("stage binary");

    // The bundle, staged like the packager stages it (real build output).
    stage_bundle(&resources, temp.path());

    // Run the STAGED binary: fresh profile via the --data-dir flag, cwd is
    // the temp dir (never the repo), and every MUNDUS_* env var removed —
    // no env pin, so the macOS Resources fallback must do the resolution.
    let data_dir = temp.path().join("profile");
    let mut command = Command::new(&staged_bin);
    command
        .arg("--data-dir")
        .arg(&data_dir)
        .current_dir(temp.path());
    for (key, _) in std::env::vars() {
        if key.starts_with("MUNDUS_") {
            command.env_remove(&key);
        }
    }
    let mut child = command.spawn().expect("spawn staged server");

    let result = wait_for_connectors(&data_dir, &mut child);

    // Stop gracefully through the CLI, then reap the child with a bound.
    let _ = Command::new(&staged_bin)
        .arg("stop")
        .arg("--data-dir")
        .arg(&data_dir)
        .current_dir(temp.path())
        .output();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();

    let list = result.expect("connectors list from the staged server");
    let connectors = list["connectors"].as_array().expect("connectors array");
    let ids: Vec<&str> = connectors
        .iter()
        .map(|connector| connector["id"].as_str().expect("connector id"))
        .collect();
    assert!(
        ids.contains(&"hevy"),
        "hevy auto-installed from the staged bundle: {list}"
    );
    assert!(
        ids.contains(&"huawei-health"),
        "huawei-health auto-installed from the staged bundle: {list}"
    );
}
