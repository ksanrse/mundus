//! Install-or-existing and listing behavior: repeat imports are no-ops,
//! newer versions update in place, older ones and tampered sources are
//! refused.

use std::path::Path;

use mundus_connectors::{sha256_hex, ConnectorError, ConnectorInstaller};
use serde_json::json;

const ENTRY: &str = "connector.js";

/// Write a package directory with a manifest whose `entrySha256` matches
/// `entry_body`.
fn write_package(dir: &Path, id: &str, version: &str, entry_body: &str, permissions: &[&str]) {
    std::fs::create_dir_all(dir).expect("package dir");
    std::fs::write(dir.join(ENTRY), entry_body).expect("entry file");
    let manifest = json!({
        "id": id,
        "name": "Demo",
        "version": version,
        "entry": ENTRY,
        "entrySha256": sha256_hex(entry_body.as_bytes()),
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
fn repeat_import_returns_the_existing_install_and_update_replaces_it() {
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
    let first = installer
        .install_or_existing(&source)
        .expect("install 1.0.0");
    assert_eq!(first.manifest.version, "1.0.0");

    // Repeat import of the same version: the existing install is returned.
    let again = installer
        .install_or_existing(&source)
        .expect("repeat import is a no-op");
    assert_eq!(again.manifest.version, "1.0.0");
    assert_eq!(again.dir, first.dir);

    // A strictly older candidate is still refused.
    write_package(
        &source,
        "demo",
        "0.9.0",
        "function main() { return 0; }",
        &[],
    );
    let error = installer
        .install_or_existing(&source)
        .expect_err("older version must be refused");
    assert!(
        matches!(error, ConnectorError::NotNewer { .. }),
        "got: {error}"
    );

    // A newer version replaces the install without any rebuild step.
    write_package(
        &source,
        "demo",
        "1.1.0",
        "function main() { return 11; }",
        &[],
    );
    let updated = installer
        .install_or_existing(&source)
        .expect("update to 1.1.0");
    assert_eq!(updated.manifest.version, "1.1.0");
    let loaded = installer.load("demo").expect("load");
    assert_eq!(loaded.entry_source, "function main() { return 11; }");

    // A tampered source is refused even when the version matches.
    write_package(
        &source,
        "demo",
        "1.1.0",
        "function main() { return 11; }",
        &[],
    );
    std::fs::write(source.join(ENTRY), "function main() { return 12; }").expect("tamper");
    let error = installer
        .install_or_existing(&source)
        .expect_err("tampered repeat import must be refused");
    assert!(
        matches!(error, ConnectorError::IntegrityMismatch { .. }),
        "got: {error}"
    );
}

#[test]
fn list_installed_returns_the_installed_manifests_sorted_by_id() {
    let temp = tempfile::tempdir().expect("tempdir");
    let installer = installer(&temp);
    assert!(installer.list_installed().is_empty());
    for id in ["beta", "alpha"] {
        let source = temp.path().join(id);
        write_package(&source, id, "1.0.0", "function main() { return 1; }", &[]);
        installer.install(&source).expect("install");
    }
    let ids: Vec<String> = installer
        .list_installed()
        .iter()
        .map(|manifest| manifest.id.clone())
        .collect();
    assert_eq!(ids, vec!["alpha".to_string(), "beta".to_string()]);
}
