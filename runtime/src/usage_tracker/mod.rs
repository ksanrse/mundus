// Usage tracker module — портированно из services/usage-tracker (Phase E1
// refactor). Запускается как tokio task внутри mundus-engine, пишет
// активность в Mundus Core через MundusCoreHost (in-process), без WS round-trip и без
// отдельного singleton-процесса.
//
// Что этот слой пишет:
//   * `usage.apps.upsert` — приложение при первой встрече за прогон и
//     уточнённый last_seen_at, когда оно перестаёт быть foreground. Один
//     записанный app на приложение, а не на тик.
//   * `usage.spans.upsert` — всё время, компактными интервалами через
//     `usage_timeline`: только тот wall clock, которого у store ещё нет.
//
// Чего этот слой больше не пишет: `usage.sessions.upsert`. Сессия дублировала
// то же время и переписывала `[started_at, now]` целиком на каждом heartbeat,
// поэтому suspend и долгий фокус переписывали историю задним числом.
//
// Когда он просыпается:
//   * событие платформы — смена foreground, lock/unlock, suspend/resume
//     (`windows_events`);
//   * дедлайн idle — `wake` просыпается, когда время без ввода
//     пересекает порог;
//   * резервный poll — safety net на случай пропущенного события.
// На macOS событий платформы нет: смену приложения, блокировку и сон видит
// резервный poll (`macos_capture`).
// Остальное время задача спит: busy loop'а нет ни на одном пути.

#[cfg(target_os = "macos")]
mod macos_capture;

#[cfg(target_os = "windows")]
mod windows_capture;

#[cfg(any(windows, target_os = "macos", test))]
mod usage_timeline;

#[cfg(any(windows, target_os = "macos", test))]
mod signals;
#[cfg(any(windows, target_os = "macos", test))]
mod wake;
#[cfg(target_os = "windows")]
mod windows_events;
#[cfg(target_os = "windows")]
mod windows_media;

#[cfg(any(windows, target_os = "macos"))]
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
#[cfg(any(windows, target_os = "macos"))]
use tokio::task::JoinHandle;

#[cfg(windows)]
use crate::app_index::{
    app::{App, AppKind},
    icons,
};
use crate::mundus_core_host::MundusCoreHost;

#[cfg(target_os = "macos")]
use macos_capture as capture;
#[cfg(target_os = "windows")]
use windows_capture as capture;
#[cfg(target_os = "windows")]
use windows_events::{is_workstation_locked, PlatformSignals};

#[cfg(target_os = "macos")]
use macos_capture::is_workstation_locked;

#[cfg(any(windows, target_os = "macos"))]
use capture::{
    capture_foreground_window_with_diagnostics, ForegroundWindowSample, ProcessProbeDiagnostics,
    PLATFORM,
};
#[cfg(any(windows, target_os = "macos"))]
use signals::{needs_desktop_lock_probe, Attribution, TrackerEvent};
#[cfg(any(windows, target_os = "macos"))]
use usage_timeline::{UsageTimeline, UsageTimelineKey};
#[cfg(any(windows, target_os = "macos"))]
use wake::{next_wake, IdleState};

/// macOS has no event pump yet: the fallback poll observes every switch, lock
/// and sleep, within one poll interval.
#[cfg(target_os = "macos")]
struct PlatformSignals;

#[cfg(target_os = "macos")]
impl PlatformSignals {
    fn take(&self) -> Vec<TrackerEvent> {
        Vec::new()
    }

    async fn changed(&self) {
        std::future::pending().await
    }

    fn is_running(&self) -> bool {
        false
    }

    fn notifies_lock(&self) -> bool {
        false
    }
}

const TRACKER_DEVICE_ID_KEY: &str = "usage_tracker.device_id";
const DEFAULT_POLL_MS: u64 = 5_000;
const DEFAULT_IDLE_SECS: u64 = 180;
const WINDOW_TITLE_STABILITY_MS: i64 = 10_000;
/// Poll while the user is away or the machine is asleep. No time can be
/// attributed then, so the poll only has to notice a missed unlock or resume —
/// it is a safety net, not a source of detail.
const AWAY_POLL_INTERVAL: Duration = Duration::from_secs(30);
const DIAGNOSTICS_LOG_INTERVAL: Duration = Duration::from_secs(60);

/// Дефолтный blocklist для privacy. Match — case-insensitive substring в
/// process name или window title. Если sample матчится — он не пишется в БД
/// (ни tracked_app, ни span). Юзер не увидит password manager'ы в Dashboard.
const DEFAULT_EXCLUDE_PATTERNS: &[&str] = &[
    "1password",
    "keepass",
    "bitwarden",
    "lastpass",
    "password",
    "credential",
];

/// Конфиг tracker'а. `from_env()` читает те же ENV-ключи, что и старый standalone
/// usage-tracker, чтобы операционные привычки и smoke-тесты не сломались.
#[derive(Debug, Clone)]
pub struct UsageTrackerOpts {
    pub poll_interval: Duration,
    pub idle_threshold: Duration,
    pub icon_cache_dir: Option<PathBuf>,
    /// Lowercased substrings; sample матчится если ЛЮБОЙ из паттернов входит
    /// в process_name ИЛИ в window title. Дефолт — DEFAULT_EXCLUDE_PATTERNS.
    pub exclude_patterns: Vec<String>,
}

/// How long the tracker may go without a successful store write while the
/// desktop is active before the watchdog flags it. Five minutes is well past
/// the 60s heartbeat and the 2s tail flush, so only a genuinely stuck
/// collection path trips it — not a suspend or a locked screen.
pub const WATCHDOG_STALL_SECS: u64 = 5 * 60;

#[derive(Debug, Default)]
pub struct UsageTrackerDiagnosticsState {
    configured_enabled: AtomicBool,
    running: AtomicBool,
    tick_p95_ms: AtomicU64,
    events_available: AtomicBool,
    attribution_paused: AtomicBool,
    idle: AtomicBool,
    media_playing: AtomicBool,
    /// Unix time of the last successful store write. Zero means no write yet.
    last_persist_unix: AtomicU64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct UsageTrackerDiagnosticsSnapshot {
    pub configured_enabled: bool,
    pub running: bool,
    pub status: String,
    pub tick_p95_ms: u64,
    /// The platform event pump is alive. False means the fallback poll alone.
    pub events_available: bool,
    /// Locked or asleep: no time is attributed while this is true.
    pub attribution_paused: bool,
    pub idle: bool,
    /// The foreground app renders audible audio: a video is watched without
    /// input, so the span stays out of idle.
    pub media_playing: bool,
    /// Watchdog: the tracker is running, the desktop is active, but nothing
    /// has reached the store for [`WATCHDOG_STALL_SECS`]. The collection path
    /// is stuck and the gap will show as missing time.
    pub stalled: bool,
    /// Unix time of the last successful store write, for diagnostics.
    pub last_persist_unix: u64,
}

/// One tick's diagnostics, as the state struct stores it.
#[derive(Debug, Clone, Copy, Default)]
pub struct TickDiagnostics {
    pub tick_p95_ms: u64,
    pub events_available: bool,
    pub attribution_paused: bool,
    pub idle: bool,
    pub media_playing: bool,
}

impl UsageTrackerDiagnosticsState {
    pub fn configure(&self, enabled: bool) {
        self.configured_enabled.store(enabled, Ordering::SeqCst);
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn mark_running(&self) {
        self.running.store(true, Ordering::SeqCst);
        // A fresh start gets a grace period: the watchdog counts from here
        // until the first successful write, not from the epoch.
        let now = chrono::Utc::now().timestamp().max(0) as u64;
        self.last_persist_unix.store(now, Ordering::SeqCst);
    }

    pub fn mark_stopped(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// Record that a fragment reached the store. The watchdog reads this to
    /// tell a healthy tracker from a stuck one.
    pub fn mark_persisted(&self, now_unix: i64) {
        if now_unix > 0 {
            self.last_persist_unix
                .store(now_unix as u64, Ordering::SeqCst);
        }
    }

    pub fn observe(&self, tick: TickDiagnostics) {
        self.tick_p95_ms.store(tick.tick_p95_ms, Ordering::SeqCst);
        self.events_available
            .store(tick.events_available, Ordering::SeqCst);
        self.attribution_paused
            .store(tick.attribution_paused, Ordering::SeqCst);
        self.idle.store(tick.idle, Ordering::SeqCst);
        self.media_playing
            .store(tick.media_playing, Ordering::SeqCst);
    }

    pub fn snapshot(&self) -> UsageTrackerDiagnosticsSnapshot {
        let configured_enabled = self.configured_enabled.load(Ordering::SeqCst);
        let running = self.running.load(Ordering::SeqCst);
        let attribution_paused = self.attribution_paused.load(Ordering::SeqCst);
        let last_persist_unix = self.last_persist_unix.load(Ordering::SeqCst);
        let now_unix = chrono::Utc::now().timestamp().max(0) as u64;
        // The watchdog only fires when collection should be writing: the
        // tracker is running, the desktop is not locked or asleep, and the
        // last successful write is older than the stall threshold. A tracker
        // that has never written (last_persist_unix == 0) and has been
        // running past the threshold is stalled too.
        let stalled = running
            && !attribution_paused
            && now_unix.saturating_sub(last_persist_unix) > WATCHDOG_STALL_SECS;
        UsageTrackerDiagnosticsSnapshot {
            configured_enabled,
            running,
            status: if !configured_enabled {
                "disabled".to_string()
            } else if running {
                "running".to_string()
            } else {
                "starting".to_string()
            },
            tick_p95_ms: self.tick_p95_ms.load(Ordering::SeqCst),
            events_available: self.events_available.load(Ordering::SeqCst),
            attribution_paused,
            idle: self.idle.load(Ordering::SeqCst),
            media_playing: self.media_playing.load(Ordering::SeqCst),
            stalled,
            last_persist_unix,
        }
    }
}

impl Default for UsageTrackerOpts {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_millis(DEFAULT_POLL_MS),
            idle_threshold: Duration::from_secs(DEFAULT_IDLE_SECS),
            icon_cache_dir: None,
            exclude_patterns: DEFAULT_EXCLUDE_PATTERNS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

impl UsageTrackerOpts {
    pub fn from_env() -> Self {
        let poll_ms = std::env::var("USAGE_TRACKER_POLL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(DEFAULT_POLL_MS);
        let idle_secs = std::env::var("USAGE_TRACKER_IDLE_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(DEFAULT_IDLE_SECS);
        // MUNDUS_USAGE_TRACKER_EXCLUDE_EXTRA — comma-separated user добавки
        // поверх дефолтного списка. Пустая строка / отсутствие = только дефолт.
        let mut excludes: Vec<String> = DEFAULT_EXCLUDE_PATTERNS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if let Ok(extra) = std::env::var("MUNDUS_USAGE_TRACKER_EXCLUDE_EXTRA") {
            for token in extra.split(',') {
                let trimmed = token.trim().to_lowercase();
                if !trimmed.is_empty() && !excludes.contains(&trimmed) {
                    excludes.push(trimmed);
                }
            }
        }
        Self {
            poll_interval: Duration::from_millis(poll_ms),
            idle_threshold: Duration::from_secs(idle_secs),
            icon_cache_dir: None,
            exclude_patterns: excludes,
        }
    }

    pub fn with_icon_cache_dir(mut self, icon_cache_dir: PathBuf) -> Self {
        self.icon_cache_dir = Some(icon_cache_dir);
        self
    }

    fn matches_exclude(&self, process_name: &str, window_title: Option<&str>) -> bool {
        let proc_lower = process_name.to_lowercase();
        let title_lower = window_title.map(|t| t.to_lowercase());
        for pat in &self.exclude_patterns {
            if proc_lower.contains(pat) {
                return true;
            }
            if let Some(t) = &title_lower {
                if t.contains(pat) {
                    return true;
                }
            }
        }
        false
    }
}

/// System processes never belong in the activity list: the shell, service and
/// terminal hosts read as junk rows («Microsoft Windows Operating System» is
/// the kernel image's own ProductName, «Windows Terminal Host» is the console
/// host). An exe under `C:\Windows\` is system by path; the rest are known
/// system process names. UWP apps live under `WindowsApps`, not `C:\Windows`,
/// so they keep their rows.
fn is_system_sample(process_name: &str, exe_path: &str) -> bool {
    const SYSTEM_PROCESSES: &[&str] = &[
        "svchost.exe",
        "csrss.exe",
        "wininit.exe",
        "winlogon.exe",
        "services.exe",
        "lsass.exe",
        "smss.exe",
        "dwm.exe",
        "conhost.exe",
        "openconsole.exe",
        "sihost.exe",
        "ctfmon.exe",
        "runtimebroker.exe",
        "shellexperiencehost.exe",
        "startmenuexperiencehost.exe",
        "searchhost.exe",
        "searchindexer.exe",
        "textinputhost.exe",
        "taskhostw.exe",
        "dllhost.exe",
        "ntoskrnl.exe",
        "system",
        "registry",
        "memory compression",
        // macOS: owners of windows that cover the desktop without being apps.
        "loginwindow",
        "screensaverengine",
        "securityagent",
        "usernotificationcenter",
        "notificationcenter",
        "controlcenter",
        "windowmanager",
        "dock",
    ];
    let name = process_name.trim().to_ascii_lowercase();
    if SYSTEM_PROCESSES.contains(&name.as_str()) {
        return true;
    }
    let path = exe_path.trim().replace('/', "\\").to_ascii_lowercase();
    path.starts_with("c:\\windows\\")
}

/// How long the engine waits for the tracker to flush its tail on shutdown
/// before proceeding. The flush is a few small writes; five seconds is far
/// past what a healthy store needs and bounds a wedged one.
#[cfg(any(windows, target_os = "macos"))]
const SHUTDOWN_FLUSH_TIMEOUT: Duration = Duration::from_secs(5);

/// A running usage tracker. Dropping the handle detaches the task (fire-and-
/// forget); calling [`UsageTrackerHandle::shutdown`] asks the tracker to
/// flush its tail journal and close the open interval before the process
/// exits, so a restart leaves no unexplained hole.
#[cfg(any(windows, target_os = "macos"))]
pub struct UsageTrackerHandle {
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    task: JoinHandle<()>,
}

#[cfg(any(windows, target_os = "macos"))]
impl UsageTrackerHandle {
    /// Signal the tracker to flush and stop, and wait for it to finish.
    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = tokio::time::timeout(SHUTDOWN_FLUSH_TIMEOUT, self.task).await;
    }
}

/// Запустить usage-tracker в фоне. Возвращает handle, который никогда не
/// resolve'ится при штатной работе (loop бесконечный). Caller может drop'нуть
/// handle если хочет fire-and-forget, или вызвать `shutdown()` для graceful
/// остановки с flush'ем tail journal'а.
#[cfg(any(windows, target_os = "macos"))]
pub fn spawn(
    mundus_core: Arc<MundusCoreHost>,
    opts: UsageTrackerOpts,
    diagnostics: Arc<UsageTrackerDiagnosticsState>,
) -> UsageTrackerHandle {
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let task = tokio::spawn(async move {
        let mut shutdown_rx = shutdown_rx;
        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            match run(
                Arc::clone(&mundus_core),
                opts.clone(),
                diagnostics.clone(),
                shutdown_rx.clone(),
            )
            .await
            {
                Ok(()) => break,
                Err(e) => {
                    eprintln!("[usage-tracker] loop crashed, restarting in 5s: {e}");
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs(5)) => {}
                        _ = shutdown_rx.changed() => break,
                    }
                }
            }
        }
    });
    UsageTrackerHandle { shutdown_tx, task }
}

#[cfg(not(any(windows, target_os = "macos")))]
pub struct UsageTrackerHandle;

#[cfg(not(any(windows, target_os = "macos")))]
impl UsageTrackerHandle {
    pub async fn shutdown(self) {}
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn spawn(
    _mundus_core: Arc<MundusCoreHost>,
    _opts: UsageTrackerOpts,
    _diagnostics: Arc<UsageTrackerDiagnosticsState>,
) -> UsageTrackerHandle {
    eprintln!("[usage-tracker] not implemented on this platform");
    UsageTrackerHandle
}

#[cfg(any(windows, target_os = "macos"))]
async fn run(
    mundus_core: Arc<MundusCoreHost>,
    opts: UsageTrackerOpts,
    diagnostics_state: Arc<UsageTrackerDiagnosticsState>,
    mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
) -> Result<(), String> {
    let identity = TrackerIdentity {
        device_id: load_or_create_tracker_device_id(&mundus_core).await?,
        device_name: resolve_device_name(),
    };
    eprintln!(
        "[usage-tracker] started: device_id={} device_name={:?}",
        identity.device_id, identity.device_name
    );

    #[cfg(windows)]
    let signals = match PlatformSignals::start().await {
        Ok(signals) => Some(signals),
        Err(error) => {
            eprintln!("[usage-tracker] window events unavailable, fallback poll only: {error}");
            None
        }
    };
    #[cfg(target_os = "macos")]
    let signals: Option<PlatformSignals> = None;

    Tracker {
        timeline: UsageTimeline::new(opts.poll_interval).with_gap_markers(),
        mundus_core,
        opts,
        identity,
        signals,
        attribution: Attribution::starting(is_workstation_locked()),
        foreground: None,
        first_seen: HashMap::new(),
        registered: HashSet::new(),
        diagnostics: UsageTrackerDiagnostics::new(diagnostics_state),
        previous_tick: std::time::Instant::now(),
        media_error_logged: false,
    }
    .run(&mut shutdown_rx)
    .await
}

/// One foreground observation cycle. Holds everything the tick mutates, so the
/// loop is a tick followed by a sleep instead of a block of locals.
#[cfg(any(windows, target_os = "macos"))]
struct Tracker {
    mundus_core: Arc<MundusCoreHost>,
    opts: UsageTrackerOpts,
    identity: TrackerIdentity,
    timeline: UsageTimeline,
    signals: Option<PlatformSignals>,
    /// Whether time may be attributed at all: locked or asleep pauses it.
    attribution: Attribution,
    /// The foreground state the current span is keyed by.
    foreground: Option<ActiveSession>,
    first_seen: HashMap<String, String>,
    /// Apps already registered with `usage.apps.upsert` during this run.
    registered: HashSet<String>,
    diagnostics: UsageTrackerDiagnostics,
    previous_tick: std::time::Instant,
    media_error_logged: bool,
}

#[cfg(any(windows, target_os = "macos"))]
impl Tracker {
    async fn run(
        mut self,
        shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), String> {
        loop {
            if *shutdown_rx.borrow() {
                self.shutdown().await;
                return Ok(());
            }
            let idle = self.tick().await;
            if self.wait_for_next_wake(idle, shutdown_rx).await {
                self.shutdown().await;
                return Ok(());
            }
        }
    }

    /// Flush the tail journal and close the open interval before the process
    /// exits, so a restart leaves no unexplained hole in the activity page.
    async fn shutdown(&mut self) {
        let now = chrono::Utc::now();
        let now_unix = now.timestamp();
        let updated_at = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        eprintln!("[usage-tracker] shutdown: flushing tail journal");
        self.timeline
            .shutdown(&self.mundus_core, &self.identity, now_unix, &updated_at)
            .await;
        self.diagnostics.state.mark_stopped();
    }

    /// Wake up on the next platform event, the next idle boundary, the
    /// fallback poll or the shutdown signal — whichever comes first. Returns
    /// true when the shutdown signal fired.
    async fn wait_for_next_wake(
        &self,
        idle: IdleState,
        shutdown_rx: &mut tokio::sync::watch::Receiver<bool>,
    ) -> bool {
        let paused = self.attribution.is_paused();
        let fallback = if paused {
            self.opts.poll_interval.max(AWAY_POLL_INTERVAL)
        } else {
            self.opts.poll_interval
        };
        let becomes_idle_in = if paused {
            None
        } else {
            idle.becomes_idle_in(self.opts.idle_threshold)
        };
        let deadline = tokio::time::Instant::from_std(next_wake(
            std::time::Instant::now(),
            fallback,
            becomes_idle_in,
        ));

        match self.signals.as_ref() {
            // A `Notify` permit lost while the timer wins is harmless: the
            // pending bits are only cleared by the next tick, and the deadline
            // is at most one fallback poll away.
            Some(signals) => {
                tokio::select! {
                    () = signals.changed() => false,
                    () = tokio::time::sleep_until(deadline) => false,
                    _ = shutdown_rx.changed() => true,
                }
            }
            None => {
                tokio::select! {
                    () = tokio::time::sleep_until(deadline) => false,
                    _ = shutdown_rx.changed() => true,
                }
            }
        }
    }

    /// One observation: apply what the platform reported, read the foreground
    /// app, and hand this tick's window to the timeline.
    async fn tick(&mut self) -> IdleState {
        let tick_started = std::time::Instant::now();
        let elapsed_ms = capped_tick_delta_ms(
            tick_started.saturating_duration_since(self.previous_tick),
            self.opts.poll_interval,
        );
        self.previous_tick = tick_started;

        self.drain_events();

        let captured_now = chrono::Utc::now();
        let captured_at = captured_now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let captured_at_unix = captured_now.timestamp();
        let idle = IdleState::current().unwrap_or_default();
        let paused = self.attribution.is_paused();

        // Nothing is captured while away or asleep: whatever window is left
        // behind belongs to nobody, and probing it would only burn CPU.
        let probe = if paused {
            TickProbe::skipped()
        } else {
            probe_foreground(self.opts.idle_threshold).await
        };
        let media_playing = self.media_playing(probe.media);
        // Privacy filter — password manager'ы и подобные не пишем в БД. Такой
        // sample ведёт себя как «нет foreground окна». Системные процессы —
        // туда же: shell, service и console hosts не являются приложениями
        // пользователя и не должны занимать строки в активности.
        let sample = probe.sample.filter(|sample| {
            !self
                .opts
                .matches_exclude(&sample.process_name, sample.window_title.as_deref())
                && !is_system_sample(&sample.process_name, &sample.exe_path)
        });

        if paused {
            self.foreground = None;
        } else if let Some(sample) = sample {
            let idle = effective_idle(sample.is_idle, media_playing);
            match self.foreground.take() {
                Some(mut session) if session.tracks(&sample) => {
                    session.observe(&sample, &captured_at, elapsed_ms, idle);
                    self.foreground = Some(session);
                }
                previous => {
                    // The app that just lost the foreground keeps a truthful
                    // last_seen_at: one write per switch, not per tick.
                    if let Some(session) = previous {
                        if let Err(error) = persist_tracked_app(
                            &self.mundus_core,
                            &session.tracked_app,
                            &self.identity.device_id,
                        )
                        .await
                        {
                            eprintln!("[usage-tracker] refresh tracked app failed: {error}");
                        }
                    }
                    let opened = self
                        .open_foreground(sample, captured_at.clone(), idle)
                        .await;
                    self.foreground = Some(opened);
                }
            }
        } else {
            self.foreground = None;
        }

        let current = self.foreground.as_ref().map(UsageTimelineKey::from_session);
        match self
            .timeline
            .record_tick(
                &self.mundus_core,
                &self.identity,
                current,
                captured_at_unix,
                &captured_at,
            )
            .await
        {
            Ok(()) => self.diagnostics.state.mark_persisted(captured_at_unix),
            Err(error) => {
                eprintln!("[usage-tracker] persist compact usage span failed: {error}");
            }
        }

        let tick_ms = tick_started.elapsed().as_millis().min(i64::MAX as u128) as i64;
        let diagnostics = TickDiagnostics {
            tick_p95_ms: 0,
            events_available: self.signals.as_ref().is_some_and(|s| s.is_running()),
            attribution_paused: paused,
            idle: idle.is_idle(self.opts.idle_threshold),
            media_playing,
        };
        self.diagnostics.observe(
            tick_ms,
            diagnostics,
            self.attribution.reason(),
            probe.diagnostics,
        );
        idle
    }

    /// Applies the platform events collected since the previous tick.
    ///
    /// Each axis arrives as its last transition, so the tick applies the state
    /// the machine ended in: a suspend and a resume inside one tick leave
    /// attribution running, and an unlock that is locked again before the tick
    /// leaves it paused.
    fn drain_events(&mut self) {
        let events = self
            .signals
            .as_ref()
            .map(PlatformSignals::take)
            .unwrap_or_default();
        for event in &events {
            // Both edges can arrive before a single tick. The last signal
            // restores attribution but cannot establish time spent away.
            if matches!(event, TrackerEvent::Resumed | TrackerEvent::SessionUnlocked) {
                self.timeline.interrupt();
            }
            self.attribution.apply(*event);
        }

        let pump_alive = self
            .signals
            .as_ref()
            .is_some_and(PlatformSignals::is_running);
        if !pump_alive {
            // A pump that died never reports the matching unlock or resume: its
            // state is a guess, and a tracker stuck paused records nothing at
            // all. Attribution wins over a dead witness, and the desktop query
            // is the only lock witness left.
            self.attribution.apply(TrackerEvent::Resumed);
            self.attribution.reconcile_locked(is_workstation_locked());
            return;
        }
        // Without the session notification no lock event ever arrives, so the
        // desktop is asked every tick — otherwise a lock goes unnoticed and a
        // missed unlock leaves the tracker paused forever.
        let lock_events = self
            .signals
            .as_ref()
            .is_some_and(PlatformSignals::notifies_lock);
        // Even a registered pump can miss an unlock. Verify on the next
        // fallback tick, never on the tick that just received a lock.
        if needs_desktop_lock_probe(&events, lock_events && !self.attribution.is_paused()) {
            self.attribution.reconcile_locked(is_workstation_locked());
        }
    }

    fn media_playing(&mut self, media: Result<bool, String>) -> bool {
        match media {
            Ok(playing) => {
                self.media_error_logged = false;
                playing
            }
            Err(error) => {
                if !self.media_error_logged {
                    self.media_error_logged = true;
                    eprintln!("[usage-tracker] media signal unavailable: {error}");
                }
                false
            }
        }
    }

    /// Registers a newly seen app once and builds the state its spans are keyed
    /// by.
    async fn open_foreground(
        &mut self,
        sample: ForegroundWindowSample,
        captured_at: String,
        idle: bool,
    ) -> ActiveSession {
        let first_seen_at = self
            .first_seen
            .entry(sample.tracked_app_id.clone())
            .or_insert_with(|| captured_at.clone())
            .clone();
        let tracked_app = TrackedAppFields {
            id: sample.tracked_app_id.clone(),
            platform: PLATFORM.to_string(),
            exe_path: sample.exe_path.clone(),
            normalized_exe_path: sample.normalized_exe_path.clone(),
            process_name: sample.process_name.clone(),
            display_name: resolve_display_name(
                &sample.exe_path,
                &sample.process_name,
                sample.window_title.as_deref(),
            )
            .await,
            icon_ref: resolve_icon_ref(&sample, self.opts.icon_cache_dir.clone()).await,
            first_seen_at,
            last_seen_at: captured_at.clone(),
        };

        if self.registered.insert(tracked_app.id.clone()) {
            if let Err(error) =
                persist_tracked_app(&self.mundus_core, &tracked_app, &self.identity.device_id).await
            {
                eprintln!("[usage-tracker] register tracked app failed: {error}");
                // Retry on the next sighting instead of losing the app.
                self.registered.remove(&tracked_app.id);
            }
        }

        ActiveSession {
            window_title: sample.window_title.clone(),
            persisted_window_title: sample.window_title,
            pending_window_title: None,
            current_is_idle: idle,
            current_is_private: sample.is_private,
            tracked_app,
        }
    }
}

/// Per-tick attribution cap. `delta_ms` is the real elapsed time since the
/// previous tick; on a stall (sleep, hibernate, debugger pause) the full gap
/// would be credited to every tracked session — and to whatever window
/// happened to stay focused. Ticks land at ~poll_interval, so 4× poll (with a
/// 60s floor) covers scheduling jitter without letting a stall mint phantom
/// hours.
fn maximum_tick_gap(poll_interval: Duration) -> Duration {
    poll_interval.saturating_mul(4).max(Duration::from_secs(60))
}

fn capped_tick_delta_ms(elapsed: Duration, poll_interval: Duration) -> i64 {
    if elapsed > maximum_tick_gap(poll_interval) {
        return 0;
    }
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

/// A playing video is a used window even though the keyboard is untouched, so
/// the span's idle flag follows the media signal rather than input alone. Any
/// other combination keeps the input reading: media never invents focus.
fn effective_idle(idle: bool, media_playing: bool) -> bool {
    idle && !media_playing
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug)]
struct TickProbe {
    sample: Option<ForegroundWindowSample>,
    diagnostics: ProcessProbeDiagnostics,
    media: Result<bool, String>,
}

#[cfg(any(windows, target_os = "macos"))]
impl TickProbe {
    /// Nothing observed: the user is away or the machine is asleep.
    fn skipped() -> Self {
        Self {
            sample: None,
            diagnostics: ProcessProbeDiagnostics::default(),
            media: Ok(false),
        }
    }
}

#[cfg(any(windows, target_os = "macos"))]
async fn probe_foreground(idle_threshold: Duration) -> TickProbe {
    match tokio::task::spawn_blocking(move || {
        let mut diagnostics = ProcessProbeDiagnostics::default();
        let sample =
            match capture_foreground_window_with_diagnostics(idle_threshold, &mut diagnostics) {
                Ok(sample) => sample,
                Err(error) => {
                    eprintln!("[usage-tracker] capture failed: {error}");
                    None
                }
            };
        // Same app, so the audio session probe runs against the window that is
        // actually in front; without a foreground window there is nothing to
        // attribute the playback to.
        #[cfg(windows)]
        let media = match sample.as_ref() {
            Some(sample) => windows_media::playing_for(sample),
            None => Ok(false),
        };
        // No playback signal on macOS: a watched video turns idle.
        #[cfg(target_os = "macos")]
        let media = Ok(false);
        TickProbe {
            sample,
            diagnostics,
            media,
        }
    })
    .await
    {
        Ok(probe) => probe,
        Err(error) => TickProbe {
            sample: None,
            diagnostics: ProcessProbeDiagnostics::default(),
            media: Err(format!("probe cancelled: {error}")),
        },
    }
}

#[derive(Debug, Clone)]
struct TrackerIdentity {
    device_id: String,
    device_name: String,
}

/// The foreground state a usage span is keyed by.
///
/// `UsageTimelineKey::from_session` reads this type, so these field names and
/// meanings are the timeline's input contract: one app id, the title the store
/// may show, and the two flags. The time itself lives in the timeline.
#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug, Clone)]
struct ActiveSession {
    tracked_app: TrackedAppFields,
    window_title: Option<String>,
    persisted_window_title: Option<String>,
    pending_window_title: Option<PendingWindowTitle>,
    current_is_idle: bool,
    current_is_private: bool,
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug, Clone)]
struct PendingWindowTitle {
    title: Option<String>,
    first_seen_at: String,
    stable_ms: i64,
}

/// Локальный snapshot полей TrackedApp. Не используем kernel::types::TrackedApp
/// напрямую чтобы не плодить дублирующий type-import — JSON envelope build'ится
/// руками (тот же shape что у RPC operation `upsert_tracked_app`).
#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug, Clone)]
struct TrackedAppFields {
    id: String,
    platform: String,
    exe_path: String,
    normalized_exe_path: String,
    process_name: String,
    display_name: Option<String>,
    icon_ref: Option<String>,
    first_seen_at: String,
    last_seen_at: String,
}

#[cfg(any(windows, target_os = "macos"))]
impl ActiveSession {
    fn tracks(&self, sample: &ForegroundWindowSample) -> bool {
        self.tracked_app.id == sample.tracked_app_id
    }

    /// Applies this sighting. `idle` is already the effective idle, so a playing
    /// video keeps the span out of idle and lets its title settle.
    fn observe(
        &mut self,
        sample: &ForegroundWindowSample,
        captured_at: &str,
        elapsed_ms: i64,
        idle: bool,
    ) {
        self.tracked_app.last_seen_at = captured_at.to_string();
        self.current_is_idle = idle;
        self.current_is_private = sample.is_private;
        if self
            .observe_window_title(
                sample.window_title.clone(),
                captured_at.to_string(),
                elapsed_ms,
                idle,
                sample.is_private,
            )
            .is_some()
        {
            self.mark_window_title_persisted();
        }
    }

    fn observe_window_title(
        &mut self,
        title: Option<String>,
        captured_at: String,
        elapsed_ms: i64,
        is_idle: bool,
        is_private: bool,
    ) -> Option<String> {
        self.window_title = title.clone();
        if is_private {
            if title == self.persisted_window_title {
                self.pending_window_title = None;
                return None;
            }
            self.persisted_window_title = title;
            self.pending_window_title = None;
            return Some(captured_at);
        }
        if is_idle || title == self.persisted_window_title {
            self.pending_window_title = None;
            return None;
        }

        match self.pending_window_title.as_mut() {
            Some(pending) if pending.title == title => {
                pending.stable_ms = pending.stable_ms.saturating_add(elapsed_ms.max(0));
                if pending.stable_ms < WINDOW_TITLE_STABILITY_MS {
                    return None;
                }
                Some(pending.first_seen_at.clone())
            }
            _ => {
                self.pending_window_title = Some(PendingWindowTitle {
                    title,
                    first_seen_at: captured_at,
                    stable_ms: 0,
                });
                None
            }
        }
    }

    fn mark_window_title_persisted(&mut self) {
        self.persisted_window_title = self.window_title.clone();
        self.pending_window_title = None;
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[derive(Debug)]
struct UsageTrackerDiagnostics {
    state: Arc<UsageTrackerDiagnosticsState>,
    last_log_at: Option<std::time::Instant>,
    tick_ms_samples: Vec<i64>,
}

#[cfg(any(windows, target_os = "macos"))]
impl UsageTrackerDiagnostics {
    fn new(state: Arc<UsageTrackerDiagnosticsState>) -> Self {
        Self {
            state,
            last_log_at: None,
            tick_ms_samples: Vec::new(),
        }
    }

    fn observe(
        &mut self,
        tick_ms: i64,
        mut tick: TickDiagnostics,
        attribution_reason: &str,
        probe: ProcessProbeDiagnostics,
    ) {
        let now = std::time::Instant::now();
        self.tick_ms_samples.push(tick_ms.max(0));
        let should_log = self
            .last_log_at
            .map(|last| last.elapsed() >= DIAGNOSTICS_LOG_INTERVAL)
            .unwrap_or(true);
        if !should_log {
            return;
        }

        tick.tick_p95_ms = percentile(&mut self.tick_ms_samples, 95).max(0) as u64;
        self.state.observe(tick);
        eprintln!(
            "[usage-tracker] diagnostics usage_tracker.tick_ms={} usage_tracker.tick_ms.p95={} \
                 usage_tracker.events_available={} usage_tracker.attribution={} \
                 usage_tracker.idle={} usage_tracker.media_playing={} \
                 usage_tracker.process_path_queries_per_tick={}",
            tick_ms,
            tick.tick_p95_ms,
            tick.events_available,
            attribution_reason,
            tick.idle,
            tick.media_playing,
            probe.process_path_queries,
        );
        self.last_log_at = Some(now);
        self.tick_ms_samples.clear();
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn percentile(samples: &mut [i64], percentile: usize) -> i64 {
    if samples.is_empty() {
        return 0;
    }
    samples.sort_unstable();
    let rank = ((samples.len() - 1) * percentile) / 100;
    samples[rank]
}

// ----- Mundus Core access helpers (через MundusCoreHost) -----

async fn mundus_core_request(
    mundus_core: &Arc<MundusCoreHost>,
    op: &str,
    params: Value,
) -> Result<Value, String> {
    let resp = mundus_core
        .request(op, params)
        .await
        .map_err(|e| format!("mundus_core_host {op}: {e}"))?;
    if !resp.ok {
        return Err(format!(
            "mundus_core_host {op}: {}",
            resp.error.unwrap_or_else(|| "unknown error".to_string())
        ));
    }
    Ok(resp.data)
}

async fn load_or_create_tracker_device_id(
    mundus_core: &Arc<MundusCoreHost>,
) -> Result<String, String> {
    let existing = mundus_core_request(
        mundus_core,
        "kv.get",
        json!({ "key": TRACKER_DEVICE_ID_KEY }),
    )
    .await?;
    if let Some(value) = existing.as_str() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }

    let generated = format!("usage-tracker-{}", new_uuid_simple());
    mundus_core_request(
        mundus_core,
        "kv.set",
        json!({ "key": TRACKER_DEVICE_ID_KEY, "value": generated }),
    )
    .await?;
    Ok(generated)
}

#[cfg(any(windows, target_os = "macos"))]
async fn persist_tracked_app(
    mundus_core: &Arc<MundusCoreHost>,
    tracked_app: &TrackedAppFields,
    device_id: &str,
) -> Result<(), String> {
    let payload = json!({
        "id": tracked_app.id,
        "platform": tracked_app.platform,
        "exePath": tracked_app.exe_path,
        "normalizedExePath": tracked_app.normalized_exe_path,
        "processName": tracked_app.process_name,
        "displayName": tracked_app.display_name,
        "iconRef": tracked_app.icon_ref,
        "firstSeenAt": tracked_app.first_seen_at,
        "lastSeenAt": tracked_app.last_seen_at,
    });
    mundus_core_request(
        mundus_core,
        "usage.apps.upsert",
        json!({ "tracked_app": payload, "device_id": device_id }),
    )
    .await
    .map(|_| ())
}

// ----- utils -----

#[cfg(target_os = "macos")]
async fn resolve_icon_ref(
    _sample: &ForegroundWindowSample,
    _icon_cache_dir: Option<PathBuf>,
) -> Option<String> {
    None
}

#[cfg(windows)]
async fn resolve_icon_ref(
    sample: &ForegroundWindowSample,
    icon_cache_dir: Option<PathBuf>,
) -> Option<String> {
    let icon_cache_dir = icon_cache_dir?;
    let app = App {
        id: sample.tracked_app_id.clone(),
        name: sample
            .window_title
            .clone()
            .unwrap_or_else(|| sample.process_name.clone()),
        exec_path: sample.exe_path.clone(),
        icon_path: None,
        icon_source: None,
        kind: AppKind::Win32,
        source: "usage_tracker".to_string(),
        mtime: 0,
    };

    tokio::task::spawn_blocking(move || icons::ensure_icon(&icon_cache_dir, &app).ok())
        .await
        .ok()
        .flatten()
}

#[cfg(target_os = "macos")]
fn resolve_device_name() -> String {
    crate::device_name::system_device_name()
}

#[cfg(not(target_os = "macos"))]
fn resolve_device_name() -> String {
    std::env::var("MUNDUS_DEVICE_NAME")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "Windows Device".to_string())
}

/// Display name comes from the exe version resource (FileDescription →
/// ProductName → file stem). When the exe carries no version resource at all —
/// game clients like `Client-Win64-Shipping.exe` often do — the window title
/// is the product's own name, and for a non-browser it is not private (the
/// privacy filter above only rewrites browser titles). A browser never gets
/// here: its exe always has a version resource.
#[cfg(target_os = "macos")]
async fn resolve_display_name(
    exe_path: &str,
    _process_name: &str,
    _window_title: Option<&str>,
) -> Option<String> {
    macos_capture::app_name(exe_path)
}

#[cfg(windows)]
async fn resolve_display_name(
    exe_path: &str,
    process_name: &str,
    window_title: Option<&str>,
) -> Option<String> {
    let path = exe_path.to_string();
    let versioned =
        tokio::task::spawn_blocking(move || crate::app_index::exe_info::exe_version_name(&path))
            .await
            .ok()
            .flatten();
    if versioned.is_some() {
        return versioned;
    }
    let from_title = window_title.map(str::trim).filter(|title| {
        !title.is_empty()
            && title.chars().count() <= 64
            && !windows_capture::is_supported_browser(process_name)
    });
    if from_title.is_some() {
        return from_title.map(str::to_string);
    }
    std::path::Path::new(process_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .map(|value| value.to_string())
}

/// Stable app id from the executable path, the same scheme as on Windows.
#[cfg(target_os = "macos")]
fn tracked_app_id_for(exe_path: &str) -> String {
    use sha2::{Digest, Sha256};
    let canonical = domain::app_identity::canonical_app_key(exe_path, "");
    format!(
        "{:x}",
        Sha256::digest(format!("{PLATFORM}:{canonical}").as_bytes())
    )
}

fn new_uuid_simple() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_distinguish_disabled_from_running() {
        let state = UsageTrackerDiagnosticsState::default();
        assert_eq!(state.snapshot().status, "disabled");
        state.configure(true);
        assert_eq!(state.snapshot().status, "starting");
        state.mark_running();
        assert_eq!(state.snapshot().status, "running");
        state.configure(false);
        assert_eq!(state.snapshot().status, "disabled");
    }

    #[test]
    fn opts_from_env_uses_defaults_when_unset() {
        std::env::remove_var("USAGE_TRACKER_POLL_MS");
        std::env::remove_var("USAGE_TRACKER_IDLE_SECS");
        std::env::remove_var("MUNDUS_USAGE_TRACKER_EXCLUDE_EXTRA");
        let opts = UsageTrackerOpts::from_env();
        assert_eq!(opts.poll_interval, Duration::from_millis(DEFAULT_POLL_MS));
        assert_eq!(opts.idle_threshold, Duration::from_secs(DEFAULT_IDLE_SECS));
        assert!(opts.exclude_patterns.iter().any(|p| p == "1password"));
    }

    #[test]
    fn matches_exclude_catches_password_manager() {
        let opts = UsageTrackerOpts::default();
        assert!(opts.matches_exclude("1Password.exe", Some("Vault")));
        assert!(opts.matches_exclude("chrome.exe", Some("Login — Password Manager")));
        assert!(!opts.matches_exclude("chrome.exe", Some("github.com")));
    }

    #[test]
    fn matches_exclude_picks_up_extra_patterns() {
        let opts = UsageTrackerOpts {
            poll_interval: Duration::from_millis(DEFAULT_POLL_MS),
            idle_threshold: Duration::from_secs(DEFAULT_IDLE_SECS),
            icon_cache_dir: None,
            exclude_patterns: vec!["telegram".into(), "signal".into()],
        };
        assert!(opts.matches_exclude("telegram.exe", None));
        assert!(opts.matches_exclude("signal.exe", None));
        assert!(!opts.matches_exclude("chrome.exe", None));
    }

    #[test]
    fn tick_delta_is_capped_so_stalls_do_not_mint_phantom_time() {
        // Regression: a suspended tracker must not credit the whole
        // gap. Normal ticks stay untouched; a suspended interval earns no time.
        let poll = Duration::from_millis(DEFAULT_POLL_MS);
        assert_eq!(
            capped_tick_delta_ms(Duration::from_millis(5_000), poll),
            5_000
        );
        assert_eq!(
            capped_tick_delta_ms(Duration::from_millis(45_000), poll),
            45_000
        );
        assert_eq!(capped_tick_delta_ms(Duration::from_secs(8 * 3600), poll), 0);
    }

    #[test]
    fn media_playback_keeps_a_watched_video_out_of_idle() {
        // The whole point of the media signal: input says idle, playback says
        // the window is in use.
        assert!(!effective_idle(true, true));
        // An active machine stays active either way.
        assert!(!effective_idle(false, true));
        assert!(!effective_idle(false, false));
        // Silence restores the input reading.
        assert!(effective_idle(true, false));
    }

    #[test]
    fn system_processes_are_not_user_apps() {
        assert!(is_system_sample(
            "svchost.exe",
            r"C:\Windows\System32\svchost.exe"
        ));
        assert!(is_system_sample(
            "System",
            r"C:\Windows\System32\ntoskrnl.exe"
        ));
        assert!(is_system_sample(
            "conhost.exe",
            r"C:\Windows\System32\conhost.exe"
        ));
        assert!(is_system_sample(
            "OpenConsole.exe",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsTerminal_1.0\OpenConsole.exe"
        ));
        assert!(is_system_sample("explorer.exe", r"c:\windows\explorer.exe"));
        assert!(is_system_sample(
            "loginwindow",
            "/System/Library/CoreServices/loginwindow.app/Contents/MacOS/loginwindow"
        ));
        // Real apps stay: a game client and a UWP app are not system.
        assert!(!is_system_sample(
            "Client-Win64-Shipping.exe",
            r"D:\Games\Wuthering Waves\Wuthering Waves Game\Client-Win64-Shipping.exe"
        ));
        assert!(!is_system_sample(
            "Microsoft.Start.exe",
            concat!(
                r"C:\Program Files\WindowsApps\Microsoft.Windows.StartMenuExperienceHost_1.0\",
                r"Microsoft.Start.exe"
            )
        ));
        assert!(!is_system_sample(
            "Code.exe",
            r"C:\Users\kirill\AppData\Local\Programs\Microsoft VS Code\Code.exe"
        ));
    }

    #[test]
    fn diagnostics_round_trip_every_field() {
        let state = UsageTrackerDiagnosticsState::default();
        state.observe(TickDiagnostics {
            tick_p95_ms: 12,
            events_available: true,
            attribution_paused: true,
            idle: true,
            media_playing: true,
        });
        let snapshot = state.snapshot();
        assert_eq!(snapshot.tick_p95_ms, 12);
        assert!(snapshot.events_available);
        assert!(snapshot.attribution_paused);
        assert!(snapshot.idle);
        assert!(snapshot.media_playing);
        assert!(!snapshot.stalled);
    }

    #[test]
    fn watchdog_flags_a_running_tracker_that_stopped_writing() {
        let state = UsageTrackerDiagnosticsState::default();
        state.configure(true);
        state.mark_running();
        // A fresh start is inside its grace period.
        assert!(!state.snapshot().stalled);

        // A write older than the threshold trips the watchdog.
        let now = chrono::Utc::now().timestamp();
        state.mark_persisted(now - (WATCHDOG_STALL_SECS as i64) - 1);
        assert!(state.snapshot().stalled);

        // A recent write clears the flag.
        state.mark_persisted(now);
        assert!(!state.snapshot().stalled);

        // A paused desktop (locked or asleep) is not a stall: no time is
        // being attributed, so nothing is expected to reach the store.
        state.mark_persisted(now - (WATCHDOG_STALL_SECS as i64) - 1);
        state.observe(TickDiagnostics {
            attribution_paused: true,
            ..Default::default()
        });
        assert!(!state.snapshot().stalled);

        // A stopped tracker is not stalled either.
        state.mark_stopped();
        state.observe(TickDiagnostics::default());
        assert!(!state.snapshot().stalled);
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn test_session() -> ActiveSession {
        ActiveSession {
            tracked_app: TrackedAppFields {
                id: "app-1".to_string(),
                platform: PLATFORM.to_string(),
                exe_path: r"C:\Games\Demo\demo.exe".to_string(),
                normalized_exe_path: r"c:\games\demo\demo.exe".to_string(),
                process_name: "demo.exe".to_string(),
                display_name: Some("Demo".to_string()),
                icon_ref: None,
                first_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
                last_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
            },
            window_title: Some("Demo".to_string()),
            persisted_window_title: Some("Demo".to_string()),
            pending_window_title: None,
            current_is_idle: false,
            current_is_private: false,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn test_sample() -> ForegroundWindowSample {
        ForegroundWindowSample {
            tracked_app_id: "app-1".to_string(),
            exe_path: r"C:\Games\Demo\demo.exe".to_string(),
            normalized_exe_path: r"c:\games\demo\demo.exe".to_string(),
            process_name: "demo.exe".to_string(),
            window_title: Some("Demo".to_string()),
            pid: 100,
            is_idle: false,
            is_private: false,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn a_session_only_tracks_its_own_app() {
        let session = test_session();
        assert!(session.tracks(&test_sample()));

        let mut other = test_sample();
        other.tracked_app_id = "app-2".to_string();
        assert!(!session.tracks(&other));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn observe_takes_the_effective_idle_flag() {
        let mut session = test_session();
        let sample = test_sample();

        session.observe(&sample, "2026-01-01T00:01:00.000Z", 5_000, true);
        assert!(session.current_is_idle);
        assert_eq!(session.tracked_app.last_seen_at, "2026-01-01T00:01:00.000Z");

        // A playing video reports the span as active even though the reading
        // was idle; the effective flag is what the timeline key carries.
        session.observe(&sample, "2026-01-01T00:02:00.000Z", 5_000, false);
        assert!(!session.current_is_idle);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn window_title_is_persisted_only_after_ten_stable_seconds() {
        fn observe(
            session: &mut ActiveSession,
            title: &str,
            captured_at: &str,
            elapsed_ms: i64,
        ) -> Option<String> {
            session.observe_window_title(
                Some(title.to_string()),
                captured_at.to_string(),
                elapsed_ms,
                false,
                false,
            )
        }

        let mut session = test_session();
        assert_eq!(
            observe(&mut session, "Flash", "2026-01-01T00:00:01Z", 1_000),
            None
        );
        assert_eq!(
            observe(&mut session, "Demo", "2026-01-01T00:00:02Z", 1_000),
            None
        );
        let first_seen = "2026-01-01T00:00:03.000Z";
        assert_eq!(observe(&mut session, "GitHub", first_seen, 1_000), None);
        assert_eq!(
            observe(&mut session, "GitHub", "2026-01-01T00:00:12Z", 9_000),
            None
        );
        assert_eq!(
            observe(&mut session, "GitHub", "2026-01-01T00:00:13Z", 1_000),
            Some(first_seen.to_string())
        );
        session.mark_window_title_persisted();
        assert_eq!(
            observe(&mut session, "GitHub", "2026-01-01T00:00:14Z", 1_000),
            None
        );
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn an_idle_window_never_persists_a_flickering_title() {
        // Regression: an idle video or slide deck rewrites its title constantly;
        // those titles must never reach the store.
        let mut session = test_session();
        for tick in 0..20 {
            let title = format!("Noise {tick}");
            assert_eq!(
                session.observe_window_title(
                    Some(title),
                    format!("2026-01-01T00:00:{tick:02}Z"),
                    1_000,
                    true,
                    false,
                ),
                None
            );
        }
        assert_eq!(session.persisted_window_title, Some("Demo".to_string()));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn percentile_uses_sorted_rank() {
        let mut samples = vec![10, 1, 7, 3, 5];
        assert_eq!(percentile(&mut samples, 95), 7);
    }
}
