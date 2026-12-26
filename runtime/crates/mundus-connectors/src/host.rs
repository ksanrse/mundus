//! The in-process host seam the connector SDK calls through.
//!
//! The trait lives in this crate so the node can implement it over its own
//! in-process Mundus Core host without this crate depending on the node
//! (which would cycle once the node hosts the connector runtime).

use serde_json::Value;

/// Read-only Engine/kernel operations the connector SDK may call.
///
/// `operation` is always a kernel operation name from the SDK allowlist
/// ([`crate::SDK_OPERATIONS`]) — never an arbitrary string from JS.
pub trait HostOps: Send + Sync {
    /// Execute one allowlisted operation with its JSON parameter object.
    ///
    /// The error string is the host's own message; the SDK surfaces it to
    /// the connector as a JS exception.
    fn call(&self, operation: &str, params: Value) -> Result<Value, String>;
}
