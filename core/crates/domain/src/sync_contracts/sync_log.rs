//! Rate-limited diagnostic lines for the sync layer.
//!
//! Several sync paths deliberately no-op — a peer without a negotiated
//! capability, a missing policy identity — and used to do so without a
//! single log line, which made a dead channel invisible on production
//! pairs. These helpers emit a bounded trace: at most one line per key
//! per [`DEFAULT_WINDOW`], so a permanent failure still surfaces within a
//! minute while an infinite retry loop cannot flood the log.
//!
//! Lines carry structural facts only: peer device ids (logged throughout
//! the sync layer already), capability wire names, reason codes and
//! boolean flags. Never secrets, key material, HMACs, nonces or payloads.
//!
//! Emission goes through a process-global sink. The default sink emits a
//! `tracing` event when a subscriber is installed — the Engine and
//! mundus-server hosts route those into their redacting JSON daily logs —
//! and falls back to `eprintln` otherwise (tests, bare dev runs), because
//! a raw `eprintln` alone only reaches the inherited stderr and never the
//! JSON log file. Tests swap in a capturing sink; this is safe because the
//! workspace runs every Rust test through cargo-nextest, one process per
//! test.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::protocol_negotiation::NegotiatedProtocol;

/// One line per key per minute. The skip gates run on every pump or retry
/// cycle (sub-second), so an unthrottled line would flood the log; a
/// minute bounds a permanent failure to ~60 lines/hour/key while still
/// surfacing the cause well inside any triage timescale.
pub const DEFAULT_WINDOW: Duration = Duration::from_secs(60);

/// Cap on distinct rate-limit keys, so a long-lived process that sees many
/// ephemeral peer ids cannot grow the tracking map without bound.
const MAX_TRACKED_KEYS: usize = 1024;

/// Severity of a diagnostic line, mirrored into the `tracing` event level
/// when a subscriber is installed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Level {
    Error,
    Warn,
    Info,
}

/// The diagnostic sink. Tests swap in a capturing sink.
type Sink = fn(Level, &str);

fn default_sink(level: Level, line: &str) {
    if tracing::dispatcher::has_been_set() {
        match level {
            Level::Error => tracing::error!("{}", line),
            Level::Warn => tracing::warn!("{}", line),
            Level::Info => tracing::info!("{}", line),
        }
    } else {
        eprintln!("{line}");
    }
}

static SINK: Mutex<Sink> = Mutex::new(default_sink);

static LAST_EMITTED: LazyLock<Mutex<HashMap<String, Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

fn emit(level: Level, line: &str) {
    let sink = *lock_unpoisoned(&SINK);
    sink(level, line);
}

/// Records an emission slot for `key` and returns true when the window has
/// lapsed since the previous slot, i.e. the caller may emit. `now` is
/// injectable so tests can walk the window without sleeping.
pub fn claim_slot(key: &str, window: Duration, now: Instant) -> bool {
    let mut last = lock_unpoisoned(&LAST_EMITTED);
    if let Some(previous) = last.get(key) {
        if now.saturating_duration_since(*previous) < window {
            return false;
        }
    }
    if last.len() >= MAX_TRACKED_KEYS {
        last.clear();
    }
    last.insert(key.to_owned(), now);
    true
}

/// Emits an error line through the current sink, unthrottled: every
/// failure must reach the log, unlike skip reasons which repeat forever.
pub fn emit_error(line: &str) {
    emit(Level::Error, line);
}

/// Emits a skip-reason line at warn level through the current sink at most
/// once per `window` for the same `key`.
pub fn emit_rate_limited(key: &str, window: Duration, line: &str) {
    if claim_slot(key, window, Instant::now()) {
        emit(Level::Warn, line);
    }
}

/// Replaces the process-global sink and returns the previous one. Test hook
/// only: nextest isolates every test in its own process, so the swap cannot
/// leak between tests; restore the returned sink afterwards.
pub fn swap_sink(sink: Sink) -> Sink {
    std::mem::replace(&mut *lock_unpoisoned(&SINK), sink)
}

/// Emits the negotiated capability set of an accepted session at info
/// level, at most once per [`DEFAULT_WINDOW`] for the same peer and set.
/// Capability wire names and the authenticated flag are structural facts,
/// not secrets: the line never carries key material, HMACs, nonces or
/// payloads.
///
/// Emission sits at the session acceptance sites (the kernel `sync_session`
/// Hello arm, the `sync` crate server and client sessions) rather than
/// inside the pure negotiation functions in `protocol_negotiation`: those
/// lack the peer identity needed for a per-session rate-limit key and run
/// before the acceptance checks, so a set that is later rejected would be
/// logged as agreed.
pub fn emit_negotiated_set(
    peer_device_id: &str,
    protocol: &NegotiatedProtocol,
    authenticated: bool,
) {
    let caps = protocol
        .capabilities
        .iter()
        .map(|capability| capability.wire_id())
        .collect::<Vec<_>>()
        .join(",");
    let key = format!(
        "negotiated:{peer_device_id}:v{}:{caps}:{authenticated}",
        protocol.version
    );
    let line = format!(
        "[SyncNegotiation] peer={peer_device_id} v={} caps=[{caps}] auth={authenticated}",
        protocol.version
    );
    if claim_slot(&key, DEFAULT_WINDOW, Instant::now()) {
        emit(Level::Info, &line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::Arc;

    static CAPTURED: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

    fn capture(level: Level, line: &str) {
        CAPTURED.lock().unwrap().push((level, line.to_owned()));
    }

    #[test]
    fn claim_slot_admits_one_emission_per_window_per_key() {
        let start = Instant::now();
        let window = Duration::from_secs(60);

        assert!(claim_slot("key", window, start));
        assert!(!claim_slot("key", window, start + Duration::from_secs(30)));
        assert!(claim_slot("key", window, start + Duration::from_secs(60)));
        // A different key keeps its own window.
        assert!(claim_slot("other", window, start + Duration::from_secs(1)));
    }

    #[test]
    fn emit_rate_limited_emits_once_per_window_at_warn_level() {
        let previous = swap_sink(capture);
        emit_rate_limited("emit-key", DEFAULT_WINDOW, "first line");
        emit_rate_limited("emit-key", DEFAULT_WINDOW, "suppressed line");
        emit_rate_limited("emit-key-2", DEFAULT_WINDOW, "other key line");
        emit_error("error line");
        swap_sink(previous);

        let lines = CAPTURED.lock().unwrap();
        assert_eq!(
            lines.as_slice(),
            &[
                (Level::Warn, "first line".to_string()),
                (Level::Warn, "other key line".to_string()),
                (Level::Error, "error line".to_string()),
            ]
        );
    }

    /// Proof for the prod-visibility fix: with a tracing subscriber installed
    /// (the Engine core worker and mundus-server both install one), the
    /// default sink must route through tracing — a raw eprintln alone only
    /// reaches the inherited stderr and never the JSON log file.
    #[test]
    fn default_sink_routes_to_tracing_when_a_subscriber_is_installed() {
        use tracing_subscriber::fmt::MakeWriter;

        #[derive(Clone, Default)]
        struct SharedBuffer(Arc<Mutex<Vec<u8>>>);

        impl Write for SharedBuffer {
            fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buffer);
                Ok(buffer.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        impl<'a> MakeWriter<'a> for SharedBuffer {
            type Writer = SharedBuffer;

            fn make_writer(&'a self) -> Self::Writer {
                self.clone()
            }
        }

        let buffer = SharedBuffer::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(buffer.clone())
            .with_ansi(false)
            .without_time()
            .with_level(false)
            .with_target(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).unwrap();

        // No sink swap: the default sink must notice the subscriber.
        emit_error("routing-proof-line");

        let captured = String::from_utf8_lossy(&buffer.0.lock().unwrap()).into_owned();
        assert!(
            captured.contains("routing-proof-line"),
            "expected the tracing subscriber to receive the line, got: {captured:?}"
        );
    }
}
