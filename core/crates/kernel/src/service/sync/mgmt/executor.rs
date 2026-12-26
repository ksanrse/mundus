//! Target-side execution bridge for management operations.
//!
//! The service layer wires [`mgmt_executor`] onto every `SyncSession` it
//! starts. When an admitted management request arrives, the session calls
//! the bridge with the wire operation id and its validated parameters; the
//! bridge maps them onto the existing kernel operation handlers — the same
//! `handle_request` dispatch the local operations use — and resolves to the
//! handler's output value, which the target passes through as the response
//! payload. No handler is rewritten: remote execution is the local dispatch
//! with remotely supplied (and re-validated) parameters.
//!
//! Two operations are special:
//! - `sync.start` restarts the target with its own stored start params (the
//!   same path a boot restore takes) — the origin cannot know them.
//! - `diag.*` operations compose several read-only handlers into one payload.

use super::*;
use crate::sync_session::mgmt::MgmtExecutorCallback;
use ::domain::sync_contracts::wire::{MgmtParamsWire, MgmtPolicySetWire};

/// Build the executor callback wired onto a session started by this service.
pub(crate) fn mgmt_executor(state: Arc<ServiceState>) -> MgmtExecutorCallback {
    Arc::new(move |operation: String, params: MgmtParamsWire| {
        let state = Arc::clone(&state);
        Box::pin(async move { execute_management_operation(&state, &operation, &params).await })
    })
}

async fn execute_management_operation(
    state: &Arc<ServiceState>,
    operation: &str,
    params: &MgmtParamsWire,
) -> Result<Value, String> {
    match operation {
        "sync.start" => restart_with_stored_params(state).await,
        "sync.stop" => handle_request(state, Request::StopSync).await,
        "sync.policy.get" => handle_request(state, Request::SyncPolicyGet).await,
        "sync.policy.set" => set_policy(state, params).await,
        "sync.peers" => handle_request(state, Request::GetConnectedPeers).await,
        "sync.pair.decline" => {
            let device_id = required_device_id(params)?;
            handle_request(state, Request::DeclinePairing { device_id }).await
        }
        "devices.disable" => {
            let device_id = required_device_id(params)?;
            let target_device_id =
                ::domain::device_registry::DeviceId::parse(device_id).map_err(|e| e.to_string())?;
            handle_request(state, Request::DeviceRegistryDisable { target_device_id }).await
        }
        "diag.summary" => diag_summary(state, params).await,
        "diag.storage" => handle_request(state, Request::StorageBreakdown).await,
        "diag.conflicts" => diag_conflicts(state, params).await,
        "connectors.run" => run_connector(state, params).await,
        "connectors.import.begin" => import_begin(state, params).await,
        "connectors.import.chunk" => import_chunk(state, params).await,
        "connectors.import.finish" => import_finish(state, params).await,
        "connectors.import.cancel" => import_cancel(state, params).await,
        "connectors.import.status" => import_status(state, params).await,
        other => Err(format!("operation '{other}' has no kernel handler binding")),
    }
}

/// The host-wired connector runtime, or the refusal when none is wired.
fn wired_connectors(
    state: &Arc<ServiceState>,
) -> Result<Arc<dyn crate::service::ConnectorRuntimeHost>, String> {
    let runtime = {
        state
            .connectors
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    };
    runtime.ok_or_else(|| "connector runtime is not wired on this node".to_string())
}

/// Extract a required string parameter (the matrix already enforced
/// presence; this is the executor's own clear error).
fn required_param(value: Option<String>, name: &str) -> Result<String, String> {
    value.ok_or_else(|| format!("{name} is required"))
}

/// `connectors.run`: delegate to the host-wired connector runtime — the
/// kernel stays free of the JS runtime (see `service::connector_runtime`).
/// The runtime resolves the package from this node's own local install
/// dir, re-verifies its integrity, checks the version match and relays the
/// optional data input verbatim to the entry's `main(input)`; a node with
/// no runtime wired refuses the operation.
async fn run_connector(
    state: &Arc<ServiceState>,
    params: &MgmtParamsWire,
) -> Result<Value, String> {
    let runtime = wired_connectors(state)?;
    runtime
        .run(
            required_param(params.connector_id.clone(), "connector_id")?,
            required_param(params.connector_version.clone(), "connector_version")?,
            params.input.clone(),
        )
        .await
}

/// `connectors.import.begin`: open a streaming import session on this
/// (target) node — run-by-id-and-version of an already-installed package
/// plus a file-name label and the declared total size. Data only.
async fn import_begin(state: &Arc<ServiceState>, params: &MgmtParamsWire) -> Result<Value, String> {
    let runtime = wired_connectors(state)?;
    runtime
        .import_begin(
            required_param(params.connector_id.clone(), "connector_id")?,
            required_param(params.connector_version.clone(), "connector_version")?,
            required_param(params.file_name.clone(), "file_name")?,
            params
                .total_bytes
                .ok_or_else(|| "total_bytes is required".to_string())?,
        )
        .await
}

/// `connectors.import.chunk`: apply one data window to the session
/// (idempotent per seq).
async fn import_chunk(state: &Arc<ServiceState>, params: &MgmtParamsWire) -> Result<Value, String> {
    let runtime = wired_connectors(state)?;
    runtime
        .import_chunk(
            required_param(params.import_id.clone(), "import_id")?,
            params.seq.ok_or_else(|| "seq is required".to_string())?,
            required_param(params.text.clone(), "text")?,
        )
        .await
}

/// `connectors.import.finish`: the final done:true window call; answers
/// the entry's own result.
async fn import_finish(
    state: &Arc<ServiceState>,
    params: &MgmtParamsWire,
) -> Result<Value, String> {
    let runtime = wired_connectors(state)?;
    runtime
        .import_finish(required_param(params.import_id.clone(), "import_id")?)
        .await
}

/// `connectors.import.cancel`: abort the session and clean the spool.
async fn import_cancel(
    state: &Arc<ServiceState>,
    params: &MgmtParamsWire,
) -> Result<Value, String> {
    let runtime = wired_connectors(state)?;
    runtime
        .import_cancel(required_param(params.import_id.clone(), "import_id")?)
        .await
}

/// `connectors.import.status`: `{state, receivedBytes, nextSeq}` for
/// resume-after-reconnect.
async fn import_status(
    state: &Arc<ServiceState>,
    params: &MgmtParamsWire,
) -> Result<Value, String> {
    let runtime = wired_connectors(state)?;
    runtime
        .import_status(required_param(params.import_id.clone(), "import_id")?)
        .await
}

fn required_device_id(params: &MgmtParamsWire) -> Result<String, String> {
    params
        .device_id
        .clone()
        .ok_or_else(|| "device_id is required".to_string())
}

/// Remote `sync.start`: restart with the target's own stored start params —
/// the same derivation a boot restore uses. A target whose sync is not
/// running has no stored params to restart from.
async fn restart_with_stored_params(state: &Arc<ServiceState>) -> Result<Value, String> {
    let params = {
        let guard = state.sync.lock().await;
        guard.as_ref().map(|runtime| runtime.start_params.clone())
    };
    let Some(params) = params else {
        return Err("sync is not running; no stored start params to restart from".to_string());
    };
    handle_start_sync_with_params(state, params).await
}

/// Remote `sync.policy.set`: the wire policy mirrors the local operation's
/// inputs, so the wrapped handler validates them exactly like a local write
/// (rule count bound, filter parsing, expected revision).
async fn set_policy(state: &Arc<ServiceState>, params: &MgmtParamsWire) -> Result<Value, String> {
    let MgmtPolicySetWire {
        profile_id,
        name,
        active,
        expected_revision,
        rules,
    } = params
        .policy
        .as_ref()
        .ok_or_else(|| "policy is required".to_string())?;
    let rules = rules
        .iter()
        .map(|rule| SyncPolicyRuleInput {
            resource_kind: rule.resource_kind.clone(),
            resource_id: rule.resource_id.clone(),
            mode: rule.mode,
            filter: rule.filter.clone(),
        })
        .collect();
    handle_request(
        state,
        Request::SyncPolicySet {
            profile_id: profile_id.clone(),
            name: name.clone(),
            active: *active,
            expected_revision: *expected_revision,
            rules,
        },
    )
    .await
}

/// `diag.summary`: composite of the read-only `usage.summary` and
/// `time.running` handlers.
async fn diag_summary(state: &Arc<ServiceState>, params: &MgmtParamsWire) -> Result<Value, String> {
    let usage_summary = handle_request(
        state,
        Request::UsageSummary {
            bindings: params.bindings.clone().unwrap_or_default(),
            range_start: params.range_start.clone(),
            range_end: params.range_end.clone(),
        },
    )
    .await?;
    let running_time =
        handle_request(state, Request::ListRunningTimeEntries { source: None }).await?;
    Ok(json!({
        "usage_summary": usage_summary,
        "running_time": running_time,
    }))
}

/// `diag.conflicts`: the read-only `objects.conflicts` handler for one unit,
/// or for every merge unit when the request names none.
async fn diag_conflicts(
    state: &Arc<ServiceState>,
    params: &MgmtParamsWire,
) -> Result<Value, String> {
    let object_id = params
        .object_id
        .clone()
        .ok_or_else(|| "object_id is required".to_string())?;
    let units: Vec<::domain::task_merge::TaskMergeUnit> = match params.unit {
        Some(unit) => vec![unit],
        None => ::domain::task_merge::TaskMergeUnit::ALL.to_vec(),
    };
    let mut conflicts = serde_json::Map::new();
    for unit in units {
        let value = handle_request(
            state,
            Request::TaskMergeConflicts {
                object_id: object_id.clone(),
                unit,
            },
        )
        .await?;
        let key = serde_json::to_value(unit)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("{unit:?}"));
        conflicts.insert(key, value);
    }
    Ok(json!({
        "object_id": object_id,
        "conflicts": Value::Object(conflicts),
    }))
}
