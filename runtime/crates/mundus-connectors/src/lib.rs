#![cfg_attr(test, allow(clippy::unwrap_used))]

//! Mundus Connectors — the connector runtime inside the Mundus node
//! (vertical slice).
//!
//! A connector is a small JavaScript program that runs inside the node in
//! its own isolated QuickJS VM ([`ConnectorVm`]): per-VM memory limit,
//! execution-timeout interrupt handler, no broad stdlib globals, and no
//! shared state between VMs. The only way JS reaches the Engine is the
//! `mundus` SDK global ([`sdk`]), an allowlist of read-only kernel
//! operations permission-checked against the connector's manifest.
//!
//! Connectors are installed from a local directory through
//! [`ConnectorInstaller`]: a `connector.json` manifest plus a sha256
//! integrity check of the entry file before first run; tampered packages
//! are refused. Repeat imports of the same version are no-ops and newer
//! versions update in place ([`ConnectorInstaller::install_or_existing`]).
//!
//! Shipments carry the official packages as a bundle (`catalog.json` +
//! `dist/<id>/`); [`ConnectorInstaller::preinstall_bundled`] verifies the
//! bundle against the catalog digests and each `entrySha256` at node
//! bring-up and pre-installs what passes — idempotent, fail-closed per
//! package, and never downgrading a newer manual install.
//!
//! The node wiring — the loopback control routes, the [`HostOps`]
//! implementation over the in-process Mundus Core host, and the host-side
//! seam behind the kernel's remote `connectors.run` management operation —
//! lives in `mundus-node` (`src/connectors.rs`), which depends on this crate.
//!
//! Deliberately NOT in this crate: network/catalog fetching, write
//! operations in the SDK, asynchronous connector entry points, and remote
//! install over P2P (installing stays a local, human-approved act on each
//! node).

mod bundle;
mod bundle_verify;
mod error;
mod host;
mod install;
mod integrity;
mod manifest;
mod sdk;
mod vm;

pub use bundle::{BundleOutcome, BundlePackageReport, BundleReport, CATALOG_FILE_NAME};
pub use error::ConnectorError;
pub use host::HostOps;
pub use install::{ConnectorInstaller, InstalledConnector, LoadedConnector};
pub use integrity::{file_sha256, integrity_digest, sha256_hex};
pub use manifest::{ConnectorManifest, MANIFEST_FILE_NAME};
pub use sdk::{dispatch_sdk_call, SdkAccess, SDK_OPERATIONS, SDK_PRELUDE};
pub use vm::{ConnectorVm, SdkOptions, VmLimits};
