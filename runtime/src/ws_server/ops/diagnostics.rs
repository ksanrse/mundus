use super::*;
#[allow(clippy::too_many_arguments)]
pub(in crate::ws_server) async fn build_diagnostics_snapshot(
    mundus_core_host: &Arc<MundusCoreHost>,
    rpc_diagnostics: &SharedRpcDiagnostics,
    file_index: &Arc<FileIndex>,
    usage_diagnostics: &Arc<UsageTrackerDiagnosticsState>,
    app_index: &Arc<AppIndex>,
    protocol_usage: &Arc<ProtocolUsageStore>,
    correlation_id: &str,
    data_dir: &std::path::Path,
) -> serde_json::Value {
    let app_index_snapshot = app_index.diagnostics_snapshot().await;
    let app_index_background_worker = app_index_snapshot.background_worker.clone();
    serde_json::json!({
        "rpc": rpc_diagnostics.snapshot(),
        "file_index": file_index.diagnostics_snapshot(),
        "usage_tracker": usage_diagnostics.snapshot(),
        "app_index": app_index_snapshot,
          "protocol_usage": protocol_usage.snapshot(),
        "correlation_id": correlation_id,
        "kernel": {
            "mode": "in-process",
            "panics_recovered": mundus_core_host.panic_count(),
        },
        "engine_supervisor": crate::engine_supervisor::diagnostics_snapshot(data_dir),
        "background_workers": {
            "app_index": app_index_background_worker,
            "backup.create": crate::db_backup::diagnostics_snapshot(),
        },
    })
}

pub(in crate::ws_server) fn observe_rpc_payload(
    rpc_diagnostics: &SharedRpcDiagnostics,
    operation: &str,
    started: std::time::Instant,
    payload: &str,
) {
    rpc_diagnostics.observe_response(operation, started.elapsed(), payload.len());
}
