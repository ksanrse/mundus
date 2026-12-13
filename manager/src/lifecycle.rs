//! What closing the window means, per OS.
//!
//! The Manager is only the interface: closing its window must not touch the
//! Engine, which is a process of its own and keeps recording usage with no
//! window open. On macOS, the Engine lives outside the Manager process, so
//! closing or hiding the window (`×`, `Cmd+W`, `Cmd+H`, `Cmd+Q`) quits only
//! the Manager GUI process (`cx.quit()`), removing both the window and the
//! Dock icon immediately while the Engine keeps running in the background
//! («Открыть интерфейс» opens a fresh Manager window). Windows has no separate
//! menu-bar helper process — the tray belongs to the Engine — so closing the
//! window hides it and the process stays behind; a second launch finds the
//! window and reveals it.

use gpui::{App, Window};

/// Quits the Manager GUI process. On macOS, drops back to `Accessory` first so
/// the Dock tile vanishes immediately while `mundus-engine` keeps running as
/// a background `UIElement`.
pub fn quit_gui(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
    cx.quit();
}

/// Close request: the caption button, the app menu, the taskbar, Alt+F4.
pub fn request_close(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "windows")]
    {
        let _ = cx;
        windows::hide(window);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = window;
        quit_gui(cx);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = cx;
        window.remove_window();
    }
}

/// The platform asks before it takes the window away: on Windows the answer is
/// always "no" so the hidden window keeps the interface one click away; on
/// macOS closing the window quits the Manager GUI process cleanly so no empty
/// Dock icon lingers behind.
pub fn guard_close(window: &Window, cx: &App) {
    #[cfg(target_os = "windows")]
    {
        window.on_window_should_close(cx, |window, _cx| {
            windows::hide(window);
            false
        });
    }
    #[cfg(target_os = "macos")]
    {
        window.on_window_should_close(cx, |_window, cx| {
            quit_gui(cx);
            true
        });
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                quit_gui(cx);
            }
        })
        .detach();
        cx.on_app_quit(|cx| {
            cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
            async {}
        })
        .detach();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = (window, cx);
}

/// Remembers the window whose visibility the pill loop watches, so a hidden
/// window with no Engine behind it can leave instead of lingering unseen.
pub fn remember(window: &Window) {
    #[cfg(target_os = "windows")]
    windows::remember(window);
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

/// True when another Manager already runs: it is shown and this process should
/// leave without touching the Engine.
pub fn reveal_existing(title: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::reveal(title)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = title;
        false
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::cell::Cell;
    use std::ffi::c_void;

    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    thread_local! {
        /// The window the app opened, kept as a raw handle so it can be found
        /// again without an entity.
        static MAIN: Cell<isize> = const { Cell::new(0) };
    }

    fn hwnd(window: &Window) -> Option<*mut c_void> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get() as *mut c_void)
    }

    pub(super) fn remember(window: &Window) {
        if let Some(raw) = hwnd(window) {
            MAIN.with(|main| main.set(raw as isize));
        }
    }

    pub(super) fn hide(window: &Window) {
        if let Some(raw) = hwnd(window) {
            unsafe { ShowWindow(raw, SW_HIDE) };
        }
    }

    /// True when a window of *this binary* with `title` is already open: it is
    /// revealed and the caller leaves. The title alone is not enough — a dev
    /// build and the installed app both name their window «Mundus», and
    /// revealing the other's window leaves the person at a window this process
    /// never drew (and a stale one at that); each binary reveals only its own.
    pub(super) fn reveal(title: &str) -> bool {
        let mut search = Search {
            title: title.encode_utf16().collect(),
            own: std::env::current_exe()
                .ok()
                .and_then(|path| path.canonicalize().ok()),
            found: std::ptr::null_mut(),
        };
        search.title.push(0);
        unsafe {
            EnumWindows(enum_window, &mut search as *mut Search as isize);
        }
        if search.found.is_null() {
            return false;
        }
        unsafe {
            ShowWindow(search.found, SW_RESTORE);
            SetForegroundWindow(search.found);
        }
        true
    }

    struct Search {
        title: Vec<u16>,
        own: Option<std::path::PathBuf>,
        found: *mut c_void,
    }

    /// The window of our own binary with the title being looked for, if any.
    unsafe extern "system" fn enum_window(window: *mut c_void, lparam: isize) -> i32 {
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut text = [0u16; 512];
        let len = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
        if len > 0 && text[..len as usize] == search.title[..search.title.len() - 1] {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            if pid != 0 && same_binary(pid, search.own.as_deref()) {
                search.found = window;
                return 0;
            }
        }
        1
    }

    /// Whether `pid` runs the same executable as this process.
    fn same_binary(pid: u32, own: Option<&std::path::Path>) -> bool {
        let Some(own) = own else { return false };
        let Some(other) = process_image(pid) else {
            return false;
        };
        other
            .to_string_lossy()
            .eq_ignore_ascii_case(&own.to_string_lossy())
    }

    /// The executable path of `pid`, canonicalized for comparison.
    fn process_image(pid: u32) -> Option<std::path::PathBuf> {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut buffer = [0u16; 1024];
            let mut size = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut size);
            CloseHandle(process);
            if ok == 0 {
                return None;
            }
            let path = String::from_utf16_lossy(&buffer[..size as usize]);
            std::path::PathBuf::from(path).canonicalize().ok()
        }
    }

    const SW_HIDE: i32 = 0;
    const SW_RESTORE: i32 = 9;

    #[link(name = "user32")]
    extern "system" {
        fn ShowWindow(window: *mut c_void, command: i32) -> i32;
        fn SetForegroundWindow(window: *mut c_void) -> i32;
        fn EnumWindows(
            callback: unsafe extern "system" fn(*mut c_void, isize) -> i32,
            lparam: isize,
        ) -> i32;
        fn GetWindowTextW(window: *mut c_void, text: *mut u16, max: i32) -> i32;
        fn GetWindowThreadProcessId(window: *mut c_void, pid: *mut u32) -> u32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            name: *mut u16,
            size: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
}
