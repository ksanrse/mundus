//! The platform's event sources: foreground changes, workstation lock/unlock
//! and system suspend/resume.
//!
//! One dedicated thread creates a hidden top-level window. It owns the WinEvent
//! hook, receives `WM_WTSSESSION_CHANGE` and `WM_POWERBROADCAST`, and pumps the
//! message loop; every callback only records a transition and wakes the waiting
//! task (`windows_signals`). Dropping [`PlatformSignals`] posts `WM_QUIT` to
//! that thread and joins it, so a restarted tracker never leaves a hook behind.

use std::cell::Cell;
use std::sync::Arc;
use std::thread::JoinHandle;

use tokio::sync::oneshot;
use windows::core::w;
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS,
    DESKTOP_READOBJECTS, HDESK, UOI_NAME,
};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsWindow,
    PostThreadMessageW, RegisterClassW, TranslateMessage, EVENT_SYSTEM_FOREGROUND, MSG,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, WINDOW_EX_STYLE, WINDOW_STYLE,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_POWERBROADCAST, WM_QUIT,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use super::windows_signals::{PendingSignals, TrackerEvent};

thread_local! {
    /// The pump window's shared state, set on the pump thread before its hooks
    /// exist and cleared before the thread returns. WinEvent callbacks for an
    /// out-of-context hook run on the thread that installed it, and window
    /// messages run on the window's own thread, so both readers are this one.
    static PUMP_TARGET: Cell<*const PendingSignals> = const { Cell::new(std::ptr::null()) };
}

/// A popup window that is never shown: `WS_POPUP` without `WS_VISIBLE` keeps it
/// out of every window list the user can reach — it never appears on screen and
/// never owns the foreground.
const PUMP_WINDOW_STYLE: WINDOW_STYLE = WS_POPUP;
/// `WS_EX_TOOLWINDOW` keeps the window out of the taskbar and the window
/// switcher; `WS_EX_NOACTIVATE` keeps it out of the activation chain, so it can
/// never take the foreground from the window being tracked.
const PUMP_WINDOW_EX_STYLE: WINDOW_EX_STYLE =
    WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0);

/// What the pump thread built, as the tracker needs to see it.
struct PumpWindow {
    window: HWND,
    foreground_hook: HWINEVENTHOOK,
    /// Whether `WM_WTSSESSION_CHANGE` is registered. False means no lock event
    /// ever arrives, and the lock can only be read from the desktop.
    lock_notifications: bool,
}

/// Foreground, lock and power events from the platform, coalesced.
pub(super) struct PlatformSignals {
    shared: Arc<PendingSignals>,
    thread_id: u32,
    /// Whether the pump reports lock events at all. False makes every tick
    /// query the desktop instead (`windows_signals::needs_desktop_lock_probe`).
    lock_notifications: bool,
    thread: Option<JoinHandle<()>>,
}

impl PlatformSignals {
    /// Starts the pump. `Err` means the tracker runs on the fallback poll alone:
    /// the caller decides whether that is acceptable, so nothing is logged here.
    pub(super) async fn start() -> Result<Self, String> {
        let shared = Arc::new(PendingSignals::default());
        let (ready, wait) = oneshot::channel();
        let pump_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("usage-tracker-events".to_string())
            .spawn(move || pump_thread(pump_shared, ready))
            .map_err(|error| format!("spawn event thread: {error}"))?;

        match wait.await {
            Ok(Ok(ready)) => Ok(Self {
                shared,
                thread_id: ready.thread_id,
                lock_notifications: ready.lock_notifications,
                thread: Some(thread),
            }),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(format!("event thread stopped before setup: {error}")),
        }
    }

    /// Resolves on the next platform transition. Safe to race against a timer:
    /// a transition that lands before the wait starts leaves a permit behind.
    pub(super) async fn changed(&self) {
        self.shared.changed().await;
    }

    /// Everything reported since the previous call, one event per axis.
    pub(super) fn take(&self) -> Vec<TrackerEvent> {
        self.shared.take()
    }

    /// False once the pump thread has ended: its state is then a guess, and the
    /// tracker stops trusting it.
    pub(super) fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    /// Whether lock and unlock arrive as events. A session that refused the
    /// notification has to be polled instead, or a tracker that starts unlocked
    /// would never learn about a lock.
    pub(super) fn notifies_lock(&self) -> bool {
        self.lock_notifications
    }
}

impl Drop for PlatformSignals {
    fn drop(&mut self) {
        // `WM_QUIT` ends `GetMessageW` whatever the window's state, so this
        // cannot hang on a destroyed window.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// What the tracker needs to know about a running pump.
struct PumpReady {
    thread_id: u32,
    lock_notifications: bool,
}

fn pump_thread(shared: Arc<PendingSignals>, ready: oneshot::Sender<Result<PumpReady, String>>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    PUMP_TARGET.with(|slot| slot.set(Arc::as_ptr(&shared)));

    match unsafe { create_pump_window() } {
        Ok(pump) => {
            let _ = ready.send(Ok(PumpReady {
                thread_id,
                lock_notifications: pump.lock_notifications,
            }));
            pump_messages();
            unsafe {
                let _ = WTSUnRegisterSessionNotification(pump.window);
                let _ = UnhookWinEvent(pump.foreground_hook);
                if IsWindow(Some(pump.window)).as_bool() {
                    let _ = DestroyWindow(pump.window);
                }
            }
        }
        Err(error) => {
            let _ = ready.send(Err(error));
        }
    }

    PUMP_TARGET.with(|slot| slot.set(std::ptr::null()));
}

/// Builds the pump window.
///
/// It has to be a real top-level window, not a message-only one: Windows
/// broadcasts `WM_POWERBROADCAST` to top-level windows only, so an
/// `HWND_MESSAGE` window never learns about suspend or resume (Microsoft,
/// "Window Features"). The popup style keeps it invisible and inactive, which
/// is what makes a top-level window harmless here.
unsafe fn create_pump_window() -> Result<PumpWindow, String> {
    let instance = GetModuleHandleW(None).map_err(|error| format!("GetModuleHandleW: {error}"))?;
    let class = WNDCLASSW {
        hInstance: HINSTANCE(instance.0),
        lpfnWndProc: Some(pump_window_proc),
        lpszClassName: w!("MundusUsageTrackerSignals"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        // A restarted tracker registers the same class from a new thread. The
        // class itself lives until the process exits, so that is not an error.
        let error = GetLastError();
        if error != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!("RegisterClassW: {}", error.0));
        }
    }

    let window = CreateWindowExW(
        PUMP_WINDOW_EX_STYLE,
        class.lpszClassName,
        w!("Mundus usage tracker"),
        PUMP_WINDOW_STYLE,
        0,
        0,
        0,
        0,
        // Top-level: a parent would make the window message-only and cut it off
        // from the power broadcasts this window exists for.
        None,
        None,
        Some(class.hInstance),
        None,
    )
    .map_err(|error| format!("CreateWindowExW: {error}"))?;

    let lock_notifications = match WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) {
        Ok(()) => true,
        Err(error) => {
            // Remote sessions and service contexts refuse the notification; the
            // desktop query then covers lock and unlock on every tick.
            eprintln!("[usage-tracker] session lock notifications unavailable: {error}");
            false
        }
    };

    let foreground_hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        None,
        Some(foreground_hook),
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
    );
    if foreground_hook.is_invalid() {
        let _ = WTSUnRegisterSessionNotification(window);
        let _ = DestroyWindow(window);
        return Err("SetWinEventHook: foreground hook unavailable".to_string());
    }

    Ok(PumpWindow {
        window,
        foreground_hook,
        lock_notifications,
    })
}

fn pump_messages() {
    let mut message = MSG::default();
    loop {
        // 0 is `WM_QUIT`, -1 is an error; either ends the pump.
        if unsafe { GetMessageW(&mut message, None, 0, 0) }.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

unsafe extern "system" fn foreground_hook(
    _hook: HWINEVENTHOOK,
    event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        raise(TrackerEvent::ForegroundChanged);
    }
}

unsafe extern "system" fn pump_window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_WTSSESSION_CHANGE => {
            match wparam.0 as u32 {
                WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => {
                    raise(TrackerEvent::SessionLocked);
                }
                WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => {
                    raise(TrackerEvent::SessionUnlocked);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_APMSUSPEND => raise(TrackerEvent::Suspended),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => raise(TrackerEvent::Resumed),
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

/// Records one transition and wakes the tracker. Called from OS callbacks, so
/// it must not allocate, block or unwind.
fn raise(event: TrackerEvent) {
    PUMP_TARGET.with(|slot| {
        let shared = slot.get();
        // SAFETY: the pointer is set on the pump thread before any hook exists
        // and cleared after the message loop returns, and both callers run on
        // that thread.
        let Some(shared) = (unsafe { shared.as_ref() }) else {
            return;
        };
        shared.raise(event);
    });
}

/// Whether the workstation is locked right now.
///
/// The input desktop is the one receiving input: `Default` while unlocked, the
/// secure `Winlogon` desktop while locked. `None` when the platform refuses to
/// answer, which leaves the event flags as the only source.
pub(super) fn is_workstation_locked() -> Option<bool> {
    unsafe {
        let desktop =
            OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS).ok()?;
        let name = user_object_name(desktop);
        let _ = CloseDesktop(desktop);
        name.map(|name| !name.eq_ignore_ascii_case("default"))
    }
}

unsafe fn user_object_name(desktop: HDESK) -> Option<String> {
    let mut needed = 0u32;
    let _ = GetUserObjectInformationW(HANDLE(desktop.0), UOI_NAME, None, 0, Some(&mut needed));
    if needed == 0 {
        return None;
    }
    let mut buffer = vec![0u16; needed as usize / 2 + 1];
    GetUserObjectInformationW(
        HANDLE(desktop.0),
        UOI_NAME,
        Some(buffer.as_mut_ptr().cast()),
        needed,
        Some(&mut needed),
    )
    .ok()?;
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..length]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetParent, GetWindowLongW, IsWindowVisible, GWL_EXSTYLE, GWL_STYLE, WS_EX_APPWINDOW,
        WS_VISIBLE,
    };

    /// Destroys a pump window a test built on its own thread.
    unsafe fn discard(pump: PumpWindow) {
        let _ = WTSUnRegisterSessionNotification(pump.window);
        let _ = UnhookWinEvent(pump.foreground_hook);
        let _ = DestroyWindow(pump.window);
    }

    #[tokio::test]
    async fn the_event_pump_owns_its_thread_and_stops_on_drop() {
        // What this pins down: the pump builds its window on its own thread,
        // and dropping the handle ends that thread instead of leaking it. A
        // missed `WM_QUIT` would hang here, which nextest turns into a failure.
        match PlatformSignals::start().await {
            Ok(signals) => {
                assert!(signals.is_running());
                drop(signals);
            }
            // A restricted session (no interactive desktop) refuses the window
            // and the tracker falls back to the poll. The setup must report
            // that instead of panicking, and there is no thread to stop.
            Err(error) => assert!(!error.is_empty()),
        }
    }

    #[test]
    fn the_pump_window_is_hidden_top_level_and_out_of_the_window_lists() {
        // Regression guard: a message-only window never receives the
        // broadcast `WM_POWERBROADCAST`, so the pump needs a real top-level
        // window — one that never shows, never activates, and never reaches
        // the taskbar or the window switcher.
        let pump = unsafe { create_pump_window() }.expect("create the Windows event pump");

        unsafe {
            assert!(!IsWindowVisible(pump.window).as_bool());
            // A message-only window reports `HWND_MESSAGE` here; a top-level
            // one has no parent at all.
            assert!(GetParent(pump.window).is_err());

            let style = WINDOW_STYLE(GetWindowLongW(pump.window, GWL_STYLE) as u32);
            assert!(style.contains(WS_POPUP));
            assert!(!style.contains(WS_VISIBLE));

            let ex_style = WINDOW_EX_STYLE(GetWindowLongW(pump.window, GWL_EXSTYLE) as u32);
            assert!(ex_style.contains(WS_EX_TOOLWINDOW));
            assert!(ex_style.contains(WS_EX_NOACTIVATE));
            assert!(!ex_style.contains(WS_EX_APPWINDOW));

            discard(pump);
        }
    }
}
