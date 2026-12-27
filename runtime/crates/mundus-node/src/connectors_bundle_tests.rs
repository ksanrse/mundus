//! Bring-up pre-install wiring: bundle dir resolution priority and the
//! end-to-end bring-up path (fresh install, idempotent repeat, tampered
//! bundle refused fail-closed, no bundle skips silently).

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::Path;

use mundus_connectors::{file_sha256, integrity_digest, BundleOutcome, ConnectorInstaller};
use serde_json::json;

use super::{preinstall_at_bringup, resolve_bundle_dir, BUNDLE_DIR_NAME};

const BODY: &str = "function main(input) { return { hello: 'v1' }; }\n";

/// Write a one-package bundle in the exact shape
/// `scripts/build-connectors.mjs` emits (catalog.json + dist/<id>/ with
/// connector.json, the payload and integrity.json).
fn write_bundle(root: &Path, id: &str, version: &str, body: &str) {
    let dir = root.join("dist").join(id);
    std::fs::create_dir_all(&dir).expect("package dir");
    std::fs::write(dir.join("main.js"), body).expect("entry file");
    let entry_sha = file_sha256(&dir.join("main.js")).expect("entry sha");
    let manifest = json!({
        "id": id,
        "name": id,
        "version": version,
        "entry": "main.js",
        "entrySha256": entry_sha,
        "permissions": [],
    });
    std::fs::write(
        dir.join("connector.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest json"),
    )
    .expect("manifest file");
    let files = BTreeMap::from([
        (
            "connector.json".to_string(),
            file_sha256(&dir.join("connector.json")).expect("manifest sha"),
        ),
        ("main.js".to_string(), entry_sha.clone()),
    ]);
    let digest = integrity_digest(&files);
    let integrity = json!({
        "connector": id,
        "builtAt": "2026-01-01T00:00:00Z",
        "toolchain": "test",
        "algorithm": "sha256",
        "files": files,
        "digest": digest,
    });
    std::fs::write(
        dir.join("integrity.json"),
        serde_json::to_string_pretty(&integrity).expect("integrity json"),
    )
    .expect("integrity file");
    let catalog = json!({
        "version": 1,
        "builtAt": "2026-01-01T00:00:00Z",
        "toolchain": "test",
        "connectors": [{
            "id": id,
            "name": id,
            "version": version,
            "entry": "main.js",
            "entrySha256": entry_sha,
            "permissions": [],
            "payload": format!("dist/{id}"),
            "integrity": { "algorithm": "sha256", "digest": digest, "files": files },
        }],
    });
    std::fs::write(
        root.join("catalog.json"),
        serde_json::to_string_pretty(&catalog).expect("catalog json"),
    )
    .expect("catalog file");
}

#[test]
fn env_override_wins_over_the_exe_dir_bundle() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exe_dir = temp.path().join("bin");
    write_bundle(&exe_dir.join(BUNDLE_DIR_NAME), "alpha", "1.0.0", BODY);
    let pinned_dir = temp.path().join("pinned");
    write_bundle(&pinned_dir, "beta", "2.0.0", BODY);

    let pinned_env = Some(OsStr::new(pinned_dir.to_str().expect("utf8")));
    let resolved = resolve_bundle_dir(pinned_env, Some(&exe_dir));

    assert_eq!(resolved.expect("resolved"), pinned_dir);
}

#[test]
fn exe_dir_bundle_is_the_default() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exe_dir = temp.path().join("bin");
    let bundle = exe_dir.join(BUNDLE_DIR_NAME);
    write_bundle(&bundle, "alpha", "1.0.0", BODY);

    assert_eq!(
        resolve_bundle_dir(None, Some(&exe_dir)).expect("resolved"),
        bundle
    );
}

#[test]
fn parent_dir_fallback_covers_the_nsis_resources_layout() {
    let temp = tempfile::tempdir().expect("tempdir");
    // NSIS: resources/connectors-bundle next to resources/engine and
    // resources/cli; the engine binary's exe dir is resources/engine.
    let resources = temp.path().join("resources");
    let exe_dir = resources.join("engine");
    std::fs::create_dir_all(&exe_dir).expect("engine dir");
    let bundle = resources.join(BUNDLE_DIR_NAME);
    write_bundle(&bundle, "alpha", "1.0.0", BODY);

    assert_eq!(
        resolve_bundle_dir(None, Some(&exe_dir)).expect("resolved"),
        bundle
    );
}

#[test]
fn resources_dir_fallback_covers_the_macos_app_layout() {
    let temp = tempfile::tempdir().expect("tempdir");
    // macOS .app: Contents/Resources/connectors-bundle next to
    // Contents/MacOS; the shipped binary's exe dir is Contents/MacOS.
    let contents = temp.path().join("Mundus.app").join("Contents");
    let exe_dir = contents.join("MacOS");
    std::fs::create_dir_all(&exe_dir).expect("macos dir");
    let bundle = contents.join("Resources").join(BUNDLE_DIR_NAME);
    write_bundle(&bundle, "alpha", "1.0.0", BODY);

    assert_eq!(
        resolve_bundle_dir(None, Some(&exe_dir)).expect("resolved"),
        bundle
    );
}

#[test]
fn the_nsis_parent_beats_the_macos_resources_fallback() {
    let temp = tempfile::tempdir().expect("tempdir");
    // Priority order is fixed: exe dir, then the parent (NSIS), then the
    // parent's Resources (macOS .app). With both present the NSIS layout
    // wins, so an existing Windows resolution never changes.
    let contents = temp.path().join("Mundus.app").join("Contents");
    let exe_dir = contents.join("MacOS");
    std::fs::create_dir_all(&exe_dir).expect("macos dir");
    let nsis_bundle = contents.join(BUNDLE_DIR_NAME);
    write_bundle(&nsis_bundle, "alpha", "1.0.0", BODY);
    let macos_bundle = contents.join("Resources").join(BUNDLE_DIR_NAME);
    write_bundle(&macos_bundle, "beta", "2.0.0", BODY);

    assert_eq!(
        resolve_bundle_dir(None, Some(&exe_dir)).expect("resolved"),
        nsis_bundle
    );
}

#[test]
fn no_bundle_anywhere_resolves_to_none() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exe_dir = temp.path().join("bin");
    std::fs::create_dir_all(&exe_dir).expect("bin dir");

    assert_eq!(resolve_bundle_dir(None, Some(&exe_dir)), None);
    assert_eq!(resolve_bundle_dir(None, None), None);
    // An empty env var does not pin anything.
    assert_eq!(
        resolve_bundle_dir(Some(OsStr::new("")), Some(&exe_dir)),
        None
    );
}

#[test]
fn a_pinned_bundle_dir_is_returned_even_when_missing() {
    // Explicit configuration wins: a pinned dir that does not hold a
    // catalog surfaces as a loud refusal at bring-up, not a silent skip.
    let temp = tempfile::tempdir().expect("tempdir");
    let pinned = temp.path().join("missing");

    let resolved = resolve_bundle_dir(Some(OsStr::new(pinned.to_str().expect("utf8"))), None);

    assert_eq!(resolved.expect("resolved"), pinned);
}

#[test]
fn bringup_preinstalls_then_repeats_as_a_noop() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exe_dir = temp.path().join("bin");
    write_bundle(&exe_dir.join(BUNDLE_DIR_NAME), "alpha", "1.0.0", BODY);
    let data_dir = temp.path().join("data");

    let first = preinstall_at_bringup(&data_dir, None, Some(&exe_dir)).expect("first report");
    assert_eq!(first.packages[0].outcome, BundleOutcome::Installed);
    let installer = ConnectorInstaller::new(&data_dir);
    assert_eq!(installer.list_installed().len(), 1);
    assert_eq!(installer.load("alpha").expect("load").entry_source, BODY);

    let second = preinstall_at_bringup(&data_dir, None, Some(&exe_dir)).expect("repeat report");
    assert_eq!(second.packages[0].outcome, BundleOutcome::Kept);
    assert_eq!(installer.list_installed().len(), 1);
}

#[test]
fn bringup_refuses_a_tampered_bundle_fail_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exe_dir = temp.path().join("bin");
    let bundle = exe_dir.join(BUNDLE_DIR_NAME);
    write_bundle(&bundle, "alpha", "1.0.0", BODY);
    std::fs::write(
        bundle.join("dist").join("alpha").join("main.js"),
        "// tampered\n",
    )
    .expect("tamper");
    let data_dir = temp.path().join("data");

    let report = preinstall_at_bringup(&data_dir, None, Some(&exe_dir)).expect("report");

    assert!(matches!(
        report.packages[0].outcome,
        BundleOutcome::Refused(_)
    ));
    assert!(ConnectorInstaller::new(&data_dir)
        .list_installed()
        .is_empty());
}

#[test]
fn bringup_without_a_bundle_skips_silently() {
    let temp = tempfile::tempdir().expect("tempdir");
    let exe_dir = temp.path().join("bin");
    std::fs::create_dir_all(&exe_dir).expect("bin dir");

    assert!(preinstall_at_bringup(&temp.path().join("data"), None, Some(&exe_dir)).is_none());
}
