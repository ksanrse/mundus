use super::*;

#[allow(
    clippy::too_many_arguments,
    reason = "dispatch wiring shares the server's host handles"
)]
pub(super) async fn dispatch_standard(
    request: crate::engine_dispatch::DispatchRequest,
    mundus_core_host: Arc<MundusCoreHost>,
    command_bus: Arc<CommandBus>,
    app_index: Arc<AppIndex>,
    file_index: Arc<FileIndex>,
    usage_diagnostics: Arc<UsageTrackerDiagnosticsState>,
    rpc_diagnostics: SharedRpcDiagnostics,
    protocol_usage: Arc<ProtocolUsageStore>,
    manager_state: ManagerState,
    correlation_id: Arc<String>,
    client_id: ClientId,
) -> LocalResponse {
    let operation = request.operation.as_str().to_owned();
    let params = request.params;
    let client = request.client;
    let connection_id = client_id;
    let response = if operation == "diagnostics.snapshot" {
        LocalResponse::ok(
            build_diagnostics_snapshot(
                &mundus_core_host,
                &rpc_diagnostics,
                &file_index,
                &usage_diagnostics,
                &app_index,
                &protocol_usage,
                &correlation_id,
                manager_state.data_dir(),
            )
            .await,
        )
    } else if crate::appearance::is_appearance_operation(&operation) {
        let appearance = manager_state.appearance();
        let result = match operation.as_str() {
            "appearance.get" => appearance.get(&params, &client).await,
            "appearance.set" => appearance.set(&params, &client).await,
            other => {
                return LocalResponse::err(format!("unknown appearance operation {other}"));
            }
        };
        result
            .map(LocalResponse::ok)
            .unwrap_or_else(LocalResponse::err)
    } else if crate::hosts::is_hosts_operation(&operation) {
        crate::hosts::sync(&params)
            .map(LocalResponse::ok)
            .unwrap_or_else(LocalResponse::err)
    } else if let Some(rest) = operation.strip_prefix("updater.") {
        let result =
            crate::updater::handle_updater_op(rest, params, &manager_state.updater()).await;
        LocalResponse {
            ok: result.ok,
            data: result.data,
            error: result.error,
        }
    } else if let Some(rest) = operation.strip_prefix("app_index.") {
        handle_app_index_op(rest, params, &app_index).await
    } else if let Some(rest) = operation.strip_prefix("file_index.") {
        handle_file_index_op(rest, params, &file_index).await
    } else if let Some(rest) = operation.strip_prefix("system.") {
        handle_system_op(rest, params, &client).await
    } else if let Some(rest) = operation.strip_prefix("commands.") {
        handle_command_op(rest, params, &command_bus, connection_id).await
    } else if matches!(
        operation.as_str(),
        "engine.settings.get"
            | "engine.settings.set"
            | "engine.autostart.get"
            | "engine.autostart.set"
    ) {
        match operation.as_str() {
            "engine.settings.get" => manager_state
                .settings()
                .map(LocalResponse::ok)
                .unwrap_or_else(LocalResponse::err),
            "engine.settings.set" => manager_state
                .set_settings_patch(
                    params
                        .get("usage_tracker_enabled")
                        .and_then(Value::as_bool)
                        .or_else(|| {
                            params
                                .pointer("/usage_tracker/enabled")
                                .and_then(Value::as_bool)
                        }),
                    params.get("auto_crash_report").and_then(Value::as_bool),
                    params.get("update_channel").and_then(Value::as_str),
                    params
                        .get("backup_retention_count")
                        .and_then(Value::as_u64)
                        .and_then(|value| usize::try_from(value).ok()),
                )
                .map(LocalResponse::ok)
                .unwrap_or_else(LocalResponse::err),
            "engine.autostart.get" => LocalResponse::ok(manager_state.autostart()),
            "engine.autostart.set" => manager_state
                .set_autostart(
                    params
                        .get("enabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )
                .map(LocalResponse::ok)
                .unwrap_or_else(LocalResponse::err),
            other => LocalResponse::err(format!("unknown engine operation {other}")),
        }
    } else if operation == "connectors.auth.set" {
        crate::connectors_auth::set(manager_state.data_dir(), &params)
            .map(LocalResponse::ok)
            .unwrap_or_else(LocalResponse::err)
    } else if operation == "connectors.auth.check" {
        match crate::connectors_auth::check(&params).await {
            Ok(answer) => LocalResponse::ok(answer),
            Err(error) => LocalResponse::err(error),
        }
    } else if operation == "connectors.auth.status" {
        crate::connectors_auth::status(manager_state.data_dir())
            .map(LocalResponse::ok)
            .unwrap_or_else(LocalResponse::err)
    } else if operation == "connectors.auth.oauth.begin" {
        match crate::connectors_auth::oauth_begin(manager_state.data_dir(), &params).await {
            Ok(answer) => LocalResponse::ok(answer),
            Err(error) => LocalResponse::err(error),
        }
    } else if operation == "connectors.auth.oauth.complete" {
        match crate::connectors_auth::oauth_complete(manager_state.data_dir(), &params).await {
            Ok(answer) => LocalResponse::ok(answer),
            Err(error) => LocalResponse::err(error),
        }
    } else if operation == "connectors.auth.oauth.cancel" {
        match crate::connectors_auth::oauth_cancel(manager_state.data_dir(), &params).await {
            Ok(answer) => LocalResponse::ok(answer),
            Err(error) => LocalResponse::err(error),
        }
    } else if operation == "report.submit" {
        // Отчёт об ошибке или идее: логи, креши и мету сборки собирает Engine —
        // приложение не знает ни путей, ни ОС (AGENTS.md, «Границы»).
        match crate::report::submit(manager_state.data_dir(), &params).await {
            Ok(answer) => LocalResponse::ok(answer),
            Err(error) => LocalResponse::err(error),
        }
    } else if crate::obsidian_import::is_obsidian_import_operation(&operation) {
        match crate::obsidian_import::handle_operation(
            &operation,
            params,
            mundus_core_host.clone(),
            manager_state.data_dir(),
            manager_state.obsidian_import(),
        )
        .await
        {
            Ok(answer) => LocalResponse::ok(answer),
            Err(error) => LocalResponse::err(error),
        }
    } else if let Some(rest) = operation.strip_prefix("manager.") {
        let result = match rest {
            "data.summary" => manager_state
                .data_summary(&mundus_core_host)
                .await
                .map(LocalResponse::ok),
            "data.storage" => manager_state
                .data_storage(manager_state.data_dir(), &mundus_core_host)
                .await
                .map(LocalResponse::ok),
            "data.quarantine.clear" => manager_state
                .clear_legacy_quarantine()
                .await
                .map(LocalResponse::ok),
            "data.clean" => manager_state
                .data_clean(params.get("id").and_then(Value::as_str).unwrap_or_default())
                .await
                .map(LocalResponse::ok),
            "data.types" => manager_state
                .data_types(&mundus_core_host)
                .await
                .map(LocalResponse::ok),
            "data.list" => manager_state
                .data_list(&mundus_core_host, &params)
                .await
                .map(LocalResponse::ok),
            "data.search" => manager_state
                .data_search(&mundus_core_host, &params)
                .await
                .map(LocalResponse::ok),
            "diagnostics.snapshot" => Ok(LocalResponse::ok(
                manager_state
                    .diagnostics_snapshot(&rpc_diagnostics, &usage_diagnostics, &protocol_usage)
                    .await,
            )),
            "diagnostics.log_tail" => Ok(LocalResponse::ok(
                manager_state.log_tail(&rpc_diagnostics).await,
            )),
            "diagnostics.support_bundle.create" => manager_state
                .create_bundle(
                    manager_state
                        .diagnostics_snapshot(&rpc_diagnostics, &usage_diagnostics, &protocol_usage)
                        .await,
                    manager_state.log_tail(&rpc_diagnostics).await,
                )
                .await
                .map(LocalResponse::ok),
            "diagnostics.support_bundle.save" => manager_state
                .save_bundle(
                    params
                        .get("handle")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    params
                        .get("destination")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
                .await
                .map(LocalResponse::ok),
            "diagnostics.support_bundle.cancel" => manager_state
                .cancel_bundle(
                    params
                        .get("handle")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                )
                .await
                .map(LocalResponse::ok),
            _ if rest.starts_with("db_backups.") => db_backup::handle_manager_op(
                rest,
                &mundus_core_host,
                manager_state.data_dir(),
                &params,
            )
            .await
            .map(LocalResponse::ok),
            _ => Err(format!("manager.{rest}: unknown-operation")),
        };
        result.unwrap_or_else(LocalResponse::err)
    } else {
        match mundus_core_host.request(&operation, params).await {
            Ok(result) => LocalResponse {
                ok: result.ok,
                data: result.data,
                error: result.error,
            },
            Err(error) => LocalResponse::err(format!("mundus_core_host: {error}")),
        }
    };
    response
}
