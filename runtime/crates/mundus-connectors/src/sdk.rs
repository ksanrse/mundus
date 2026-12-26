//! The `mundus` SDK global exposed inside a connector VM.
//!
//! The SDK is an allowlist, not a RPC bridge: JS can reach only the
//! operations in [`SDK_OPERATIONS`], each mapped to one read-only kernel
//! operation, and every call is additionally checked against the
//! connector manifest's declared `permissions`. There is no path from JS
//! to an arbitrary kernel operation, and no filesystem/network/OS access.

use serde_json::Value;

use crate::host::HostOps;

/// The SDK allowlist: `(sdk operation, kernel operation)` pairs.
///
/// The JS-facing name and the kernel operation name coincide today; the
/// table exists so the two can diverge deliberately later.
pub const SDK_OPERATIONS: &[(&str, &str)] = &[
    ("objects.list", "objects.list"),
    ("kv.get", "kv.get"),
    ("time.running", "time.running"),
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
    objects: { list: (params) => call("objects.list", params) },
    kv: { get: (key) => call("kv.get", { key }) },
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
    let Some(&(_, kernel_operation)) = SDK_OPERATIONS
        .iter()
        .find(|(sdk_operation, _)| *sdk_operation == operation)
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
    let result = host
        .call(kernel_operation, params)
        .map_err(|message| format!("host operation {kernel_operation:?} failed: {message}"))?;
    serde_json::to_string(&result)
        .map_err(|error| format!("host result for {kernel_operation:?} is not JSON: {error}"))
}
