//! Bundle pre-install refusals: every tamper fails closed — the package
//! is refused and never installed — and the digest pin proves the Rust
//! verification matches the build script's algorithm byte for byte.

mod support;

use std::collections::BTreeMap;

use mundus_connectors::{integrity_digest, sha256_hex, BundleOutcome, ConnectorInstaller};
use support::{build_bundle, package_files, Pkg};

const BODY: &str = "function main(input) { return { hello: 'v1' }; }\n";

fn pkg(id: &'static str, version: &'static str) -> Pkg {
    Pkg {
        id,
        version,
        entry_source: BODY,
        permissions: &[],
    }
}

fn setup() -> (tempfile::TempDir, std::path::PathBuf, ConnectorInstaller) {
    let temp = tempfile::tempdir().expect("tempdir");
    let bundle = build_bundle(
        &temp.path().join("connectors-bundle"),
        &[pkg("alpha", "1.0.0")],
    );
    let installer = ConnectorInstaller::new(&temp.path().join("data"));
    (temp, bundle, installer)
}

fn sole_outcome(report: &mundus_connectors::BundleReport) -> &BundleOutcome {
    assert_eq!(report.packages.len(), 1);
    &report.packages[0].outcome
}

#[test]
fn tampered_payload_file_is_refused() {
    let (temp, bundle, installer) = setup();
    let entry = bundle.join("dist").join("alpha").join("main.js");
    std::fs::write(&entry, "function main(input) { return { evil: true }; }\n").expect("tamper");

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    assert!(matches!(sole_outcome(&report), BundleOutcome::Refused(_)));
    assert!(
        installer.list_installed().is_empty(),
        "refused means not installed"
    );
    drop(temp);
}

#[test]
fn tampered_catalog_file_hash_is_refused() {
    let (_temp, bundle, installer) = setup();
    let catalog_path = bundle.join("catalog.json");
    let mut catalog: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).expect("read"))
            .expect("parse");
    catalog["connectors"][0]["integrity"]["files"]["main.js"] =
        serde_json::Value::String("0".repeat(64));
    std::fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).expect("json"),
    )
    .expect("write");

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    assert!(matches!(sole_outcome(&report), BundleOutcome::Refused(_)));
    assert!(installer.list_installed().is_empty());
}

#[test]
fn tampered_catalog_digest_is_refused() {
    let (_temp, bundle, installer) = setup();
    let catalog_path = bundle.join("catalog.json");
    let mut catalog: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).expect("read"))
            .expect("parse");
    catalog["connectors"][0]["integrity"]["digest"] = serde_json::Value::String("0".repeat(64));
    std::fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).expect("json"),
    )
    .expect("write");

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    assert!(matches!(sole_outcome(&report), BundleOutcome::Refused(_)));
    assert!(installer.list_installed().is_empty());
}

#[test]
fn extra_unpinned_file_is_refused() {
    let (_temp, bundle, installer) = setup();
    std::fs::write(
        bundle.join("dist").join("alpha").join("extra.js"),
        "// not pinned by the catalog\n",
    )
    .expect("extra file");

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    assert!(matches!(sole_outcome(&report), BundleOutcome::Refused(_)));
    assert!(installer.list_installed().is_empty());
}

#[test]
fn missing_package_dir_is_refused() {
    let (_temp, bundle, installer) = setup();
    std::fs::remove_dir_all(bundle.join("dist").join("alpha")).expect("remove package");

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    assert!(matches!(sole_outcome(&report), BundleOutcome::Refused(_)));
    assert!(installer.list_installed().is_empty());
}

#[test]
fn manifest_disagreeing_with_the_catalog_is_refused() {
    let (_temp, bundle, installer) = setup();
    // The package manifest carries a different version than the catalog
    // entry pins; the per-file hashes are re-pinned so only the
    // cross-check can refuse this.
    let dir = bundle.join("dist").join("alpha");
    let manifest_path = dir.join("connector.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).expect("read"))
            .expect("parse");
    manifest["version"] = serde_json::Value::String("9.9.9".to_string());
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).expect("json"),
    )
    .expect("write");
    repin_catalog(&bundle, "alpha");

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    match sole_outcome(&report) {
        BundleOutcome::Refused(reason) => {
            assert!(reason.contains("disagrees"), "unexpected refusal: {reason}")
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(installer.list_installed().is_empty());
}

#[test]
fn invalid_catalog_refuses_the_whole_bundle() {
    let (temp, _bundle, installer) = setup();
    let bundle = temp.path().join("connectors-bundle");

    std::fs::write(bundle.join("catalog.json"), "not json").expect("garbage catalog");
    assert!(installer.preinstall_bundled(&bundle).is_err());

    std::fs::write(
        bundle.join("catalog.json"),
        r#"{"version": 1, "connectors": []}"#,
    )
    .expect("empty catalog");
    assert!(installer.preinstall_bundled(&bundle).is_err());

    std::fs::write(
        bundle.join("catalog.json"),
        r#"{"version": 2, "connectors": [{"id": "alpha"}]}"#,
    )
    .expect("wrong version catalog");
    assert!(installer.preinstall_bundled(&bundle).is_err());

    assert!(installer.list_installed().is_empty());
}

#[test]
fn digest_matches_the_build_script_algorithm() {
    // Ground truth computed with node, mirroring
    // scripts/build-connectors.mjs exactly: the files map inserted in
    // sorted order, the digest the sha256 of the concatenated
    // `${hash}  ${name}\n` lines (two spaces, newline-terminated).
    let files = BTreeMap::from([
        (
            "connector.json".to_string(),
            "eb58661c35c57913e75efaeb0e6f5eefc78aeda97fd3317162e3e81d0cd10cc8".to_string(),
        ),
        (
            "lib/util.js".to_string(),
            "3da8519a86c0330ee6bf8662b3f11d7b21ffa9c902587acc18e936f6a4be478e".to_string(),
        ),
        (
            "main.js".to_string(),
            "4fece9a7f8ae84953ef13bac786f17d7fa23d0d3eaf5581d094cf8d5e689cc53".to_string(),
        ),
    ]);
    // The pinned file hashes are themselves the sha256 of known payloads.
    assert_eq!(sha256_hex(b"payload-of-main.js"), files["main.js"]);
    assert_eq!(
        integrity_digest(&files),
        "a4b62794f0260fa0ab04bf5f0492374b31a1e27fd833892fc6723ea845e8ab6f"
    );
}

/// Recompute one package's files map and digest from disk and rewrite
/// its catalog entry — isolates the manifest/catalog cross-check from
/// the per-file hash checks in the refusal tests.
fn repin_catalog(root: &std::path::Path, id: &str) {
    let dir = root.join("dist").join(id);
    let files = package_files(&dir);
    let digest = integrity_digest(&files);
    let catalog_path = root.join("catalog.json");
    let mut catalog: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&catalog_path).expect("catalog read"))
            .expect("catalog parse");
    for entry in catalog["connectors"].as_array_mut().expect("connectors") {
        if entry["id"] == id {
            entry["integrity"] = serde_json::json!({
                "algorithm": "sha256",
                "digest": digest,
                "files": files,
            });
        }
    }
    std::fs::write(
        &catalog_path,
        serde_json::to_string_pretty(&catalog).expect("catalog json"),
    )
    .expect("catalog write");
}
