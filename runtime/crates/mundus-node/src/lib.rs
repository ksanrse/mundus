//! Mundus Node — the shared Mundus Core node implementation.
//!
//! One server implementation linked by every Mundus Core host binary: the
//! in-process [`host`] over `kernel::service::MundusCoreService`, device
//! identity ([`device`]), sync startup ([`sync`]), the on-disk state files
//! ([`lock`]), the loopback HTTP control plane ([`control`], [`routes`],
//! [`node_ops`]), the connector runtime routes ([`connectors`]), the
//! pairing-state pump ([`pump`]) and the node lifecycle
//! ([`runtime::run_config`]).
//!
//! Binary roots compose a [`profile::NodeProfile`] and delegate the run path
//! here; `mundus-server` keeps only its CLI surface (argument parsing and the
//! `status` / `stop` / `pair` client subcommands). Behavior contract: the
//! `mundus-server` binary stays byte-identical from the outside — same state
//! file names, same wire shapes, same exit codes.

pub mod config;
pub mod connector_writes;
pub mod connectors;
pub mod connectors_bundle;
pub mod control;
pub mod device;
pub mod dirs;
pub mod errors;
pub mod guard;
pub mod host;
pub mod huawei_auth;
pub mod huawei_http;
pub mod huawei_objects;
pub mod huawei_parse;
pub mod huawei_sleep;
pub mod lock;
pub mod logging;
pub mod node_ops;
pub mod profile;
pub mod pump;
pub mod remote_connector_run;
pub mod routes;
pub mod runtime;
pub mod shutdown;
pub mod sync;
pub mod test_ops;
