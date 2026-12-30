//! macOS foreground sampler: the counterpart of `windows_capture`.
//!
//! None of these reads needs a privacy permission. The window list gives the
//! owner of each on-screen window (titles would need Screen Recording, so this
//! sampler records none), the event source gives the time since the last input,
//! and the session dictionary gives the lock state. `NSWorkspace` is not used:
//! in a process without an AppKit run loop its frontmost app never changes.

use std::ffi::{c_void, CStr};
use std::path::Path;
use std::time::Duration;

use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;

pub const PLATFORM: &str = "macos";

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CFArrayRef;
    fn CGRectMakeWithDictionaryRepresentation(dict: CFDictionaryRef, rect: *mut CGRect) -> bool;
    fn CGGetDisplaysWithRect(rect: CGRect, max: u32, ids: *mut u32, count: *mut u32) -> i32;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

extern "C" {
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

/// `kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements`.
const ON_SCREEN_WINDOWS: u32 = 1 | (1 << 4);
/// `kCGEventSourceStateCombinedSessionState`.
const COMBINED_SESSION_STATE: i32 = 0;
/// `kCGAnyInputEventType`.
const ANY_INPUT_EVENT: u32 = u32::MAX;
/// Anything smaller is a status overlay, not a window a person works in.
const MIN_WINDOW_SIDE: f64 = 50.0;

#[derive(Debug, Clone)]
pub struct ForegroundWindowSample {
    pub tracked_app_id: String,
    pub exe_path: String,
    pub normalized_exe_path: String,
    pub process_name: String,
    pub window_title: Option<String>,
    pub pid: u32,
    pub is_idle: bool,
    pub is_private: bool,
}

/// Counters for one observation, logged with the tick diagnostics.
#[derive(Debug, Clone, Default)]
pub struct ProcessProbeDiagnostics {
    pub process_path_queries: u32,
}

/// What the choice of the frontmost window depends on.
#[derive(Debug, Clone, Copy)]
struct WindowFacts {
    pid: i64,
    layer: i64,
    alpha: f64,
    width: f64,
    height: f64,
    on_display: bool,
}

/// The list is ordered front to back. The first ordinary window wins: menu bar,
/// Dock and overlays sit on other layers, and a window parked past every
/// display is not one a person is looking at.
fn frontmost_pid(windows: impl IntoIterator<Item = WindowFacts>) -> Option<u32> {
    windows
        .into_iter()
        .find(|window| {
            window.layer == 0
                && window.alpha > 0.0
                && window.width >= MIN_WINDOW_SIDE
                && window.height >= MIN_WINDOW_SIDE
                && window.on_display
        })
        .and_then(|window| u32::try_from(window.pid).ok())
        .filter(|pid| *pid > 0)
}

fn on_screen_windows() -> Vec<WindowFacts> {
    // SAFETY: the call returns a new array (create rule) or null.
    let array = unsafe { CGWindowListCopyWindowInfo(ON_SCREEN_WINDOWS, 0) };
    if array.is_null() {
        return Vec::new();
    }
    let array: CFArray<CFDictionary<CFString, CFType>> =
        unsafe { TCFType::wrap_under_create_rule(array) };
    array
        .iter()
        .filter_map(|info| window_facts(&info))
        .collect()
}

fn window_facts(info: &CFDictionary<CFString, CFType>) -> Option<WindowFacts> {
    let number = |key: &'static str| {
        info.find(CFString::from_static_string(key))
            .and_then(|value| value.downcast::<CFNumber>())
    };
    let bounds = info
        .find(CFString::from_static_string("kCGWindowBounds"))?
        .downcast::<CFDictionary>()?;
    let mut rect = CGRect::default();
    let mut displays = 0;
    // SAFETY: `bounds` outlives both calls and the out pointers are locals.
    unsafe {
        if !CGRectMakeWithDictionaryRepresentation(bounds.as_concrete_TypeRef(), &mut rect) {
            return None;
        }
        CGGetDisplaysWithRect(rect, 0, std::ptr::null_mut(), &mut displays);
    }
    Some(WindowFacts {
        pid: number("kCGWindowOwnerPID")?.to_i64()?,
        layer: number("kCGWindowLayer")?.to_i64()?,
        alpha: number("kCGWindowAlpha")?.to_f64()?,
        width: rect.width,
        height: rect.height,
        on_display: displays > 0,
    })
}

fn process_path(pid: u32) -> Option<String> {
    let mut buffer = [0u8; 4096];
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: the size passed is the size of the buffer.
    let length = unsafe { proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 {
        return None;
    }
    CStr::from_bytes_until_nul(buffer.as_slice())
        .ok()
        .and_then(|path| path.to_str().ok())
        .map(str::to_string)
}

/// The name of the outermost bundle: `Code` for the executable deep inside
/// `Code.app`. An executable outside a bundle keeps its file name.
pub(super) fn app_name(exe_path: &str) -> Option<String> {
    Path::new(exe_path)
        .components()
        .filter_map(|part| part.as_os_str().to_str())
        .find_map(|part| part.strip_suffix(".app"))
        .or_else(|| {
            Path::new(exe_path)
                .file_name()
                .and_then(|name| name.to_str())
        })
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

pub fn capture_foreground_window_with_diagnostics(
    idle_threshold: Duration,
    diagnostics: &mut ProcessProbeDiagnostics,
) -> Result<Option<ForegroundWindowSample>, String> {
    let Some(pid) = frontmost_pid(on_screen_windows()) else {
        return Ok(None);
    };
    diagnostics.process_path_queries = diagnostics.process_path_queries.saturating_add(1);
    // An app that quit between the two reads has no path any more.
    let Some(exe_path) = process_path(pid) else {
        return Ok(None);
    };
    let process_name = Path::new(&exe_path)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_string();
    Ok(Some(ForegroundWindowSample {
        tracked_app_id: super::tracked_app_id_for(&exe_path),
        normalized_exe_path: exe_path.clone(),
        exe_path,
        process_name,
        window_title: None,
        pid,
        is_idle: current_idle_duration()? >= idle_threshold,
        is_private: false,
    }))
}

pub(super) fn current_idle_duration() -> Result<Duration, String> {
    // SAFETY: a plain read with constant arguments.
    let seconds =
        unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT) };
    Duration::try_from_secs_f64(seconds).map_err(|error| format!("idle clock: {error}"))
}

/// True while nobody can be looking: the screen is locked, another user has the
/// console, or the display sleeps. `None` outside a GUI session.
pub(super) fn is_workstation_locked() -> Option<bool> {
    // SAFETY: the call returns a new dictionary (create rule) or null.
    let session = unsafe { CGSessionCopyCurrentDictionary() };
    if session.is_null() {
        return None;
    }
    let session: CFDictionary<CFString, CFType> =
        unsafe { TCFType::wrap_under_create_rule(session) };
    let flag = |key: &'static str| {
        session
            .find(CFString::from_static_string(key))
            .and_then(|value| value.downcast::<CFBoolean>())
            .map(bool::from)
    };
    // SAFETY: plain reads of the main display's power state.
    let display_asleep = unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 };
    Some(
        display_asleep
            || flag("CGSSessionScreenIsLocked") == Some(true)
            || flag("kCGSSessionOnConsoleKey") == Some(false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(pid: i64) -> WindowFacts {
        WindowFacts {
            pid,
            layer: 0,
            alpha: 1.0,
            width: 800.0,
            height: 600.0,
            on_display: true,
        }
    }

    #[test]
    fn the_first_ordinary_window_is_the_foreground() {
        let windows = [
            WindowFacts {
                layer: 25,
                ..window(1)
            },
            WindowFacts {
                alpha: 0.0,
                ..window(2)
            },
            WindowFacts {
                height: 24.0,
                ..window(3)
            },
            WindowFacts {
                on_display: false,
                ..window(4)
            },
            window(5),
            window(6),
        ];
        assert_eq!(frontmost_pid(windows), Some(5));
        assert_eq!(frontmost_pid([]), None);
    }

    #[test]
    fn an_app_is_named_after_its_outermost_bundle() {
        assert_eq!(
            app_name("/Applications/Visual Studio Code.app/Contents/MacOS/Electron").as_deref(),
            Some("Visual Studio Code")
        );
        assert_eq!(
            app_name("/Applications/A.app/Contents/Helpers/B.app/Contents/MacOS/b").as_deref(),
            Some("A")
        );
        assert_eq!(app_name("/usr/local/bin/tool").as_deref(), Some("tool"));
    }

    #[test]
    fn the_running_process_resolves_to_its_own_path() {
        let path = process_path(std::process::id()).unwrap_or_default();
        assert!(Path::new(&path).is_file(), "{path}");
    }
}
