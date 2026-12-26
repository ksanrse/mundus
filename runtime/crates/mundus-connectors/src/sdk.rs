//! The `mundus` SDK global exposed inside a connector VM.
//!
//! The SDK is an allowlist, not a RPC bridge: JS can reach only the
//! operations in [`SDK_OPERATIONS`], each mapped to one host operation with
//! an access kind, and every call is additionally checked against the
//! connector manifest's declared `permissions`. There is no path from JS to
//! an arbitrary kernel operation, and no filesystem/network/OS access.
//!
//! Write operations go through [`HostOps::call_write`]: the host validates
//! the payload against the domain type schema before dispatch — a
//! validating host with limited rights, never a raw passthrough. The
//! connector-facing write shape (documented for package authors):
//!
//! ```js
//! mundus.objects.upsert({
//!   id: "workout-1",            // required, non-empty string
//!   typeId: "core.workout",     // required; the host allowlist in this slice
//!   title: "Morning run",       // optional; defaults to props.activity
//!   props: { activity, startedAt, durationSec, source, sourceId, ... },
//!   content: { ... },           // optional, default {}
//! })
//! ```
//!
//! The host owns the write envelope (type version, createdAt/updatedAt) and
//! validates `props` against the domain schema — `core.workout` requires
//! `activity`, `startedAt`, `durationSec`, `source`, `sourceId`.
//!
//! Import staging (`mundus.import.stage`) is a host-side op, not a kernel
//! write: it appends per-row records `{seq, identityKey, payload}` to the
//! import session's stage spool and is gated by the SAME manifest permission
//! as `objects.upsert`. It is exposed in the JS prelude ONLY in
//! import-session VMs ([`crate::SdkOptions::expose_import_stage`]); one-shot
//! runs leave `mundus.import` undefined so entries fall back to the legacy
//! direct `mundus.objects.upsert`. Records are domain-validated at publish
//! time, never at stage time.

use serde_json::Value;

use crate::host::HostOps;

/// The access kind of one allowlisted SDK operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkAccess {
    Read,
    Write,
    /// Host-side import staging: appends records to the import session's
    /// stage spool. Not a kernel write and not domain-validated at stage
    /// time — validation happens when the host publishes the batch.
    ImportStage,
}

/// The SDK allowlist: `(sdk operation, host operation, access, required
/// manifest permission)` tuples.
///
/// The JS-facing name and the host operation name coincide today; the table
/// exists so the two can diverge deliberately later. `import.stage` is
/// gated by the same manifest permission as `objects.upsert`: a connector
/// allowed to write workouts may stage import rows for the atomic publish
/// at finish.
pub const SDK_OPERATIONS: &[(&str, &str, SdkAccess, &str)] = &[
    (
        "objects.list",
        "objects.list",
        SdkAccess::Read,
        "objects.list",
    ),
    ("kv.get", "kv.get", SdkAccess::Read, "kv.get"),
    (
        "time.running",
        "time.running",
        SdkAccess::Read,
        "time.running",
    ),
    (
        "objects.upsert",
        "objects.upsert",
        SdkAccess::Write,
        "objects.upsert",
    ),
    (
        "import.stage",
        "import.stage",
        SdkAccess::ImportStage,
        "objects.upsert",
    ),
];

/// The JS prelude that builds the `mundus` global over the raw dispatch
/// function, then removes the raw function from the global scope so
/// connector code cannot call it directly.
///
/// `mundus.import.stage` is added only when the host set
/// `__mundusExposeImportStage` before evaluating this prelude
/// (import-session VMs); the flag is consumed and deleted here, so one-shot
/// runs never see `mundus.import` at all.
pub const SDK_PRELUDE: &str = r#"
globalThis.mundus = (() => {
  const dispatch = globalThis.__mundusDispatch;
  delete globalThis.__mundusDispatch;
  const call = (operation, params) =>
    JSON.parse(dispatch(operation, JSON.stringify(params ?? {})));
  const api = {
    objects: {
      list: (params) => call("objects.list", params),
      upsert: (object) => call("objects.upsert", object),
    },
    kv: { get: (key) => call("kv.get", { key }) },
    time: { running: (params) => call("time.running", params) },
  };
  if (globalThis.__mundusExposeImportStage === true) {
    delete globalThis.__mundusExposeImportStage;
    api.import = { stage: (payload) => call("import.stage", payload) };
  }
  return api;
})();
"#;

/// One SDK call, permission-checked and allowlist-checked, dispatched to
/// the host. `params_json` is the JSON-encoded parameter object from JS;
/// the result is JSON-encoded for the JS side to parse.
///
/// Errors are strings on purpose: the VM turns them into JS exceptions.
pub fn dispatch_sdk_call(
    host: &dyn HostOps,
    connector_id: &str,
    permissions: &[String],
    operation: &str,
    params_json: &str,
) -> Result<String, String> {
    let Some(&(_, host_operation, access, required_permission)) = SDK_OPERATIONS
        .iter()
        .find(|(sdk_operation, ..)| *sdk_operation == operation)
    else {
        return Err(format!(
            "operation {operation:?} is not in the connector SDK allowlist"
        ));
    };
    if !permissions
        .iter()
        .any(|permission| permission == required_permission)
    {
        return Err(format!(
            "connector {connector_id:?} has not declared permission {required_permission:?}"
        ));
    }
    let params: Value = serde_json::from_str(params_json)
        .map_err(|error| format!("params for {operation:?} are not JSON: {error}"))?;
    let params = match params {
        Value::Null => Value::Object(serde_json::Map::new()),
        other => other,
    };
    let result = match access {
        SdkAccess::Read => host.call(host_operation, params),
        SdkAccess::Write => host.call_write(host_operation, params),
        SdkAccess::ImportStage => host.call_import_stage(host_operation, params),
    }
    .map_err(|message| format!("host operation {host_operation:?} failed: {message}"))?;
    serde_json::to_string(&result)
        .map_err(|error| format!("host result for {host_operation:?} is not JSON: {error}"))
}
