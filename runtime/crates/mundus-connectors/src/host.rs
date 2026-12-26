//! The in-process host seam the connector SDK calls through.
//!
//! The trait lives in this crate so the node can implement it over its own
//! in-process Mundus Core host without this crate depending on the node
//! (which would cycle once the node hosts the connector runtime).

use serde_json::Value;

/// Engine/kernel operations the connector SDK may call.
///
/// `operation` is always a kernel operation name from the SDK allowlist
/// ([`crate::SDK_OPERATIONS`]) — never an arbitrary string from JS.
pub trait HostOps: Send + Sync {
    /// Execute one allowlisted READ operation with its JSON parameter object.
    ///
    /// The error string is the host's own message; the SDK surfaces it to
    /// the connector as a JS exception.
    fn call(&self, operation: &str, params: Value) -> Result<Value, String>;

    /// Execute one allowlisted WRITE operation with its JSON parameter
    /// object.
    ///
    /// The default refuses: hosts opt into writes deliberately, and the
    /// implementing host must validate the payload against the domain type
    /// schema before dispatch — a validating host with limited rights,
    /// never a raw passthrough.
    fn call_write(&self, operation: &str, _params: Value) -> Result<Value, String> {
        Err(format!("host refuses write operation {operation:?}"))
    }

    /// Stage import records into the host's import-stage spool
    /// (`mundus.import.stage`, streaming-import sessions only).
    ///
    /// The default refuses: hosts opt into staging deliberately, and only
    /// the persisted VM of a streaming-import session has a stage spool.
    /// The payload is deliberately NOT domain-validated here — records are
    /// validated against the domain schema at publish time, when the host
    /// builds the write envelopes for the atomic batch.
    fn call_import_stage(&self, operation: &str, _params: Value) -> Result<Value, String> {
        Err(format!(
            "host refuses import staging operation {operation:?}"
        ))
    }
}
