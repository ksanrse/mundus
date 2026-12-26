//! Shared node configuration: the run-path parameters every host binary
//! passes to [`crate::runtime::run_config`]. The CLI surface that produces
//! them stays in the binary root (e.g. `mundus-server`'s `config.rs`).

use std::net::SocketAddr;
use std::path::PathBuf;

/// The only transport this build ships. Pairing codes, lock files and
/// health responses all report it; there is no transport flag.
pub const TRANSPORT: &str = "iroh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindChoice {
    /// Loopback until a paired peer (or a stored peer ticket) exists, then
    /// all interfaces — the same boot policy the Desktop Engine uses.
    Auto,
    /// Explicit loopback: single-machine use and tests never bind off-loopback.
    Loopback,
    /// Explicit all-interfaces bind.
    Lan,
}

#[derive(Clone, Debug)]
pub struct NodeConfig {
    pub data_dir: PathBuf,
    pub bind: BindChoice,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub control_addr: SocketAddr,
    pub test_ops: bool,
    pub log_level: String,
}
