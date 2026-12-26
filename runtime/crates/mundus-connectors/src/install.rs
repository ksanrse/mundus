//! The connector package install path.
//!
//! Install copies a package from a local source directory into
//! `<node data dir>/connectors/<id>/` after verifying the entry file's
//! sha256 against the manifest's `entrySha256`. A hash mismatch refuses
//! the install; the loader re-verifies the installed entry before every
//! run, so tampering after install is refused too. Installing over an
//! existing connector is the update path: the candidate version must be
//! strictly newer. No network fetching in this slice.

use std::path::{Path, PathBuf};

use crate::error::ConnectorError;
use crate::integrity::file_sha256;
use crate::manifest::{ConnectorManifest, MANIFEST_FILE_NAME};

/// A connector installed under the connectors data dir.
#[derive(Clone, Debug)]
pub struct InstalledConnector {
    pub manifest: ConnectorManifest,
    /// The package directory `<data dir>/connectors/<id>/`.
    pub dir: PathBuf,
}

/// A loaded connector: manifest plus the verified entry source.
#[derive(Clone, Debug)]
pub struct LoadedConnector {
    pub manifest: ConnectorManifest,
    pub entry_source: String,
}

/// Installs and loads connectors under `<node data dir>/connectors/`.
#[derive(Clone, Debug)]
pub struct ConnectorInstaller {
    root: PathBuf,
}

impl ConnectorInstaller {
    /// The installer for a node data dir; packages live in its
    /// `connectors/` subdirectory.
    pub fn new(node_data_dir: &Path) -> Self {
        Self {
            root: node_data_dir.join("connectors"),
        }
    }

    /// Install (or update) the connector packaged in `source_dir`.
    ///
    /// Verifies the manifest and the entry sha256 before copying anything;
    /// when `id` is already installed the candidate version must be
    /// strictly newer ([`ConnectorError::NotNewer`] otherwise).
    pub fn install(&self, source_dir: &Path) -> Result<InstalledConnector, ConnectorError> {
        let manifest = read_manifest(source_dir)?;
        let entry_path = source_dir.join(&manifest.entry);
        verify_entry(&manifest, &entry_path)?;
        let target_dir = self.root.join(&manifest.id);
        if let Some(installed) = read_installed_manifest(&target_dir)? {
            let installed_version = installed.version()?;
            let candidate_version = manifest.version()?;
            if candidate_version <= installed_version {
                return Err(ConnectorError::NotNewer {
                    id: manifest.id.clone(),
                    installed: installed_version.to_string(),
                    candidate: candidate_version.to_string(),
                });
            }
        }
        let entry_bytes = std::fs::read(&entry_path).map_err(|source| ConnectorError::EntryIo {
            path: entry_path.clone(),
            source,
        })?;
        std::fs::create_dir_all(&target_dir).map_err(|source| ConnectorError::EntryIo {
            path: target_dir.clone(),
            source,
        })?;
        std::fs::write(
            target_dir.join(MANIFEST_FILE_NAME),
            manifest_json(&manifest)?,
        )
        .map_err(|source| ConnectorError::EntryIo {
            path: target_dir.join(MANIFEST_FILE_NAME),
            source,
        })?;
        std::fs::write(target_dir.join(&manifest.entry), entry_bytes).map_err(|source| {
            ConnectorError::EntryIo {
                path: target_dir.join(&manifest.entry),
                source,
            }
        })?;
        Ok(InstalledConnector {
            manifest,
            dir: target_dir,
        })
    }

    /// Load an installed connector, re-verifying the entry sha256 before
    /// returning its source. A tampered installed package is refused with
    /// [`ConnectorError::IntegrityMismatch`].
    pub fn load(&self, id: &str) -> Result<LoadedConnector, ConnectorError> {
        let dir = self.root.join(id);
        let manifest = read_installed_manifest(&dir)?.ok_or_else(|| {
            ConnectorError::InvalidManifest(format!("connector {id:?} is not installed"))
        })?;
        let entry_path = dir.join(&manifest.entry);
        verify_entry(&manifest, &entry_path)?;
        let entry_source =
            std::fs::read_to_string(&entry_path).map_err(|source| ConnectorError::EntryIo {
                path: entry_path.clone(),
                source,
            })?;
        Ok(LoadedConnector {
            manifest,
            entry_source,
        })
    }

    /// The installed version of `id`, if present and readable.
    pub fn installed_version(&self, id: &str) -> Option<semver::Version> {
        let dir = self.root.join(id);
        read_installed_manifest(&dir)
            .ok()
            .flatten()
            .and_then(|manifest| manifest.version().ok())
    }

    /// Every installed connector, sorted by id. A directory whose manifest
    /// does not parse is skipped — the list is a read-only view, not an
    /// integrity gate (every run re-verifies regardless).
    pub fn list(&self) -> Vec<InstalledConnector> {
        let mut installed = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return installed;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            if let Ok(Some(manifest)) = read_installed_manifest(&dir) {
                installed.push(InstalledConnector { manifest, dir });
            }
        }
        installed.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        installed
    }
}

fn read_manifest(package_dir: &Path) -> Result<ConnectorManifest, ConnectorError> {
    let path = package_dir.join(MANIFEST_FILE_NAME);
    let json = std::fs::read_to_string(&path).map_err(|source| ConnectorError::ManifestIo {
        path: path.clone(),
        source,
    })?;
    ConnectorManifest::parse(&json)
}

fn read_installed_manifest(dir: &Path) -> Result<Option<ConnectorManifest>, ConnectorError> {
    let path = dir.join(MANIFEST_FILE_NAME);
    match std::fs::read_to_string(&path) {
        Ok(json) => ConnectorManifest::parse(&json).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ConnectorError::ManifestIo { path, source }),
    }
}

fn verify_entry(manifest: &ConnectorManifest, entry_path: &Path) -> Result<(), ConnectorError> {
    let actual = file_sha256(entry_path).map_err(|source| ConnectorError::EntryIo {
        path: entry_path.to_path_buf(),
        source,
    })?;
    if actual != manifest.entry_sha256 {
        return Err(ConnectorError::IntegrityMismatch {
            id: manifest.id.clone(),
            expected: manifest.entry_sha256.clone(),
            actual,
        });
    }
    Ok(())
}

fn manifest_json(manifest: &ConnectorManifest) -> Result<String, ConnectorError> {
    serde_json::to_string_pretty(manifest)
        .map_err(|error| ConnectorError::InvalidManifest(format!("does not serialize: {error}")))
}
