//! What one period adds up to, in the shape the response needs.
//!
//! Spans arrive one per recorded state, oldest first per device and app. Two
//! neighbouring spans of the same app on the same device are one stretch of
//! time in that app, which is what a session always meant: idle time inside it
//! is counted apart, not as a different session. A gap between them is a break
//! in the record, so the next span opens a new session.

use super::split;
use super::window::{date_label, weekday_hour};
use std::collections::{BTreeMap, HashMap};

/// Recent sessions a response keeps. The list is a preview, not an export, so
/// the same ceiling the timeline page uses applies here.
pub(super) const MAX_RECENT_SESSIONS: i64 = 1_000;

/// One stretch of recorded time, already clipped to the period.
#[derive(Clone, Debug)]
pub(super) struct Slice {
    pub(super) device_id: String,
    pub(super) app_id: String,
    /// The UTC day the span was stored under, `YYYY-MM-DD`.
    pub(super) day: String,
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) idle: bool,
    /// Never a private span's title: the reader drops it before it gets here.
    pub(super) title: Option<String>,
}

/// A stored legacy session, already pruned to the part no compact span covers.
#[derive(Clone, Debug)]
pub(super) struct StoredSession {
    pub(super) id: String,
    pub(super) device_id: String,
    pub(super) device_name: String,
    pub(super) platform: String,
    pub(super) app_id: String,
    pub(super) process_name: String,
    pub(super) title: Option<String>,
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) runtime_ms: i64,
    pub(super) foreground_ms: i64,
    pub(super) idle_ms: i64,
}

/// Time one application accumulated inside the period.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct AppTime {
    pub(super) runtime_ms: i64,
    pub(super) foreground_ms: i64,
    pub(super) idle_ms: i64,
    pub(super) sessions: i64,
    pub(super) last_seen_ms: i64,
}

/// Time one UTC day accumulated inside the period.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DayTime {
    pub(super) foreground_ms: i64,
    pub(super) idle_ms: i64,
    pub(super) sessions: i64,
}

/// One reported stretch of one application.
#[derive(Clone, Debug)]
pub(super) struct Run {
    pub(super) id: String,
    pub(super) device_id: String,
    /// Device and platform as a stored session recorded them; a compact span
    /// carries only the device id.
    pub(super) device_name: Option<String>,
    pub(super) platform: Option<String>,
    pub(super) app_id: String,
    pub(super) process_name: Option<String>,
    pub(super) title: Option<String>,
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) runtime_ms: i64,
    pub(super) foreground_ms: i64,
    pub(super) idle_ms: i64,
}

impl Run {
    fn from_span(slice: &Slice) -> Self {
        Self {
            id: format!(
                "span:{}:{}:{}",
                slice.device_id, slice.app_id, slice.start_ms
            ),
            device_id: slice.device_id.clone(),
            device_name: None,
            platform: None,
            app_id: slice.app_id.clone(),
            process_name: None,
            title: slice.title.clone(),
            start_ms: slice.start_ms,
            end_ms: slice.end_ms,
            runtime_ms: 0,
            foreground_ms: 0,
            idle_ms: 0,
        }
    }

    fn from_session(session: StoredSession) -> Self {
        Self {
            id: session.id,
            device_id: session.device_id,
            device_name: Some(session.device_name),
            platform: Some(session.platform),
            app_id: session.app_id,
            process_name: Some(session.process_name),
            title: session.title,
            start_ms: session.start_ms,
            end_ms: session.end_ms,
            runtime_ms: session.runtime_ms,
            foreground_ms: session.foreground_ms,
            idle_ms: session.idle_ms,
        }
    }
}

/// Everything one period adds up to, accumulated in a single pass.
pub(super) struct Totals {
    recent_limit: usize,
    pub(super) apps: HashMap<String, AppTime>,
    pub(super) days: BTreeMap<String, DayTime>,
    /// `(weekday, hour)` to the active time the person spent in it. A stretch
    /// that crosses an hour adds to each of the hours it crossed.
    pub(super) hours: BTreeMap<(i64, i64), i64>,
    pub(super) sessions: i64,
    pub(super) runtime_ms: i64,
    pub(super) foreground_ms: i64,
    pub(super) idle_ms: i64,
    pub(super) first_ms: Option<i64>,
    pub(super) last_ms: Option<i64>,
    /// Newest first, at most `recent_limit` long.
    pub(super) recent: Vec<Run>,
    open: HashMap<(String, String), Run>,
}

impl Totals {
    pub(super) fn new(recent_limit: usize) -> Self {
        Self {
            recent_limit: recent_limit.max(1),
            apps: HashMap::new(),
            days: BTreeMap::new(),
            hours: BTreeMap::new(),
            sessions: 0,
            runtime_ms: 0,
            foreground_ms: 0,
            idle_ms: 0,
            first_ms: None,
            last_ms: None,
            recent: Vec::new(),
            open: HashMap::new(),
        }
    }

    /// Takes one already-clipped compact span, extending the open run of its
    /// app on its device when the two touch.
    pub(super) fn push_span(&mut self, slice: Slice) {
        let length = slice.end_ms - slice.start_ms;
        let key = (slice.device_id.clone(), slice.app_id.clone());
        let mut run = match self.open.remove(&key) {
            Some(open) if slice.start_ms <= open.end_ms => open,
            Some(finished) => {
                self.close(finished);
                Run::from_span(&slice)
            }
            None => Run::from_span(&slice),
        };
        run.end_ms = run.end_ms.max(slice.end_ms);
        if slice.idle {
            run.idle_ms = run.idle_ms.saturating_add(length);
        } else {
            run.foreground_ms = run.foreground_ms.saturating_add(length);
        }
        run.runtime_ms = run.foreground_ms.saturating_add(run.idle_ms);
        if let Some(title) = slice.title.as_ref() {
            run.title = Some(title.clone());
        }
        self.add_time(&slice, length);
        self.open.insert(key, run);
    }

    /// Takes one stored session: a session is its own stretch of time, however
    /// closely it follows another. Midnight and the top of an hour split its
    /// time; the session itself stays one.
    pub(super) fn push_session(&mut self, session: StoredSession) {
        self.add_days(&session);
        let day = self.days.entry(date_label(session.start_ms)).or_default();
        day.sessions = day.sessions.saturating_add(1);

        let app = self.apps.entry(session.app_id.clone()).or_default();
        app.runtime_ms = app.runtime_ms.saturating_add(session.runtime_ms);
        app.foreground_ms = app.foreground_ms.saturating_add(session.foreground_ms);
        app.idle_ms = app.idle_ms.saturating_add(session.idle_ms);
        app.sessions = app.sessions.saturating_add(1);
        app.last_seen_ms = app.last_seen_ms.max(session.end_ms);

        self.add_hours(session.start_ms, session.end_ms, session.foreground_ms);

        self.sessions = self.sessions.saturating_add(1);
        self.runtime_ms = self.runtime_ms.saturating_add(session.runtime_ms);
        self.foreground_ms = self.foreground_ms.saturating_add(session.foreground_ms);
        self.idle_ms = self.idle_ms.saturating_add(session.idle_ms);
        self.mark_instants(session.start_ms, session.end_ms);
        self.remember(Run::from_session(session));
    }

    /// Closes the runs still open at the end of the period.
    pub(super) fn finish(&mut self) {
        let open = std::mem::take(&mut self.open);
        for (_, run) in open {
            self.close(run);
        }
    }

    fn add_time(&mut self, slice: &Slice, length: i64) {
        let app = self.apps.entry(slice.app_id.clone()).or_default();
        app.runtime_ms = app.runtime_ms.saturating_add(length);
        app.last_seen_ms = app.last_seen_ms.max(slice.end_ms);

        let day = self.days.entry(slice.day.clone()).or_default();
        if slice.idle {
            app.idle_ms = app.idle_ms.saturating_add(length);
            day.idle_ms = day.idle_ms.saturating_add(length);
            self.idle_ms = self.idle_ms.saturating_add(length);
        } else {
            app.foreground_ms = app.foreground_ms.saturating_add(length);
            day.foreground_ms = day.foreground_ms.saturating_add(length);
            self.foreground_ms = self.foreground_ms.saturating_add(length);
            self.add_hours(slice.start_ms, slice.end_ms, length);
        }
        self.runtime_ms = self.runtime_ms.saturating_add(length);
        self.mark_instants(slice.start_ms, slice.end_ms);
    }

    /// Credits active time to every UTC hour the stretch crossed, and to no
    /// other: a stretch that began in one hour does not own the rest of it.
    fn add_hours(&mut self, start_ms: i64, end_ms: i64, foreground_ms: i64) {
        for piece in split::by_hour(start_ms, end_ms, foreground_ms) {
            if piece.ms == 0 {
                continue;
            }
            if let Some(bucket) = weekday_hour(piece.start_ms) {
                let hour = self.hours.entry(bucket).or_default();
                *hour = hour.saturating_add(piece.ms);
            }
        }
    }

    /// Spreads a stored session's time over the UTC days it ran through: each
    /// day keeps the part of the row's own length that falls on it.
    fn add_days(&mut self, session: &StoredSession) {
        for piece in split::by_day(session.start_ms, session.end_ms, session.foreground_ms) {
            let day = self.days.entry(date_label(piece.start_ms)).or_default();
            day.foreground_ms = day.foreground_ms.saturating_add(piece.ms);
        }
        for piece in split::by_day(session.start_ms, session.end_ms, session.idle_ms) {
            let day = self.days.entry(date_label(piece.start_ms)).or_default();
            day.idle_ms = day.idle_ms.saturating_add(piece.ms);
        }
    }

    fn mark_instants(&mut self, start_ms: i64, end_ms: i64) {
        self.first_ms = Some(self.first_ms.map_or(start_ms, |known| known.min(start_ms)));
        self.last_ms = Some(self.last_ms.map_or(end_ms, |known| known.max(end_ms)));
    }

    fn close(&mut self, run: Run) {
        self.sessions = self.sessions.saturating_add(1);
        let day = self.days.entry(date_label(run.start_ms)).or_default();
        day.sessions = day.sessions.saturating_add(1);
        if let Some(app) = self.apps.get_mut(&run.app_id) {
            app.sessions = app.sessions.saturating_add(1);
        }
        self.remember(run);
    }

    /// Keeps the newest runs and forgets the rest: the response carries the
    /// last few, and a decade of history must not be held in memory to build
    /// them.
    fn remember(&mut self, run: Run) {
        if self.recent.len() >= self.recent_limit {
            let oldest = self.recent.last().map(|known| known.start_ms);
            if oldest.is_some_and(|start| run.start_ms <= start) {
                return;
            }
        }
        let position = self
            .recent
            .partition_point(|known| known.start_ms > run.start_ms);
        self.recent.insert(position, run);
        self.recent.truncate(self.recent_limit);
    }
}
