//! Install path: manifest validation, sha256 integrity, tamper refusal,
//! and the update version comparison.

use std::path::{Path, PathBuf};

use mundus_connectors::{sha256_hex, ConnectorError, ConnectorInstaller, ConnectorManifest};
use serde_json::json;

const ENTRY: &str = "connector.js";

/// Write a package directory with a manifest whose `entrySha256` matches
/// `entry_body` (unless `pinned_sha` overrides it).
fn write_package(dir: &Path, id: &str, version: &str, entry_body: &str, permissions: &[&str]) {
    write_package_with_sha(dir, id, version, entry_body, permissions, None);
}

fn write_package_with_sha(
    dir: &Path,
    id: &str,
    version: &str,
    entry_body: &str,
    permissions: &[&str],
    pinned_sha: Option<&str>,
) {
    std::fs::create_dir_all(dir).expect("package dir");
    std::fs::write(dir.join(ENTRY), entry_body).expect("entry file");
    let sha = pinned_sha
        .map(str::to_owned)
        .unwrap_or_else(|| sha256_hex(entry_body.as_bytes()));
    let manifest = json!({
        "id": id,
        "name": "Demo",
        "version": version,
        "entry": ENTRY,
        "entrySha256": sha,
        "permissions": permissions,
    });
    std::fs::write(
        dir.join("connector.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest json"),
    )
    .expect("manifest file");
}

fn installer(temp: &tempfile::TempDir) -> ConnectorInstaller {
    ConnectorInstaller::new(&temp.path().join("data"))
}

#[test]
fn install_copies_the_package_and_load_returns_the_entry() {
    let temp = tempfile::tempdir().expect("tempdir");
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &["kv.get"],
    );
    let installer = installer(&temp);
    let installed = installer.install(&source).expect("install");
    assert_eq!(installed.manifest.id, "demo");
    assert!(installed.dir.join("connector.json").is_file());
    assert!(installed.dir.join(ENTRY).is_file());
    assert_eq!(
        installer.installed_version("demo"),
        Some(semver::Version::new(1, 0, 0))
    );
    let loaded = installer.load("demo").expect("load");
    assert_eq!(loaded.entry_source, "function main() { return 1; }");
    assert_eq!(loaded.manifest.permissions, vec!["kv.get".to_owned()]);
}

#[test]
fn tampered_source_package_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &[],
    );
    // Tamper with the entry after the manifest pinned its hash.
    std::fs::write(source.join(ENTRY), "function main() { return 2; }").expect("tamper");
    let installer = installer(&temp);
    let error = installer
        .install(&source)
        .expect_err("tampered package must be refused");
    assert!(
        matches!(error, ConnectorError::IntegrityMismatch { .. }),
        "got: {error}"
    );
    assert!(
        !installer.installed_version("demo").is_some(),
        "nothing may be copied on a hash mismatch"
    );
}

#[test]
fn tampered_installed_package_is_refused_on_load() {
    let temp = tempfile::tempdir().expect("tempdir");
    let source = temp.path().join("pkg");
    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &[],
    );
    let installer = installer(&temp);
    let installed = installer.install(&source).expect("install");
    std::fs::write(installed.dir.join(ENTRY), "function main() { return 2; }").expect("tamper");
    let error = installer
        .load("demo")
        .expect_err("tampered install must be refused");
    assert!(
        matches!(error, ConnectorError::IntegrityMismatch { .. }),
        "got: {error}"
    );
}

#[test]
fn update_requires_a_strictly_newer_version() {
    let temp = tempfile::tempdir().expect("tempdir");
    let installer = installer(&temp);
    let source = temp.path().join("pkg");

    write_package(
        &source,
        "demo",
        "1.0.0",
        "function main() { return 1; }",
        &[],
    );
    installer.install(&source).expect("install 1.0.0");

    // Same version again: refused.
    let error = installer
        .install(&source)
        .expect_err("same version must be refused");
    assert!(
        matches!(error, ConnectorError::NotNewer { .. }),
        "got: {error}"
    );

    // Older version: refused.
    write_package(
        &source,
        "demo",
        "0.9.0",
        "function main() { return 0; }",
        &[],
    );
    let error = installer
        .install(&source)
        .expect_err("older version must be refused");
    assert!(
        matches!(error, ConnectorError::NotNewer { .. }),
        "got: {error}"
    );
    assert_eq!(
        installer.installed_version("demo"),
        Some(semver::Version::new(1, 0, 0)),
        "a refused update must not touch the installed package"
    );

    // Newer version: installed, and the load returns the new entry.
    write_package(
        &source,
        "demo",
        "1.1.0",
        "function main() { return 11; }",
        &[],
    );
    installer.install(&source).expect("install 1.1.0");
    assert_eq!(
        installer.installed_version("demo"),
        Some(semver::Version::new(1, 1, 0))
    );
    let loaded = installer.load("demo").expect("load");
    assert_eq!(loaded.entry_source, "function main() { return 11; }");
}

#[test]
fn invalid_manifests_are_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let source = temp.path().join("pkg");
    let installer = installer(&temp);

    // Path traversal in the id.
    write_package(&source, "../escape", "1.0.0", "x", &[]);
    let error = installer
        .install(&source)
        .expect_err("bad id must be refused");
    assert!(
        matches!(error, ConnectorError::InvalidManifest(_)),
        "got: {error}"
    );

    // Path separators in the entry name.
    write_package(&source, "demo", "1.0.0", "x", &[]);
    let manifest_path = source.join("connector.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("manifest"))
            .expect("json");
    manifest["entry"] = json!("sub/dir.js");
    std::fs::write(
        &manifest_path,
        serde_json::to_string(&manifest).expect("json"),
    )
    .expect("write");
    let error = installer
        .install(&source)
        .expect_err("bad entry must be refused");
    assert!(
        matches!(error, ConnectorError::InvalidManifest(_)),
        "got: {error}"
    );

    // A malformed sha256 pin.
    write_package_with_sha(&source, "demo", "1.0.0", "x", &[], Some("not-a-sha"));
    let error = installer
        .install(&source)
        .expect_err("bad sha must be refused");
    assert!(
        matches!(error, ConnectorError::InvalidManifest(_)),
        "got: {error}"
    );

    // Direct parse validation agrees.
    let error = ConnectorManifest::parse("{\"id\":\"\"}").expect_err("empty id must be refused");
    assert!(
        matches!(error, ConnectorError::InvalidManifest(_)),
        "got: {error}"
    );
}

#[test]
fn loading_an_uninstalled_connector_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let installer = installer(&temp);
    let error = installer.load("nope").expect_err("not installed");
    assert!(
        matches!(error, ConnectorError::InvalidManifest(_)),
        "got: {error}"
    );
}

#[test]
fn fixture_package_hash_matches_the_committed_entry() {
    // The committed hello fixture pins its entry sha256; this guards the
    // pin against accidental edits (line endings included).
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hello");
    let manifest = ConnectorManifest::parse(
        &std::fs::read_to_string(fixture.join("connector.json")).expect("fixture manifest"),
    )
    .expect("fixture manifest parses");
    let actual =
        mundus_connectors::file_sha256(&fixture.join(&manifest.entry)).expect("fixture entry");
    assert_eq!(
        actual, manifest.entry_sha256,
        "fixture entrySha256 is stale"
    );
}
