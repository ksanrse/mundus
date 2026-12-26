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
//! of an already-installed package, with an optional DATA input relayed
//! verbatim to the entry's `main(input)`. No code bytes, paths or install
//! requests ever cross this trait — remote install is a local-only,
//! human-approved act on each node in this slice. The input is validated
//! against the wire contract (shape + 1 MiB text limit) before it reaches
//! the host; the host re-checks it as defense in depth.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

/// The connector runtime a host wires into [`crate::service::MundusCoreService`]
/// so admitted `connectors.run` management requests can execute on this node.
pub trait ConnectorRuntimeHost: Send + Sync {
    /// Run the connector `id` installed on this node at exactly `version`.
    ///
    /// `input` is the optional data payload `{fileName, text}` relayed
    /// verbatim to the entry's `main(input)` — `None` means no input, so
    /// `main` receives `undefined` and the run is an activation /
    /// availability check, never an import. Data text only: no code bytes
    /// or filesystem paths cross the seam.
    ///
    /// The implementation refuses (as `Err`) when the id is not installed,
    /// the installed version differs from `version`, the installed package
    /// fails its integrity re-check, the input is malformed or over the
    /// size limit, a manifest permission the entry exercises is undeclared,
    /// or the run itself fails. The error string is the refusal detail the
    /// target passes back to the origin next to the stable `target_error`
    /// code.
    fn run(
        &self,
        id: String,
        version: String,
        input: Option<Value>,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
}
