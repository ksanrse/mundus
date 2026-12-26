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
//! are refused.
//!
//! Deliberately NOT in this slice: network/catalog fetching, write
//! operations in the SDK, asynchronous connector entry points, and remote
//! install over P2P (the node wires this runtime into its request loop and
//! management executor; see `mundus-node::connectors`).

mod error;
mod host;
mod install;
mod integrity;
mod manifest;
mod sdk;
mod vm;

pub use error::ConnectorError;
pub use host::HostOps;
pub use install::{ConnectorInstaller, InstalledConnector, LoadedConnector};
pub use integrity::{file_sha256, sha256_hex};
pub use manifest::{ConnectorManifest, MANIFEST_FILE_NAME};
pub use sdk::{dispatch_sdk_call, SDK_OPERATIONS, SDK_PRELUDE};
pub use vm::{ConnectorVm, VmLimits};
