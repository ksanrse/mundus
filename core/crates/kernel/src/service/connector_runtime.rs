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
//! The seam is deliberately narrow: run-by-id-and-version of an
//! already-installed package, with an optional DATA input relayed verbatim
//! to the entry's `main(input)`, plus the streaming-import family
//! (`connectors.import.*`, contract v3) that feeds one persisted VM per
//! import session with data windows. No code bytes, paths or install
//! requests ever cross this trait — remote install is a local-only,
//! human-approved act on each node in this slice. All inputs are validated
//! against the wire contract before they reach the host; the host
//! re-checks them as defense in depth.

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

    /// `connectors.import.begin`: open a streaming import session for the
    /// connector `id` installed on this node at exactly `version`.
    ///
    /// `file_name` is a label (never a path) and `total_bytes` the declared
    /// size, capped at the target's disk spool cap. The implementation
    /// resolves the package from this node's own install dir, re-verifies
    /// its integrity, requires the exact version match, arms the manifest
    /// permission gate pre-host (exactly like [`ConnectorRuntimeHost::run`])
    /// and answers `{importId, windowBytes}`. The default refuses —
    /// fail-closed for hosts without streaming-import support.
    fn import_begin(
        &self,
        id: String,
        version: String,
        file_name: String,
        total_bytes: u64,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let _ = (id, version, file_name, total_bytes);
        Box::pin(async { Err(IMPORT_UNSUPPORTED.to_string()) })
    }

    /// `connectors.import.chunk`: apply one data window `{seq, text}` to
    /// the session. Acks are idempotent per seq — re-sending an applied
    /// seq is a no-op; a seq ahead of the session's next expected seq is
    /// refused (the manager re-sends from `import.status`'s `nextSeq`).
    /// Answers `{ack, receivedBytes}`. The default refuses (fail-closed).
    fn import_chunk(
        &self,
        import_id: String,
        seq: u64,
        text: String,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let _ = (import_id, seq, text);
        Box::pin(async { Err(IMPORT_UNSUPPORTED.to_string()) })
    }

    /// `connectors.import.finish`: make the final `done:true` window call
    /// and answer the entry's own result. The temp spool is cleaned and
    /// the session VM dropped. The default refuses (fail-closed).
    fn import_finish(
        &self,
        import_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let _ = import_id;
        Box::pin(async { Err(IMPORT_UNSUPPORTED.to_string()) })
    }

    /// `connectors.import.cancel`: abort the session, drop its VM and
    /// delete the temp spool; answers `{cancelled: true}`. The default
    /// refuses (fail-closed).
    fn import_cancel(
        &self,
        import_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let _ = import_id;
        Box::pin(async { Err(IMPORT_UNSUPPORTED.to_string()) })
    }

    /// `connectors.import.status`: answer `{state, receivedBytes, nextSeq}`
    /// so a manager can resume after a disconnect from `nextSeq` (idempotent
    /// acks make the re-send safe). The default refuses (fail-closed).
    fn import_status(
        &self,
        import_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send>> {
        let _ = import_id;
        Box::pin(async { Err(IMPORT_UNSUPPORTED.to_string()) })
    }
}

/// The refusal detail every default import method answers with.
const IMPORT_UNSUPPORTED: &str = "streaming import is not supported on this node";
