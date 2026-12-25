//! Shutdown waiting and bounded stop helpers for the node control plane,
//! shared by the server-order teardown and the embedding host's
//! control-plane-only teardown.

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::shutdown::CONTROL_STOP_TIMEOUT;

pub(crate) async fn wait_for_shutdown(
    shutdown: &mut watch::Receiver<bool>,
    server: &mut JoinHandle<Result<(), String>>,
) -> Result<(), String> {
    tokio::select! {
        result = &mut *server => {
            match result {
                Ok(Ok(())) => Err("control server exited unexpectedly".to_string()),
                Ok(Err(error)) => Err(format!("control server failed: {error}")),
                Err(error) => Err(format!("control server task failed: {error}")),
            }
        }
        result = wait_for_signal_or_control(shutdown) => result,
    }
}

async fn wait_for_signal_or_control(shutdown: &mut watch::Receiver<bool>) -> Result<(), String> {
    #[cfg(unix)]
    {
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                .map_err(|error| format!("failed to install SIGINT handler: {error}"))?;
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|error| format!("failed to install SIGTERM handler: {error}"))?;
        tokio::select! {
            _ = interrupt.recv() => Ok(()),
            _ = terminate.recv() => Ok(()),
            _ = wait_for_control(shutdown) => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::select! {
            result = tokio::signal::ctrl_c() => result.map_err(|error| error.to_string()),
            _ = wait_for_control(shutdown) => Ok(()),
        }
    }
}

async fn wait_for_control(shutdown: &mut watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        if shutdown.changed().await.is_err() {
            return;
        }
    }
}

pub(crate) async fn stop_control(
    server: &mut JoinHandle<Result<(), String>>,
) -> Result<(), String> {
    match tokio::time::timeout(CONTROL_STOP_TIMEOUT, server).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(error))) => Err(format!("control server failed: {error}")),
        Ok(Err(error)) => Err(format!("control server task failed: {error}")),
        Err(_) => Err("control server shutdown deadline elapsed".to_string()),
    }
}
