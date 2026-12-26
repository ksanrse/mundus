//! The persisted per-session VM thread for streaming imports (contract
//! v3) — the windowed VM feed.
//!
//! One QuickJS VM per importId, confined to this thread (the VM is
//! !Send). The thread evaluates the entry ONCE and then calls `main(input)`
//! per window through the SHARED mundus-connectors session API
//! ([`ConnectorVm::load_entry`] once, then [`ConnectorVm::call_main`] per
//! window — owned by conn-catalog PR #407; this node slice adds no
//! VM-crate API of its own), with the FIXED Host→VM call shape:
//!
//! ```text
//! main({stream: {seq, text, done, fileName, totalBytes}})
//! ```
//!
//! The entry keeps its parse state in VM globals between calls (a carry
//! buffer bounded by the largest single record, not the file size);
//! record-boundary handling (CSV/JSON) lives in the entry. The final
//! window carries `done: true` and its `main` result is the import result.
//! Each window call arms the VM execution timeout anew — the same
//! per-op time budget a one-shot run gets.
//!
//! The host bridge ([`NodeConnectorHost`]) holds the host WEAKLY, so an
//! active import session never pins the host's unique-ownership shutdown;
//! the manifest permission gate is armed here at session start, pre-host,
//! exactly like a one-shot run.

use std::sync::{Arc, Weak};

use mundus_connectors::{ConnectorManifest, ConnectorVm, VmLimits};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::connectors::NodeConnectorHost;
use crate::host::MundusCoreHost;

/// One window fed to the session's VM thread.
pub(crate) struct WindowRequest {
    pub(crate) seq: u64,
    pub(crate) text: String,
    pub(crate) done: bool,
    pub(crate) file_name: String,
    pub(crate) total_bytes: u64,
    pub(crate) reply: oneshot::Sender<Result<Value, String>>,
}

/// The persisted per-session VM thread. Evaluates the entry once, arms the
/// manifest permission gate, then serves windows until the done window or
/// until every sender is dropped (session finish/cancel/TTL sweep). The
/// init result is sent back first so `begin` refuses a broken entry up
/// front. The host arrives WEAK: the setup upgrades it only long enough to
/// build the (weak) SDK bridge, so an active session never pins the host's
/// unique-ownership shutdown.
pub(crate) fn vm_thread(
    entry_source: String,
    manifest: ConnectorManifest,
    host: Weak<MundusCoreHost>,
    handle: tokio::runtime::Handle,
    rx: std::sync::mpsc::Receiver<WindowRequest>,
    init_reply: oneshot::Sender<Result<(), String>>,
) {
    let setup = (|| {
        let host = host
            .upgrade()
            .ok_or_else(|| "node host is shut down".to_string())?;
        let vm = ConnectorVm::new(VmLimits::default()).map_err(|error| error.to_string())?;
        let host_bridge = NodeConnectorHost::new(&host, handle);
        vm.install_sdk(Arc::new(host_bridge), &manifest.id, &manifest.permissions)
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
    while let Ok(request) = rx.recv() {
        let input = json!({
            "stream": {
                "seq": request.seq,
                "text": request.text,
                "done": request.done,
                "fileName": request.file_name,
                "totalBytes": request.total_bytes,
            }
        });
        let outcome = vm
            .call_main(Some(&input))
            .map_err(|error| error.to_string());
        let done = request.done;
        if request.reply.send(outcome).is_err() {
            break;
        }
        if done {
            break;
        }
    }
}
