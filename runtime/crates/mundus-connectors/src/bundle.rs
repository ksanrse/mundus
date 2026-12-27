//! The bundled official connector packages (the shipment bundle) and the
//! bring-up pre-install.
//!
//! Every shipment stages the official packages under
//! `<bundle>/connectors-bundle/`: a [`CATALOG_FILE_NAME`] (per-package
//! id, version, `entrySha256`, permissions and sha256 digests) next to
//! `dist/<id>/` (payload + `connector.json` + `integrity.json`) — the
//! layout `scripts/build-connectors.mjs` emits and the packagers stage
//! verbatim. At node bring-up the bundle is verified against the catalog
//! digests and each `connector.json` `entrySha256` before anything is
//! installed, exactly like the local install path; a tampered package is
//! refused fail-closed and never installed.
//!
//! Pre-install is idempotent: a repeat bring-up is a no-op, a strictly
//! newer bundled version updates in place, and an older bundled version
//! never downgrades a newer manual install. Catalog-level failures
//! (unreadable or invalid `catalog.json`) refuse the whole bundle; the
//! per-package outcomes are reported in [`BundleReport`].

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use crate::bundle_verify::verify_package;
use crate::error::ConnectorError;
use crate::install::ConnectorInstaller;

/// The catalog file name at the bundle root.
pub const CATALOG_FILE_NAME: &str = "catalog.json";

/// The catalog format version this crate verifies (the build emits 1).
const CATALOG_VERSION: u64 = 1;

/// The outcome of one bundled package at bring-up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BundleOutcome {
    /// Fresh install.
    Installed,
    /// A strictly newer bundled version replaced an older install.
    Updated,
    /// Same version already installed (a repeat bring-up), or a newer
    /// manual install exists and the older bundled version was not
    /// allowed to downgrade it.
    Kept,
    /// Refused fail-closed (tampered or invalid); nothing was installed.
    Refused(String),
}

/// One bundled package's bring-up result.
#[derive(Clone, Debug)]
pub struct BundlePackageReport {
    /// The connector id.
    pub id: String,
    /// The bundled version.
    pub version: String,
    /// What bring-up did with the package.
    pub outcome: BundleOutcome,
}

/// The bring-up pre-install report for one bundle.
#[derive(Clone, Debug, Default)]
pub struct BundleReport {
    /// One entry per catalog package, in catalog order.
    pub packages: Vec<BundlePackageReport>,
}

impl BundleReport {
    /// How many packages were refused (tampered or invalid).
    pub fn refused_count(&self) -> usize {
        self.packages
            .iter()
            .filter(|package| matches!(package.outcome, BundleOutcome::Refused(_)))
            .count()
    }
}

/// The bundle `catalog.json` — the fields the verification relies on;
/// the store fields the build spreads into each entry are ignored.
#[derive(Debug, Deserialize)]
pub(crate) struct Catalog {
    version: u64,
    connectors: Vec<CatalogEntry>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CatalogEntry {
    pub(crate) id: String,
    pub(crate) version: String,
    pub(crate) entry: String,
    #[serde(rename = "entrySha256")]
    pub(crate) entry_sha256: String,
    #[serde(default)]
    pub(crate) permissions: Vec<String>,
    pub(crate) payload: String,
    pub(crate) integrity: CatalogIntegrity,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CatalogIntegrity {
    pub(crate) algorithm: String,
    pub(crate) digest: String,
    pub(crate) files: BTreeMap<String, String>,
}

impl ConnectorInstaller {
    /// Verify the shipment bundle at `bundle_dir` against its catalog
    /// and pre-install every package that passes, fail-closed per
    /// package.
    ///
    /// Catalog-level failures (unreadable or invalid `catalog.json`)
    /// refuse the whole bundle ([`ConnectorError::CatalogIo`] /
    /// [`ConnectorError::InvalidCatalog`]); per-package failures are
    /// reported as [`BundleOutcome::Refused`] and never installed.
    pub fn preinstall_bundled(&self, bundle_dir: &Path) -> Result<BundleReport, ConnectorError> {
        let catalog = read_catalog(bundle_dir)?;
        let mut report = BundleReport::default();
        for entry in &catalog.connectors {
            report
                .packages
                .push(self.preinstall_package(bundle_dir, entry));
        }
        Ok(report)
    }

    fn preinstall_package(&self, bundle_dir: &Path, entry: &CatalogEntry) -> BundlePackageReport {
        let outcome = match verify_package(bundle_dir, entry) {
            Err(error) => BundleOutcome::Refused(error.to_string()),
            Ok(package_dir) => self.install_verified(&package_dir, entry),
        };
        BundlePackageReport {
            id: entry.id.clone(),
            version: entry.version.clone(),
            outcome,
        }
    }

    /// Install one already-verified package with bring-up semantics: an
    /// older bundled version never downgrades a newer install; otherwise
    /// the standard install-or-existing path decides (its source entry
    /// hash is verified before any version decision).
    fn install_verified(&self, package_dir: &Path, entry: &CatalogEntry) -> BundleOutcome {
        let candidate = match semver::Version::parse(&entry.version) {
            Ok(version) => version,
            Err(error) => {
                return BundleOutcome::Refused(format!(
                    "bundled version {:?} is not semver: {error}",
                    entry.version
                ))
            }
        };
        let prior = self.installed_version(&entry.id);
        if let Some(installed) = &prior {
            if *installed > candidate {
                return BundleOutcome::Kept;
            }
        }
        match self.install_or_existing(package_dir) {
            Ok(_) => match prior {
                None => BundleOutcome::Installed,
                Some(installed) if installed == candidate => BundleOutcome::Kept,
                Some(_) => BundleOutcome::Updated,
            },
            Err(error) => BundleOutcome::Refused(error.to_string()),
        }
    }
}

/// Read and validate the bundle catalog.
fn read_catalog(bundle_dir: &Path) -> Result<Catalog, ConnectorError> {
    let path = bundle_dir.join(CATALOG_FILE_NAME);
    let json = std::fs::read_to_string(&path).map_err(|source| ConnectorError::CatalogIo {
        path: path.clone(),
        source,
    })?;
    let catalog: Catalog = serde_json::from_str(&json)
        .map_err(|error| ConnectorError::InvalidCatalog(format!("does not parse: {error}")))?;
    if catalog.version != CATALOG_VERSION {
        return Err(ConnectorError::InvalidCatalog(format!(
            "unsupported catalog version {} (expected {CATALOG_VERSION})",
            catalog.version
        )));
    }
    if catalog.connectors.is_empty() {
        return Err(ConnectorError::InvalidCatalog(
            "holds no connectors (the build fails closed on an empty registry)".to_string(),
        ));
    }
    Ok(catalog)
}
