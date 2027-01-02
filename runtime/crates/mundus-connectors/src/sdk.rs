//! The `mundus` SDK global exposed inside a connector VM.
//!
//! The SDK is an allowlist, not a RPC bridge: JS can reach only the
//! operations in [`SDK_OPERATIONS`], each mapped to one kernel operation
//! with an access kind, and every call is additionally checked against the
//! connector manifest's declared `permissions`. There is no path from JS
//! to an arbitrary kernel operation, and no filesystem/network/OS access.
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

use serde_json::Value;

use crate::host::HostOps;

/// The access kind of one allowlisted SDK operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkAccess {
    Read,
    Write,
}

/// The SDK allowlist: `(sdk operation, kernel operation, access)` triples.
///
/// The JS-facing name and the kernel operation name coincide today; the
/// table exists so the two can diverge deliberately later.
pub const SDK_OPERATIONS: &[(&str, &str, SdkAccess)] = &[
    ("objects.list", "objects.list", SdkAccess::Read),
    ("kv.get", "kv.get", SdkAccess::Read),
    ("kv.set", "kv.set", SdkAccess::Write),
    ("time.running", "time.running", SdkAccess::Read),
    ("objects.upsert", "objects.upsert", SdkAccess::Write),
    ("metrics.append", "metrics.append", SdkAccess::Write),
    ("metrics.query", "metrics.query", SdkAccess::Read),
    ("metrics.series", "metrics.series", SdkAccess::Read),
    ("metrics.catalog", "metrics.catalog", SdkAccess::Read),
    (
        "metrics.devices.list",
        "metrics.devices.list",
        SdkAccess::Read,
    ),
    (
        "metrics.devices.upsert",
        "metrics.devices.upsert",
        SdkAccess::Write,
    ),
    ("auth.info", "auth.info", SdkAccess::Read),
    ("http.post", "http.post", SdkAccess::Read),
];

/// The JS prelude that builds the `mundus` global over the raw dispatch
/// function, then removes the raw function from the global scope so
/// connector code cannot call it directly.
pub const SDK_PRELUDE: &str = r#"
globalThis.mundus = (() => {
  const dispatch = globalThis.__mundusDispatch;
  delete globalThis.__mundusDispatch;
  const call = (operation, params) =>
    JSON.parse(dispatch(operation, JSON.stringify(params ?? {})));
  return {
    objects: {
      list: (params) => call("objects.list", params),
      upsert: (object) => call("objects.upsert", object),
    },
    metrics: {
      append: (params) => call("metrics.append", params),
      query: (params) => call("metrics.query", params),
      series: (params) => call("metrics.series", params),
      catalog: () => call("metrics.catalog", {}),
      devices: {
        list: (params) => call("metrics.devices.list", params),
        upsert: (params) => call("metrics.devices.upsert", params),
      },
    },
    kv: {
      get: (key) => call("kv.get", { key }),
      set: (key, value) => call("kv.set", { key, value }),
    },
    auth: {
      info: () => call("auth.info", {}),
    },
    http: {
      post: (params) => call("http.post", params),
    },
    time: { running: (params) => call("time.running", params) },
  };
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
    let Some(&(_, kernel_operation, access)) = SDK_OPERATIONS
        .iter()
        .find(|(sdk_operation, _, _)| *sdk_operation == operation)
    else {
        return Err(format!(
            "operation {operation:?} is not in the connector SDK allowlist"
        ));
    };
    if !permissions.iter().any(|permission| permission == operation) {
        return Err(format!(
            "connector {connector_id:?} has not declared permission {operation:?}"
        ));
    }
    let params: Value = serde_json::from_str(params_json)
        .map_err(|error| format!("params for {operation:?} are not JSON: {error}"))?;
    let params = match params {
        Value::Null => Value::Object(serde_json::Map::new()),
        other => other,
    };
    let result = match access {
        SdkAccess::Read => host.call(kernel_operation, params),
        SdkAccess::Write => host.call_write(kernel_operation, params),
    }
    .map_err(|message| format!("host operation {kernel_operation:?} failed: {message}"))?;
    serde_json::to_string(&result)
        .map_err(|error| format!("host result for {kernel_operation:?} is not JSON: {error}"))
}
