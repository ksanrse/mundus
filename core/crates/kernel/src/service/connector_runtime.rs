//! The host-provided connector execution seam.
//!
//! The kernel's management executor answers remote `connectors.run`
//! requests by delegating to a runtime the HOST wires in — the kernel
//! itself stays free of the JavaScript runtime (a `kernel ->
//! mundus-connectors` dependency would invert the workspace layering and
//! risk a cycle through the node crates). The host implementation
//! (in `mundus-node`, over `mundus-connectors`) resolves the connector
//! from the target's own local install dir, re-verifies its integrity,
//! checks the requested version against the installed manifest and runs
//! it in an isolated VM.
//!
//! The seam is deliberately narrow: one operation, run-by-id-and-version
//! of an already-installed package. No code bytes, paths or install
//! requests ever cross this trait — remote install is a local-only,
//! human-approved act on each node in this slice.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

/// The connector runtime a host wires into [`crate::service::MundusCoreService`]
/// so admitted `connectors.run` management requests can execute on this node.
pub trait ConnectorRuntimeHost: Send + Sync {
    /// Run the connector `id` installed on this node at exactly `version`.
    ///
    /// The implementation refuses (as `Err`) when the id is not installed,
    /// the installed version differs from `version`, the installed package
    /// fails its integrity re-check, or the run itself fails. The error
    /// string is the refusal detail the target passes back to the origin
    /// next to the stable `target_error` code.
    fn run(
        &self,
        id: String,
        version: String,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
}
