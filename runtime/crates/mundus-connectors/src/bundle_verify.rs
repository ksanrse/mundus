//! The on-disk verification of one bundled package against its catalog
//! entry — every check must pass before the package directory is handed
//! to the install path.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::bundle::CatalogEntry;
use crate::error::ConnectorError;
use crate::integrity::{file_sha256, integrity_digest};
use crate::manifest::{valid_id, ConnectorManifest, MANIFEST_FILE_NAME};

/// Verify one catalog package against the bundle on disk; returns the
/// package directory when every check passes.
pub(crate) fn verify_package(
    bundle_dir: &Path,
    entry: &CatalogEntry,
) -> Result<PathBuf, ConnectorError> {
    let refused = |detail: String| ConnectorError::BundleIntegrity {
        id: entry.id.clone(),
        detail,
    };
    if !valid_id(&entry.id) {
        return Err(ConnectorError::InvalidCatalog(format!(
            "connector id {:?} is not a single safe path component",
            entry.id
        )));
    }
    let contracted_payload = format!("dist/{}", entry.id);
    if entry.payload != contracted_payload {
        return Err(refused(format!(
            "catalog payload {:?} is not the contracted {contracted_payload:?}",
            entry.payload
        )));
    }
    if entry.integrity.algorithm != "sha256" {
        return Err(refused(format!(
            "unsupported integrity algorithm {:?}",
            entry.integrity.algorithm
        )));
    }
    let package_dir = bundle_dir.join(&entry.payload);
    // The on-disk file universe must equal the catalog's files map
    // exactly — the same universe scripts/build-connectors.mjs hashes
    // (dotfiles and node_modules skipped, the root integrity.json
    // excluded).
    let on_disk = list_package_files(&package_dir).map_err(|source| ConnectorError::CatalogIo {
        path: package_dir.clone(),
        source,
    })?;
    let on_disk_refs: BTreeSet<&str> = on_disk.iter().map(String::as_str).collect();
    let pinned: BTreeSet<&str> = entry.integrity.files.keys().map(String::as_str).collect();
    if let Some(name) = on_disk_refs.difference(&pinned).next() {
        return Err(refused(format!(
            "package holds file {name:?} the catalog does not pin"
        )));
    }
    if let Some(name) = pinned.difference(&on_disk_refs).next() {
        return Err(refused(format!(
            "catalog pins file {name:?} missing from the package"
        )));
    }
    for (name, expected) in &entry.integrity.files {
        if !safe_relative(name) {
            return Err(refused(format!(
                "catalog file name {name:?} is not a safe relative path"
            )));
        }
        let path = package_dir.join(name);
        let actual = file_sha256(&path).map_err(|source| ConnectorError::EntryIo {
            path: path.clone(),
            source,
        })?;
        if actual != *expected {
            return Err(refused(format!(
                "file {name:?} sha256 mismatch: catalog pins {expected}, actual {actual}"
            )));
        }
    }
    let digest = integrity_digest(&entry.integrity.files);
    if digest != entry.integrity.digest {
        return Err(refused(format!(
            "integrity digest mismatch: catalog pins {}, recomputed {digest}",
            entry.integrity.digest
        )));
    }
    // The package manifest must parse as the Rust shape and agree with
    // the catalog entry on every field the catalog pins.
    let manifest_path = package_dir.join(MANIFEST_FILE_NAME);
    let json =
        std::fs::read_to_string(&manifest_path).map_err(|source| ConnectorError::ManifestIo {
            path: manifest_path.clone(),
            source,
        })?;
    let manifest = ConnectorManifest::parse(&json)?;
    if manifest.id != entry.id
        || manifest.version != entry.version
        || manifest.entry != entry.entry
        || manifest.entry_sha256 != entry.entry_sha256
        || manifest.permissions != entry.permissions
    {
        return Err(refused(
            "connector.json disagrees with the catalog entry".to_string(),
        ));
    }
    // entrySha256 pins the built entry file (the install path
    // re-verifies it too, before any version decision).
    let entry_path = package_dir.join(&manifest.entry);
    let actual = file_sha256(&entry_path).map_err(|source| ConnectorError::EntryIo {
        path: entry_path.clone(),
        source,
    })?;
    if actual != manifest.entry_sha256 {
        return Err(ConnectorError::IntegrityMismatch {
            id: manifest.id.clone(),
            expected: manifest.entry_sha256.clone(),
            actual,
        });
    }
    Ok(package_dir)
}

/// The package's file universe, mirroring the build's `listFiles`:
/// recursive, `/`-separated relative paths, dotfiles and `node_modules`
/// skipped, the root `integrity.json` excluded.
fn list_package_files(package_dir: &Path) -> std::io::Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    collect_package_files(package_dir, package_dir, &mut found)?;
    Ok(found)
}

fn collect_package_files(
    dir: &Path,
    base: &Path,
    found: &mut BTreeSet<String>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "non-UTF-8 file name in a connector package",
            )
        })?;
        if name.starts_with('.') || name == "node_modules" {
            continue;
        }
        let full = entry.path();
        if full.is_dir() {
            collect_package_files(&full, base, found)?;
        } else {
            let relative = full
                .strip_prefix(base)
                .expect("walk stays under the package dir")
                .to_string_lossy()
                .replace('\\', "/");
            if relative != "integrity.json" {
                found.insert(relative);
            }
        }
    }
    Ok(())
}

/// A catalog file name must stay inside the package directory.
fn safe_relative(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\\')
        && Path::new(name).is_relative()
        && Path::new(name)
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}
