//! Shutdown waiting and bounded stop helpers for the node control plane,
//! shared by the server-order teardown and the embedding host's
//! control-plane-only teardown.

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::shutdown::CONTROL_STOP_TIMEOUT;

/// How the shutdown wait resolved. The control-task side polls the
/// JoinHandle to completion, and a tokio JoinHandle panics when polled
/// again after that -- so the caller must know which side fired before
/// handing the handle to stop_control for a second poll.
pub(crate) enum ShutdownWait {
    /// The shutdown signal (admin.shutdown or an OS signal) fired first; the
    /// control task handle is still live and stop_control may bound-wait
    /// it and surface its result.
    Signalled(Result<(), String>),
    /// The control task exited first and the handle was polled to Ready.
    /// serve returns Ok(()) only through its shutdown branch, so a clean
    /// exit here is the orderly admin.shutdown path, not an unexpected one.
    ControlStopped,
    /// The control task failed or panicked first; the handle was polled to
    /// Ready and must not be polled again.
    ControlFailed(String),
}

pub(crate) async fn wait_for_shutdown(
    shutdown: &mut watch::Receiver<bool>,
    server: &mut JoinHandle<Result<(), String>>,
) -> ShutdownWait {
    tokio::select! {
        result = &mut *server => match result {
            Ok(Ok(())) => ShutdownWait::ControlStopped,
            Ok(Err(error)) => {
                ShutdownWait::ControlFailed(format!("control server failed: {error}"))
            }
            Err(error) => {
                ShutdownWait::ControlFailed(format!("control server task failed: {error}"))
            }
        },
        result = wait_for_signal_or_control(shutdown) => ShutdownWait::Signalled(result),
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

/// Bound-wait the control task once. None means the wait already polled the
/// task to completion and surfaced its result: a JoinHandle panics when
/// polled after completion, so a consumed handle reads as stopped.
pub(crate) async fn stop_control(
    server: Option<&mut JoinHandle<Result<(), String>>>,
) -> Result<(), String> {
    let Some(server) = server else {
        return Ok(());
    };
    match tokio::time::timeout(CONTROL_STOP_TIMEOUT, server).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(error))) => Err(format!("control server failed: {error}")),
        Ok(Err(error)) => Err(format!("control server task failed: {error}")),
        Err(_) => Err("control server shutdown deadline elapsed".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{stop_control, wait_for_shutdown, ShutdownWait};
    use tokio::sync::watch;

    #[tokio::test]
    async fn a_control_task_that_exited_first_reads_as_stopped() {
        // The wait polls the handle to Ready when the task exits before the
        // signal; the caller must then drop the handle and pass None to
        // stop_control, which reads as an already-stopped control plane.
        let mut task = tokio::spawn(async { Ok::<(), String>(()) });
        let (_tx, mut rx) = watch::channel(false);
        let wait = wait_for_shutdown(&mut rx, &mut task).await;
        assert!(matches!(wait, ShutdownWait::ControlStopped));
        drop(task);
        let stopped = stop_control(None).await;
        assert_eq!(stopped, Ok(()));
    }

    #[tokio::test]
    async fn a_signalled_wait_hands_a_live_handle_back_to_stop_control() {
        // The signal fires first: the handle was not polled to completion,
        // so stop_control can still bound-wait it and surface its result.
        // The task finishes only on a separate trigger fired after the wait
        // returned, so the signal branch deterministically wins the select.
        let (tx, mut rx) = watch::channel(false);
        let (done_tx, mut done_rx) = watch::channel(false);
        let mut task = tokio::spawn(async move {
            while !*done_rx.borrow() {
                done_rx.changed().await.expect("sender live");
            }
            Ok::<(), String>(())
        });
        tx.send(true).expect("receiver live");
        let wait = wait_for_shutdown(&mut rx, &mut task).await;
        assert!(matches!(wait, ShutdownWait::Signalled(Ok(()))));
        done_tx.send(true).expect("receiver live");
        let stopped = stop_control(Some(&mut task)).await;
        assert_eq!(stopped, Ok(()));
    }

    #[tokio::test]
    async fn repolling_a_consumed_join_handle_panics() {
        // Documents why the consumed handle must never go back to
        // stop_control: tokio panics on a re-poll. Spawning the consumed
        // handle re-polls it inside that task, so the panic surfaces as a
        // JoinError instead of aborting the test process.
        let mut task = tokio::spawn(async { Ok::<(), String>(()) });
        let (_tx, mut rx) = watch::channel(false);
        let wait = wait_for_shutdown(&mut rx, &mut task).await;
        assert!(matches!(wait, ShutdownWait::ControlStopped));
        let repoll = tokio::spawn(task);
        let result = repoll.await;
        assert!(
            result.is_err(),
            "re-polling a completed JoinHandle must panic"
        );
    }
}
