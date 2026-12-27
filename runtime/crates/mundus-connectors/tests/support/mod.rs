//! Shared helpers for the bundle pre-install tests: build a synthetic
//! shipment bundle in exactly the shape `scripts/build-connectors.mjs`
//! emits — `catalog.json` at the bundle root plus `dist/<id>/` holding
//! the payload, `connector.json` and `integrity.json` — with real
//! sha256 digests computed through the crate's public helpers.

use std::collections::BTreeMap;
use std::path::Path;

use mundus_connectors::{file_sha256, integrity_digest};

/// The entry file name every synthetic package uses.
pub const ENTRY: &str = "main.js";

/// One synthetic package for the bundle builder.
pub struct Pkg {
    pub id: &'static str,
    pub version: &'static str,
    pub entry_source: &'static str,
    pub permissions: &'static [&'static str],
}

/// Build a bundle at `root` (created) holding `pkgs`; returns the root.
pub fn build_bundle(root: &Path, pkgs: &[Pkg]) -> std::path::PathBuf {
    let mut catalog_entries = Vec::new();
    for pkg in pkgs {
        let dir = root.join("dist").join(pkg.id);
        std::fs::create_dir_all(&dir).expect("package dir");
        std::fs::write(dir.join(ENTRY), pkg.entry_source).expect("entry file");
        let entry_sha = file_sha256(&dir.join(ENTRY)).expect("entry sha");
        let manifest = serde_json::json!({
            "id": pkg.id,
            "name": pkg.id,
            "version": pkg.version,
            "entry": ENTRY,
            "entrySha256": entry_sha,
            "permissions": pkg.permissions,
        });
        std::fs::write(
            dir.join("connector.json"),
            serde_json::to_string_pretty(&manifest).expect("manifest json"),
        )
        .expect("manifest file");
        let files = package_files(&dir);
        let digest = integrity_digest(&files);
        let integrity = serde_json::json!({
            "connector": pkg.id,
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
        catalog_entries.push(serde_json::json!({
            "id": pkg.id,
            "name": pkg.id,
            "version": pkg.version,
            "entry": ENTRY,
            "entrySha256": entry_sha,
            "permissions": pkg.permissions,
            "payload": format!("dist/{}", pkg.id),
            "integrity": {
                "algorithm": "sha256",
                "digest": digest,
                "files": files,
            },
        }));
    }
    let catalog = serde_json::json!({
        "version": 1,
        "builtAt": "2026-01-01T00:00:00Z",
        "toolchain": "test",
        "connectors": catalog_entries,
    });
    std::fs::write(
        root.join("catalog.json"),
        serde_json::to_string_pretty(&catalog).expect("catalog json"),
    )
    .expect("catalog file");
    root.to_path_buf()
}

/// The files map the build pins: every payload file plus
/// `connector.json`, keyed by `/`-separated relative path.
pub fn package_files(dir: &Path) -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for name in ["connector.json", ENTRY] {
        files.insert(
            name.to_string(),
            file_sha256(&dir.join(name)).expect("file sha"),
        );
    }
    files
}
