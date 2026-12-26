//! Streaming-import session manager (contract v4, variant B) — the target
//! side of `connectors.import.*`.
//!
//! One import session per `importId`, opened by `begin` against a package
//! ALREADY INSTALLED on this node (run-by-id-and-version: integrity
//! re-verified, exact semver match — the same gate a run gets, via
//! [`load_for_version`]). Each accepted chunk window is appended to a disk
//! spool file (the 512 MiB cap bounds the spool, not memory) and fed to
//! ONE persisted QuickJS VM per session — see [`crate::connector_import_vm`]
//! for the windowed VM feed and the fixed Host→VM call shape
//! `main({stream:{seq, text, done, fileName, totalBytes}})`.
//!
//! Variant B splits the import into two phases. Phase 1 (stream windows):
//! the entry parses rows incrementally and stages per-row records
//! `{seq, identityKey, payload}` through `mundus.import.stage` into the
//! session's stage spool ([`stage`]) — VM memory stays O(carry + one row).
//! Phase 2 (at `finish`, host-side, outside the VM call): the host groups
//! the staged records by `identityKey` and drives the same VM with group
//! windows, then publishes the resolved upserts with ONE atomic
//! `objects.upsert.batch` call ([`publish`]). An entry that never stages
//! keeps the legacy path: its direct `mundus.objects.upsert` writes happen
//! during the windows and `finish` answers its done result verbatim.
//!
//! Data only crosses the channel: window text, a file-name label and byte
//! counters — never code bytes or filesystem paths. Limits (enforced on
//! the wire by the kernel matrix and re-checked here as defense in
//! depth): 256 KiB per window, 512 MiB declared total, 1 h session TTL,
//! and a bound on concurrent receiving sessions so a paired origin cannot
//! exhaust threads/VMs. Acks are idempotent per seq (a re-send is a
//! no-op); a seq ahead of `nextSeq` is refused so the manager resends
//! from `status`'s `nextSeq`. The temp spools (`.part`, `.stage.jsonl`,
//! `.publish.jsonl`) are cleaned on finish, cancel, TTL sweep and VM
//! failure. Manifest permissions are armed at begin (pre-host, exactly
//! like a run) and gate every SDK call in every window.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mundus_connectors::ConnectorInstaller;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex as AsyncMutex};

use domain::sync_contracts::wire::{
    validate_import_chunk_text, validate_import_file_name, validate_import_id,
    validate_import_total_bytes, CONNECTOR_IMPORT_SESSION_TTL_SECS, CONNECTOR_IMPORT_WINDOW_BYTES,
};

use crate::connector_import_vm::{feed_window, vm_thread, VmCall};
use crate::connectors::load_for_version;
use crate::host::MundusCoreHost;

use stage::ImportStageSink;

#[path = "connector_import_publish.rs"]
mod publish;
#[path = "connector_import_stage.rs"]
pub(crate) mod stage;

pub use publish::BatchPublisher;
pub(crate) use publish::KernelBatchPublisher;

/// The bound on concurrent RECEIVING import sessions per node — a
/// host-side safety bound so a paired origin cannot spawn unbounded VM
/// threads; each session also carries a 16 MiB VM memory ceiling.
const MAX_RECEIVING_SESSIONS: usize = 8;

/// The session lifecycle state reported by `connectors.import.status`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SessionState {
    Receiving,
    Finished,
    Cancelled,
}

impl SessionState {
    fn as_str(self) -> &'static str {
        match self {
            SessionState::Receiving => "receiving",
            SessionState::Finished => "finished",
            SessionState::Cancelled => "cancelled",
        }
    }
}

/// The mutable session bookkeeping, behind its own lock so status reads
/// never wait on a window feed.
pub(crate) struct SessionMeta {
    state: SessionState,
    received_bytes: u64,
    next_seq: u64,
    last_activity: Instant,
}

/// One import session.
pub(crate) struct ImportSession {
    pub(crate) meta: Mutex<SessionMeta>,
    pub(crate) spool_path: PathBuf,
    pub(crate) spool: Mutex<File>,
    /// The phase-1 stage spool: per-row records appended by the session
    /// VM's `mundus.import.stage` calls, read back by phase 2 at finish.
    pub(crate) stage_sink: Arc<ImportStageSink>,
    /// The phase-2 publish spool: one line per group outcome, published
    /// with one atomic batch call after all groups.
    pub(crate) publish_path: PathBuf,
    /// The call channel to the persisted VM thread; `None` once the
    /// session is finished, cancelled or swept (dropping the sender ends
    /// the thread).
    pub(crate) vm_tx: Mutex<Option<std::sync::mpsc::Sender<VmCall>>>,
    /// Serializes the ops that mutate the session (chunk/finish/cancel) so
    /// seq bookkeeping stays consistent under concurrent requests.
    pub(crate) op_lock: AsyncMutex<()>,
    pub(crate) file_name: String,
    pub(crate) total_bytes: u64,
}

/// The target-side import session manager, owned by
/// [`crate::connectors::NodeConnectorsRuntime`] (which the kernel service
/// holds from bring-up, so sessions persist across requests).
pub(crate) struct ImportSessionManager {
    data_dir: PathBuf,
    installer: ConnectorInstaller,
    host: Weak<MundusCoreHost>,
    ttl: Duration,
    /// The atomic batch publish seam — the real kernel call in production,
    /// a mock in tests until the kernel branch merges.
    batch_publisher: Arc<dyn BatchPublisher>,
    sessions: Mutex<HashMap<String, Arc<ImportSession>>>,
    next_id: AtomicU64,
}

impl ImportSessionManager {
    pub(crate) fn new(
        data_dir: &Path,
        installer: ConnectorInstaller,
        host: &Arc<MundusCoreHost>,
    ) -> Self {
        Self::with_ttl(
            data_dir,
            installer,
            host,
            Duration::from_secs(CONNECTOR_IMPORT_SESSION_TTL_SECS),
        )
    }

    /// The manager with an explicit TTL — the production wiring uses
    /// [`CONNECTOR_IMPORT_SESSION_TTL_SECS`]; tests use a short TTL.
    fn with_ttl(
        data_dir: &Path,
        installer: ConnectorInstaller,
        host: &Arc<MundusCoreHost>,
        ttl: Duration,
    ) -> Self {
        Self::with_ttl_and_batch_publisher(
            data_dir,
            installer,
            host,
            ttl,
            Arc::new(KernelBatchPublisher),
        )
    }

    /// The manager with an explicit batch publisher — the seam tests use to
    /// mock the kernel's `objects.upsert.batch` until the kernel branch
    /// merges; production wiring uses [`ImportSessionManager::new`].
    pub(crate) fn with_batch_publisher(
        data_dir: &Path,
        installer: ConnectorInstaller,
        host: &Arc<MundusCoreHost>,
        batch_publisher: Arc<dyn BatchPublisher>,
    ) -> Self {
        Self::with_ttl_and_batch_publisher(
            data_dir,
            installer,
            host,
            Duration::from_secs(CONNECTOR_IMPORT_SESSION_TTL_SECS),
            batch_publisher,
        )
    }

    fn with_ttl_and_batch_publisher(
        data_dir: &Path,
        installer: ConnectorInstaller,
        host: &Arc<MundusCoreHost>,
        ttl: Duration,
        batch_publisher: Arc<dyn BatchPublisher>,
    ) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            installer,
            host: Arc::downgrade(host),
            ttl,
            batch_publisher,
            sessions: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
        }
    }

    fn spool_dir(&self) -> PathBuf {
        self.data_dir.join("import-spool")
    }

    fn fresh_import_id(&self) -> String {
        let counter = self.next_id.fetch_add(1, Ordering::Relaxed);
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since_epoch| since_epoch.as_millis())
            .unwrap_or(0);
        format!("imp-{millis:013x}-{counter:04x}")
    }

    fn session(&self, import_id: &str) -> Result<Arc<ImportSession>, String> {
        self.sessions
            .lock()
            .expect("sessions lock")
            .get(import_id)
            .cloned()
            .ok_or_else(|| format!("import session {import_id:?} is not found"))
    }

    /// Drop the VM thread and delete ALL of the session's temp spools
    /// (`.part`, `.stage.jsonl`, `.publish.jsonl`).
    fn cleanup_session(session: &ImportSession) {
        session.vm_tx.lock().expect("vm lock").take();
        let _ = std::fs::remove_file(&session.spool_path);
        let _ = std::fs::remove_file(session.stage_sink.path());
        let _ = std::fs::remove_file(&session.publish_path);
    }

    fn remove_session(&self, import_id: &str, session: &Arc<ImportSession>) {
        self.sessions
            .lock()
            .expect("sessions lock")
            .remove(import_id);
        Self::cleanup_session(session);
    }

    /// Lazy TTL sweep: sessions idle longer than the TTL lose their VM
    /// thread and temp spools. Runs at the start of every op, so no
    /// background task is needed.
    fn sweep_expired(&self) {
        let expired: Vec<Arc<ImportSession>> = {
            let mut sessions = self.sessions.lock().expect("sessions lock");
            let mut expired = Vec::new();
            sessions.retain(|_, session| {
                let stale = session
                    .meta
                    .lock()
                    .expect("meta lock")
                    .last_activity
                    .elapsed()
                    > self.ttl;
                if stale {
                    expired.push(Arc::clone(session));
                }
                !stale
            });
            expired
        };
        for session in expired {
            Self::cleanup_session(&session);
        }
    }

    /// `connectors.import.begin`: open a session against an installed
    /// package and answer `{importId, windowBytes}`.
    pub(crate) async fn begin(
        &self,
        id: String,
        version: String,
        file_name: String,
        total_bytes: u64,
    ) -> Result<Value, String> {
        // Defense in depth behind the wire matrix.
        validate_import_file_name(&file_name)?;
        validate_import_total_bytes(total_bytes)?;
        self.sweep_expired();
        {
            let sessions = self.sessions.lock().expect("sessions lock");
            let receiving = sessions
                .values()
                .filter(|session| {
                    session.meta.lock().expect("meta lock").state == SessionState::Receiving
                })
                .count();
            if receiving >= MAX_RECEIVING_SESSIONS {
                return Err(format!(
                    "too many concurrent import sessions (limit {MAX_RECEIVING_SESSIONS})"
                ));
            }
        }
        // The package gate, identical to a run: this node's own install
        // dir, integrity re-verified, exact version match.
        let loaded = load_for_version(&self.installer, &id, Some(&version))?;
        let host = self
            .host
            .upgrade()
            .ok_or_else(|| "node host is shut down".to_string())?;

        let import_id = self.fresh_import_id();
        let spool_dir = self.spool_dir();
        std::fs::create_dir_all(&spool_dir)
            .map_err(|error| format!("import spool dir: {error}"))?;
        let spool_path = spool_dir.join(format!("{import_id}.part"));
        let spool = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&spool_path)
            .map_err(|error| format!("import spool file: {error}"))?;
        let stage_sink = Arc::new(ImportStageSink::new(
            spool_dir.join(format!("{import_id}.stage.jsonl")),
        ));
        let publish_path = spool_dir.join(format!("{import_id}.publish.jsonl"));

        // One persisted QuickJS VM per importId, on its own thread (the VM
        // is !Send). The thread evaluates the entry once and answers the
        // init result so begin refuses a broken entry up front.
        let (tx, rx) = std::sync::mpsc::channel::<VmCall>();
        let (init_tx, init_rx) = oneshot::channel();
        let entry_source = loaded.entry_source.clone();
        let manifest = loaded.manifest.clone();
        let handle = tokio::runtime::Handle::current();
        // The thread takes the host WEAKLY — an active session must not pin
        // the host's unique-ownership shutdown.
        let weak_host = Arc::downgrade(&host);
        let thread_sink = Arc::clone(&stage_sink);
        thread::spawn(move || {
            vm_thread(
                entry_source,
                manifest,
                weak_host,
                handle,
                thread_sink,
                rx,
                init_tx,
            )
        });
        match init_rx.await {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                drop(tx);
                let _ = std::fs::remove_file(&spool_path);
                return Err(message);
            }
            Err(_) => {
                drop(tx);
                let _ = std::fs::remove_file(&spool_path);
                return Err("connector VM thread failed to start".to_string());
            }
        }

        let session = Arc::new(ImportSession {
            meta: Mutex::new(SessionMeta {
                state: SessionState::Receiving,
                received_bytes: 0,
                next_seq: 0,
                last_activity: Instant::now(),
            }),
            spool_path,
            spool: Mutex::new(spool),
            stage_sink,
            publish_path,
            vm_tx: Mutex::new(Some(tx)),
            op_lock: AsyncMutex::new(()),
            file_name,
            total_bytes,
        });
        self.sessions
            .lock()
            .expect("sessions lock")
            .insert(import_id.clone(), session);
        Ok(json!({
            "importId": import_id,
            "windowBytes": CONNECTOR_IMPORT_WINDOW_BYTES,
        }))
    }

    /// `connectors.import.chunk`: apply one data window. Idempotent per
    /// seq — a re-send of an applied seq is a no-op ack; a seq ahead of
    /// `nextSeq` is refused so the manager resends from `status`.
    pub(crate) async fn chunk(
        &self,
        import_id: String,
        seq: u64,
        text: String,
    ) -> Result<Value, String> {
        validate_import_id(&import_id)?;
        validate_import_chunk_text(&text)?;
        self.sweep_expired();
        let session = self.session(&import_id)?;
        let _guard = session.op_lock.lock().await;
        {
            let meta = session.meta.lock().expect("meta lock");
            match meta.state {
                SessionState::Receiving => {}
                other => {
                    return Err(format!(
                        "import session {import_id:?} is already {}",
                        other.as_str()
                    ))
                }
            }
            if seq < meta.next_seq {
                // Idempotent re-send: already applied — a no-op ack.
                return Ok(json!({ "ack": seq, "receivedBytes": meta.received_bytes }));
            }
            if seq > meta.next_seq {
                return Err(format!(
                    "import session {import_id:?} expected seq {}, got {seq}",
                    meta.next_seq
                ));
            }
            if meta.received_bytes + text.len() as u64 > session.total_bytes {
                return Err(format!(
                    "import session {import_id:?} would exceed the declared totalBytes {}",
                    session.total_bytes
                ));
            }
        }
        // Disk spool first (the cap bounds the spool, not memory), then the
        // window feed to the persisted VM.
        {
            let mut spool = session.spool.lock().expect("spool lock");
            spool
                .write_all(text.as_bytes())
                .and_then(|()| spool.flush())
                .map_err(|error| format!("import spool write failed: {error}"))?;
        }
        if let Err(message) = feed_window(&session, &import_id, seq, text.clone(), false).await {
            self.remove_session(&import_id, &session);
            return Err(message);
        }
        let mut meta = session.meta.lock().expect("meta lock");
        meta.received_bytes += text.len() as u64;
        meta.next_seq += 1;
        meta.last_activity = Instant::now();
        Ok(json!({ "ack": seq, "receivedBytes": meta.received_bytes }))
    }

    /// `connectors.import.finish`: the Unit-1 truncation gate, the final
    /// `done:true` window call, then phase 2 + the atomic publish — or the
    /// legacy verbatim answer when the entry never staged. Implemented in
    /// [`publish`] to keep this file under the size gate; the session record
    /// stays (state `finished`) until the TTL so `status` can still answer.
    pub(crate) async fn finish(&self, import_id: String) -> Result<Value, String> {
        publish::finish(self, import_id).await
    }

    /// `connectors.import.cancel`: abort the session, drop the VM and
    /// delete every spool; answers `{cancelled: true}`.
    pub(crate) async fn cancel(&self, import_id: String) -> Result<Value, String> {
        validate_import_id(&import_id)?;
        self.sweep_expired();
        let session = self.session(&import_id)?;
        let _guard = session.op_lock.lock().await;
        {
            let meta = session.meta.lock().expect("meta lock");
            if meta.state != SessionState::Receiving {
                return Err(format!(
                    "import session {import_id:?} is already {}",
                    meta.state.as_str()
                ));
            }
        }
        Self::cleanup_session(&session);
        let mut meta = session.meta.lock().expect("meta lock");
        meta.state = SessionState::Cancelled;
        meta.last_activity = Instant::now();
        Ok(json!({ "cancelled": true }))
    }

    /// `connectors.import.status`: `{state, receivedBytes, nextSeq}` — the
    /// resume coordinates after a disconnect.
    pub(crate) fn status(&self, import_id: &str) -> Result<Value, String> {
        validate_import_id(import_id)?;
        self.sweep_expired();
        let session = self.session(import_id)?;
        let meta = session.meta.lock().expect("meta lock");
        Ok(json!({
            "state": meta.state.as_str(),
            "receivedBytes": meta.received_bytes,
            "nextSeq": meta.next_seq,
        }))
    }
}

#[cfg(test)]
#[path = "connector_import_tests.rs"]
mod tests;
