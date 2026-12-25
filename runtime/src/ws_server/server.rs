use super::*;

pub struct WsServer {
    pub(super) listener: TcpListener,
    pub(super) dispatcher: crate::engine_dispatch::EngineDispatcher,
    pub(super) mundus_core_host: Arc<MundusCoreHost>,
    pub(super) auth_token: Arc<String>,
    pub(super) command_bus: Arc<CommandBus>,
    pub(super) protocol_usage: Arc<ProtocolUsageStore>,
    pub(super) correlation_id: Arc<String>,
    pub(super) lifecycle: Arc<WsLifecycle>,
    pub(super) desktop_authority: Arc<crate::desktop_authority::DesktopAuthorityRegistry>,
}
impl WsServer {
    /// Биндит TcpListener на 127.0.0.1 + случайный свободный порт.
    #[allow(clippy::too_many_arguments)]
    pub async fn bind(
        mundus_core_host: Arc<MundusCoreHost>,
        auth_token: String,
        data_dir: std::path::PathBuf,
        app_index: Arc<AppIndex>,
        file_index: Arc<FileIndex>,
        usage_diagnostics: Arc<UsageTrackerDiagnosticsState>,
        protocol_usage: Arc<ProtocolUsageStore>,
        correlation_id: String,
    ) -> Result<Self, WsServerError> {
        Self::bind_with_manager(
            mundus_core_host,
            auth_token,
            app_index,
            file_index,
            usage_diagnostics,
            protocol_usage,
            correlation_id,
            ManagerState::new(data_dir),
        )
        .await
    }

    /// Binds with the Engine-owned Manager instance shared by the Manager's
    /// WebSocket clients.
    #[allow(clippy::too_many_arguments)]
    pub async fn bind_with_manager(
        mundus_core_host: Arc<MundusCoreHost>,
        auth_token: String,
        app_index: Arc<AppIndex>,
        file_index: Arc<FileIndex>,
        usage_diagnostics: Arc<UsageTrackerDiagnosticsState>,
        protocol_usage: Arc<ProtocolUsageStore>,
        correlation_id: String,
        manager_state: ManagerState,
    ) -> Result<Self, WsServerError> {
        let addr: SocketAddr = "127.0.0.1:0"
            .parse()
            .expect("hardcoded socket literal is always valid");
        let listener = TcpListener::bind(addr).await?;
        let command_bus = Arc::new(CommandBus::new());
        let rpc_diagnostics: SharedRpcDiagnostics = Arc::new(RpcDiagnostics::new());
        let desktop_authority = Arc::new(crate::desktop_authority::DesktopAuthorityRegistry::new());
        let dispatcher = make_dispatcher(
            mundus_core_host.clone(),
            command_bus.clone(),
            app_index.clone(),
            file_index.clone(),
            usage_diagnostics.clone(),
            rpc_diagnostics.clone(),
            protocol_usage.clone(),
            manager_state.clone(),
            Arc::new(correlation_id.clone()),
        );
        let lifecycle = Arc::new(WsLifecycle::default());
        Ok(WsServer {
            listener,
            dispatcher,
            mundus_core_host,
            auth_token: Arc::new(auth_token),
            command_bus,
            protocol_usage,
            correlation_id: Arc::new(correlation_id),
            lifecycle,
            desktop_authority,
        })
    }

    /// Test hook: shrink the connection semaphore so capacity tests need a
    /// handful of sockets instead of `MAX_ACTIVE_WS_CONNECTIONS + 1` —
    /// 129 concurrent loopback fds exceed macOS's default 256-fd limit.
    #[cfg(test)]
    pub(super) fn with_test_capacity(mut self, connections: usize) -> Self {
        if let Some(lifecycle) = Arc::get_mut(&mut self.lifecycle) {
            lifecycle.capacity = Arc::new(tokio::sync::Semaphore::new(connections));
        }
        self
    }

    #[allow(
        clippy::result_large_err,
        reason = "public API returns the local server error enum"
    )]
    pub fn local_addr(&self) -> Result<SocketAddr, WsServerError> {
        Ok(self.listener.local_addr()?)
    }

    pub fn port(&self) -> u16 {
        self.listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or_default()
    }

    pub fn dispatcher(&self) -> crate::engine_dispatch::EngineDispatcher {
        self.dispatcher.clone()
    }

    pub fn registration_count(&self) -> usize {
        self.command_bus.registration_count_sync()
    }

    pub fn command_bus_handle(&self) -> Arc<CommandBus> {
        self.command_bus.clone()
    }

    pub fn desktop_authority(&self) -> Arc<crate::desktop_authority::DesktopAuthorityRegistry> {
        self.desktop_authority.clone()
    }

    pub fn shutdown_handle(&self) -> WsShutdownHandle {
        WsShutdownHandle {
            lifecycle: self.lifecycle.clone(),
        }
    }
}

/// The accept loop is itself joined by the runtime owner; every connection
/// task is inserted into the server registry before admission is released.
#[allow(
    clippy::too_many_arguments,
    reason = "dispatcher wiring shares the server's host handles"
)]
fn make_dispatcher(
    mundus_core_host: Arc<MundusCoreHost>,
    command_bus: Arc<CommandBus>,
    app_index: Arc<AppIndex>,
    file_index: Arc<FileIndex>,
    usage_diagnostics: Arc<UsageTrackerDiagnosticsState>,
    rpc_diagnostics: SharedRpcDiagnostics,
    protocol_usage: Arc<ProtocolUsageStore>,
    manager_state: ManagerState,
    correlation_id: Arc<String>,
) -> crate::engine_dispatch::EngineDispatcher {
    let cleanup_bus = command_bus.clone();
    let handler: crate::engine_dispatch::DispatchHandler =
        Arc::new(move |request: crate::engine_dispatch::DispatchRequest| {
            let mundus_core_host = mundus_core_host.clone();
            let command_bus = command_bus.clone();
            let app_index = app_index.clone();
            let file_index = file_index.clone();
            let usage_diagnostics = usage_diagnostics.clone();
            let rpc_diagnostics = rpc_diagnostics.clone();
            let protocol_usage = protocol_usage.clone();
            let manager_state = manager_state.clone();
            let correlation_id = correlation_id.clone();
            let connection_id = request.client.connection_id.unwrap_or(0);
            Box::pin(async move {
                Ok(dispatch_operation(
                    request,
                    mundus_core_host,
                    command_bus,
                    app_index,
                    file_index,
                    usage_diagnostics,
                    rpc_diagnostics,
                    protocol_usage,
                    manager_state,
                    correlation_id,
                    connection_id,
                )
                .await)
            })
        });
    let cleanup: crate::engine_dispatch::CleanupHandler = Arc::new(move |client_id| {
        if let Some(snapshot) = cleanup_bus.unregister_all_sync(client_id) {
            cleanup_bus.broadcast_changed_snapshot(snapshot);
        }
    });
    crate::engine_dispatch::EngineDispatcher::with_cleanup(handler, cleanup)
}
