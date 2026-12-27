//! Bring-up pre-install of the bundled official connector packages.
//!
//! Every shipment stages the official packages under
//! `<bundle>/connectors-bundle/` (`catalog.json` + `dist/<id>/`, the
//! layout `scripts/build-connectors.mjs` emits and the packagers stage
//! verbatim). Resolution at bring-up, in fixed priority order:
//!
//! 1. the [`BUNDLE_ENV_VAR`] environment variable overrides the bundle
//!    root (the Linux user unit and the Windows server task action pin
//!    it; an explicitly pinned directory that fails verification is
//!    logged loudly — explicit configuration wins);
//! 2. `<exe_dir>/connectors-bundle`;
//! 3. `<exe_dir>/../connectors-bundle` — the Windows desktop NSIS
//!    payload places the bundle at `resources/connectors-bundle` next
//!    to `resources/engine/` and `resources/cli/`, so the engine and
//!    CLI binaries resolve it one directory up;
//! 4. `<exe_dir>/../Resources/connectors-bundle` — the macOS desktop
//!    .app stages the bundle at `Contents/Resources/connectors-bundle`
//!    next to `Contents/MacOS/`, so the binaries inside the app resolve
//!    it through the `Resources` sibling directory.
//!
//! A dev run with no bundle anywhere skips silently. A found bundle is
//! verified against its catalog digests and each `connector.json`
//! `entrySha256` before anything is installed, exactly like the local
//! install path; tampered packages are refused fail-closed and logged
//! at error level. The node still starts when a bundle refuses —
//! availability beats a broken shipment, and every refusal is visible
//! in the log. Pre-install is idempotent: a repeat bring-up is a no-op,
//! a newer bundled version updates, an older one never downgrades a
//! newer manual install.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use mundus_connectors::{BundleOutcome, BundleReport, ConnectorInstaller, CATALOG_FILE_NAME};

/// The env var that overrides the bundle root.
pub const BUNDLE_ENV_VAR: &str = "MUNDUS_CONNECTORS_BUNDLE_DIR";

/// The bundle directory name inside a shipment.
pub const BUNDLE_DIR_NAME: &str = "connectors-bundle";

/// Resolve the bundle directory in the fixed priority order (env
/// override, `<exe_dir>/connectors-bundle`, the exe dir's parent — the
/// NSIS `resources/` layout — then the parent's `Resources/`, the macOS
/// .app layout). `None` when no bundle is configured or found (dev runs
/// skip silently).
pub fn resolve_bundle_dir(env_override: Option<&OsStr>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = env_override.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let exe_dir = exe_dir?;
    let mut candidates = vec![exe_dir.join(BUNDLE_DIR_NAME)];
    if let Some(parent) = exe_dir.parent() {
        candidates.push(parent.join(BUNDLE_DIR_NAME));
        candidates.push(parent.join("Resources").join(BUNDLE_DIR_NAME));
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.join(CATALOG_FILE_NAME).is_file())
}

/// Pre-install the bundled official packages at node bring-up.
///
/// Resolves the bundle dir, verifies it against its catalog digests and
/// pre-installs every package that passes. Returns the report when a
/// bundle was found and its catalog parsed; refusals (per package or
/// catalog-level) are logged at error level — the node still starts.
pub fn preinstall_at_bringup(
    data_dir: &Path,
    env_override: Option<&OsStr>,
    exe_dir: Option<&Path>,
) -> Option<BundleReport> {
    let Some(bundle_dir) = resolve_bundle_dir(env_override, exe_dir) else {
        tracing::debug!("no connectors bundle found; skipping bring-up pre-install");
        return None;
    };
    let installer = ConnectorInstaller::new(data_dir);
    match installer.preinstall_bundled(&bundle_dir) {
        Ok(report) => {
            for package in &report.packages {
                match &package.outcome {
                    BundleOutcome::Refused(reason) => tracing::error!(
                        connector = %package.id,
                        version = %package.version,
                        %reason,
                        "bundled connector package refused at bring-up"
                    ),
                    outcome => tracing::info!(
                        connector = %package.id,
                        version = %package.version,
                        ?outcome,
                        "bundled connector package processed at bring-up"
                    ),
                }
            }
            Some(report)
        }
        Err(error) => {
            tracing::error!(
                %error,
                bundle = %bundle_dir.display(),
                "connectors bundle refused at bring-up"
            );
            None
        }
    }
}

#[cfg(test)]
#[path = "connectors_bundle_tests.rs"]
mod tests;
