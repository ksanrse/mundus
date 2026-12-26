//! The persisted per-session VM thread for streaming imports (contract v4,
//! variant B) — the windowed VM feed for BOTH phases.
//!
//! One QuickJS VM per importId, confined to this thread (the VM is
//! !Send). The thread evaluates the entry ONCE and then calls `main(input)`
//! per request through the SHARED mundus-connectors session API
//! ([`ConnectorVm::load_entry`] once, then [`ConnectorVm::call_main`] per
//! call — owned by conn-catalog PR #407; this node slice adds no VM-crate
//! API of its own). Two request shapes share the one channel:
//!
//! ```text
//! main({stream: {seq, text, done, fileName, totalBytes}})   // phase 1 windows
//! main({group: {identityKey, rows, done, groupIndex, groupCount}})  // phase 2
//! ```
//!
//! Phase 1 windows carry raw text; the entry parses incrementally and stages
//! per-row records through `mundus.import.stage`. After the done window the
//! HOST drives phase 2 on the same VM with group windows (see
//! [`crate::connector_import_publish`]) — the done window no longer ends the
//! thread; the thread ends when every sender is dropped (session
//! finish/cancel/TTL sweep). Each call arms the VM execution timeout anew —
//! the same per-op time budget a one-shot run gets; the publish itself runs
//! in Rust outside `call_main`, so the 5 s VM timeout never applies to it.
//!
//! The host bridge ([`NodeConnectorHost`]) holds the host WEAKLY, so an
//! active import session never pins the host's unique-ownership shutdown;
//! the manifest permission gate is armed here at session start, pre-host,
//! exactly like a one-shot run, and the import-stage exposure
//! ([`SdkOptions::expose_import_stage`]) is armed ONLY here — one-shot runs
//! never see `mundus.import`.

use std::sync::{Arc, Weak};

use mundus_connectors::{ConnectorManifest, ConnectorVm, SdkOptions, VmLimits};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::connector_import::stage::ImportStageSink;
use crate::connector_import::ImportSession;
use crate::connectors::NodeConnectorHost;
use crate::host::MundusCoreHost;

/// One call into the session's persisted VM: the `main(input)` argument and
/// the reply channel. Stream windows and phase-2 group windows share this
/// shape — the input key (`stream` vs `group`) tells the entry the phase.
pub(crate) struct VmCall {
    pub(crate) input: Value,
    pub(crate) reply: oneshot::Sender<Result<Value, String>>,
}

/// The persisted per-session VM thread. Evaluates the entry once, arms the
/// manifest permission gate and the import-stage exposure, then serves calls
/// until every sender is dropped (session finish/cancel/TTL sweep). The init
/// result is sent back first so `begin` refuses a broken entry up front. The
/// host arrives WEAK: the setup upgrades it only long enough to build the
/// (weak) SDK bridge, so an active session never pins the host's
/// unique-ownership shutdown.
pub(crate) fn vm_thread(
    entry_source: String,
    manifest: ConnectorManifest,
    host: Weak<MundusCoreHost>,
    handle: tokio::runtime::Handle,
    stage_sink: Arc<ImportStageSink>,
    rx: std::sync::mpsc::Receiver<VmCall>,
    init_reply: oneshot::Sender<Result<(), String>>,
) {
    let setup = (|| {
        let host = host
            .upgrade()
            .ok_or_else(|| "node host is shut down".to_string())?;
        let vm = ConnectorVm::new(VmLimits::default()).map_err(|error| error.to_string())?;
        let host_bridge = NodeConnectorHost::with_import_stage(&host, handle, stage_sink);
        vm.install_sdk_with_options(
            Arc::new(host_bridge),
            &manifest.id,
            &manifest.permissions,
            SdkOptions {
                expose_import_stage: true,
            },
        )
        .map_err(|error| error.to_string())?;
        vm.load_entry(&entry_source)
            .map_err(|error| error.to_string())?;
        Ok(vm)
    })();
    let vm = match setup {
        Ok(vm) => {
            let _ = init_reply.send(Ok(()));
            vm
        }
        Err(message) => {
            let _ = init_reply.send(Err(message));
            return;
        }
    };
    while let Ok(call) = rx.recv() {
        let outcome = vm
            .call_main(Some(&call.input))
            .map_err(|error| error.to_string());
        if call.reply.send(outcome).is_err() {
            break;
        }
    }
}

/// Send one input to the session's persisted VM and await the entry's
/// answer for that call.
pub(crate) async fn call_vm(
    session: &ImportSession,
    import_id: &str,
    input: Value,
) -> Result<Value, String> {
    let (reply_tx, reply_rx) = oneshot::channel();
    let sent = session.vm_tx.lock().expect("vm lock").as_ref().map(|tx| {
        tx.send(VmCall {
            input,
            reply: reply_tx,
        })
    });
    match sent {
        Some(Ok(())) => {}
        _ => {
            return Err(format!("import session {import_id:?} VM is not running"));
        }
    }
    reply_rx
        .await
        .map_err(|_| format!("import session {import_id:?} VM thread dropped the reply"))?
}

/// Feed one stream window (the fixed phase-1 Host→VM shape) to the session's
/// persisted VM and await the entry's answer for that window.
pub(crate) async fn feed_window(
    session: &ImportSession,
    import_id: &str,
    seq: u64,
    text: String,
    done: bool,
) -> Result<Value, String> {
    let input = json!({
        "stream": {
            "seq": seq,
            "text": text,
            "done": done,
            "fileName": session.file_name,
            "totalBytes": session.total_bytes,
        }
    });
    call_vm(session, import_id, input).await
}
