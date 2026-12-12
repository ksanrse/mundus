//! The platform's event sources: foreground changes, workstation lock/unlock
//! and system suspend/resume.
//!
//! One dedicated thread creates a message-only window. It owns the WinEvent
//! hook, receives `WM_WTSSESSION_CHANGE` and `WM_POWERBROADCAST`, and pumps the
//! message loop; every callback only sets a pending bit and wakes the waiting
//! task (`windows_signals`). Dropping [`PlatformSignals`] posts `WM_QUIT` to
//! that thread and joins it, so a restarted tracker never leaves a hook behind.

use std::cell::Cell;
use std::sync::atomic::Ordering;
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
    PostThreadMessageW, RegisterClassW, TranslateMessage, EVENT_SYSTEM_FOREGROUND, HWND_MESSAGE,
    MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, WINDOW_EX_STYLE,
    WINDOW_STYLE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_POWERBROADCAST, WM_QUIT,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT,
    WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use super::windows_signals::{
    drain, PendingSignals, TrackerEvent, PENDING_FOREGROUND, PENDING_LOCKED, PENDING_RESUMED,
    PENDING_SUSPENDED, PENDING_UNLOCKED,
};

thread_local! {
    /// The pump window's shared state, set on the pump thread before its hooks
    /// exist and cleared before the thread returns. WinEvent callbacks for an
    /// out-of-context hook run on the thread that installed it, and window
    /// messages run on the window's own thread, so both readers are this one.
    static PUMP_TARGET: Cell<*const PendingSignals> = const { Cell::new(std::ptr::null()) };
}

/// Foreground, lock and power events from the platform, coalesced.
pub(super) struct PlatformSignals {
    shared: Arc<PendingSignals>,
    thread_id: u32,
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
            Ok(Ok(thread_id)) => Ok(Self {
                shared,
                thread_id,
                thread: Some(thread),
            }),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(format!("event thread stopped before setup: {error}")),
        }
    }

    /// Resolves on the next platform transition. Safe to race against a timer:
    /// a transition that lands before the wait starts leaves a permit behind.
    pub(super) async fn changed(&self) {
        self.shared.notify.notified().await;
    }

    /// Everything reported since the previous call, in a fixed order so a
    /// lock-then-suspend sequence is applied deterministically.
    pub(super) fn take(&self) -> Vec<TrackerEvent> {
        drain(self.shared.pending.swap(0, Ordering::AcqRel))
    }

    /// False once the pump thread has ended: its state is then a guess, and the
    /// tracker stops trusting it.
    pub(super) fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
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

fn pump_thread(shared: Arc<PendingSignals>, ready: oneshot::Sender<Result<u32, String>>) {
    let thread_id = unsafe { GetCurrentThreadId() };
    PUMP_TARGET.with(|slot| slot.set(Arc::as_ptr(&shared)));

    match unsafe { create_pump_window() } {
        Ok((window, event_hook)) => {
            let _ = ready.send(Ok(thread_id));
            pump_messages();
            unsafe {
                let _ = WTSUnRegisterSessionNotification(window);
                let _ = UnhookWinEvent(event_hook);
                if IsWindow(Some(window)).as_bool() {
                    let _ = DestroyWindow(window);
                }
            }
        }
        Err(error) => {
            let _ = ready.send(Err(error));
        }
    }

    PUMP_TARGET.with(|slot| slot.set(std::ptr::null()));
}

unsafe fn create_pump_window() -> Result<(HWND, HWINEVENTHOOK), String> {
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
        WINDOW_EX_STYLE(0),
        class.lpszClassName,
        w!("Mundus usage tracker"),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        Some(HWND_MESSAGE),
        None,
        Some(class.hInstance),
        None,
    )
    .map_err(|error| format!("CreateWindowExW: {error}"))?;

    if let Err(error) = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) {
        // Remote sessions and service contexts refuse the notification; the
        // fallback poll still covers lock and unlock.
        eprintln!("[usage-tracker] session lock notifications unavailable: {error}");
    }

    let event_hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        None,
        Some(foreground_hook),
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
    );
    if event_hook.is_invalid() {
        let _ = WTSUnRegisterSessionNotification(window);
        let _ = DestroyWindow(window);
        return Err("SetWinEventHook: foreground hook unavailable".to_string());
    }

    Ok((window, event_hook))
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
        raise(PENDING_FOREGROUND);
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
                    raise(PENDING_LOCKED);
                }
                WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => {
                    raise(PENDING_UNLOCKED);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            match wparam.0 as u32 {
                PBT_APMSUSPEND => raise(PENDING_SUSPENDED),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => raise(PENDING_RESUMED),
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

/// Sets one pending bit and wakes the tracker. Called from OS callbacks, so it
/// must not allocate, block or unwind.
fn raise(bit: u8) {
    PUMP_TARGET.with(|slot| {
        let shared = slot.get();
        // SAFETY: the pointer is set on the pump thread before any hook exists
        // and cleared after the message loop returns, and both callers run on
        // that thread.
        let Some(shared) = (unsafe { shared.as_ref() }) else {
            return;
        };
        shared.pending.fetch_or(bit, Ordering::AcqRel);
        shared.notify.notify_one();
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

    #[tokio::test]
    async fn the_event_pump_owns_its_thread_and_stops_on_drop() {
        // What this pins down: the pump builds its message-only window on its
        // own thread, and dropping the handle ends that thread instead of
        // leaking it. A missed `WM_QUIT` would hang here, which nextest turns
        // into a failure.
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
}
