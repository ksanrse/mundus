//! The window's own icon, when it must not be the executable's.
//!
//! gpui-fast gives every window the icon of the executable's resource 1 — the
//! product's mark — and has no window-level override on Windows. A demo
//! instance wears that mark drained of colour so it is told apart in the
//! taskbar and Alt+Tab; `MUNDUS_WINDOW_ICON` names the `.ico` and this module
//! puts it on the window.

use gpui::Window;

/// Puts `MUNDUS_WINDOW_ICON` on `window`, when the environment names one.
pub fn apply(window: &Window) {
    #[cfg(target_os = "windows")]
    windows::apply(window);
    #[cfg(not(target_os = "windows"))]
    let _ = window;
}

#[cfg(target_os = "windows")]
mod windows {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::ptr;

    use gpui::Window;

    /// `HWND`, which is an opaque handle.
    type Hwnd = isize;
    /// `HICON`, kept as a number for the same reason.
    type Hicon = isize;

    const WM_SETICON: u32 = 0x0080;
    /// The titlebar's and the taskbar button's icon.
    const ICON_SMALL: usize = 0;
    /// The task switcher's, and Alt+Tab's.
    const ICON_BIG: usize = 1;
    const IMAGE_ICON: u32 = 1;
    /// The file is an `.ico`, so Windows picks the frame nearest the size asked
    /// for. It does not share the handle: the caller owns it.
    const LR_LOADFROMFILE: u32 = 0x0010;

    thread_local! {
        /// The pair this process loaded last, so a second call can free the
        /// first: `LR_LOADFROMFILE` hands back an icon the caller owns.
        static LOADED: Cell<(Hicon, Hicon)> = const { Cell::new((0, 0)) };
    }

    #[link(name = "user32")]
    extern "system" {
        fn SendMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
        fn LoadImageW(
            instance: *mut c_void,
            name: *const u16,
            kind: u32,
            width: i32,
            height: i32,
            flags: u32,
        ) -> *mut c_void;
        fn GetDpiForWindow(hwnd: Hwnd) -> u32;
        fn DestroyIcon(icon: *mut c_void) -> i32;
    }

    fn hwnd(window: &Window) -> Option<Hwnd> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        }
    }

    pub(super) fn apply(window: &Window) {
        let Ok(path) = std::env::var("MUNDUS_WINDOW_ICON") else {
            return;
        };
        if path.trim().is_empty() {
            return;
        }
        let Some(hwnd) = hwnd(window) else { return };
        // The shell asks for a 16pt icon on the titlebar and a 32pt one in the
        // switcher; both are the design's own size multiplied by the monitor's
        // scale, which is what keeps a taskbar glyph sharp at 200%.
        let scale = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
        let mut wide: Vec<u16> = path.encode_utf16().collect();
        wide.push(0);
        let load = |points: i32| {
            let pixels = points * scale / 96;
            // SAFETY: `wide` is NUL-terminated and outlives the call.
            unsafe {
                LoadImageW(
                    ptr::null_mut(),
                    wide.as_ptr(),
                    IMAGE_ICON,
                    pixels,
                    pixels,
                    LR_LOADFROMFILE,
                )
            }
        };
        let small = load(16) as Hicon;
        let big = load(32) as Hicon;
        if small == 0 && big == 0 {
            return;
        }
        let previous = LOADED.with(|loaded| loaded.replace((small, big)));
        // SAFETY: both handles are this thread's icons, and the window is this
        // thread's window; `previous` is only ever a pair this process loaded.
        unsafe {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, small);
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, big);
            for handle in [previous.0, previous.1] {
                if handle != 0 {
                    DestroyIcon(handle as *mut c_void);
                }
            }
        }
    }
}
