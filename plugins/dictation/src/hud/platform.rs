//! Platform-specific overlay and window shaping for the dictation pill HUD.

/// A "transparent" window on Windows is not transparent to DWM: it paints its
/// own backdrop across the whole HUD, which is the milky rectangle that used to
/// hang around the pill. The renderer already draws the pill with per-pixel
/// alpha, so the window is simply shaped to the plate — a stadium as wide as
/// the plate plus room for its shadow, where DWM has nothing left to paint.
#[cfg(target_os = "windows")]
pub(super) mod windows {
    use std::ffi::c_void;

    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use crate::render::{HEIGHT, WIDTH};

    /// Room around the plate for the shader's drop shadow. 18 pt out the
    /// shadow is already below 1/255, so the cut cannot be seen.
    const MARGIN: f32 = 18.0;

    fn hwnd(window: &Window) -> Option<*mut c_void> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return None;
        };
        Some(win32.hwnd.get() as *mut c_void)
    }

    /// Nothing to draw: an empty region, which is no visible area and no
    /// hit-testing, and the window itself hidden.
    pub fn hide(window: &Window) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            if region != 0 && SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
            ShowWindow(hwnd, SW_HIDE);
        }
    }

    /// Back on screen without taking the focus: `SW_SHOWNA` is "show, do not
    /// activate" — the pill must never pull the person out of what they type in.
    pub fn show(window: &Window) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        unsafe {
            ShowWindow(hwnd, SW_SHOWNA);
        }
    }

    pub fn shape(window: &Window, plate: (f32, f32)) {
        let Some(hwnd) = hwnd(window) else {
            return;
        };
        if plate.0 < 1.0 || plate.1 < 1.0 {
            return;
        }
        let width = plate.0 + MARGIN * 2.0;
        let height = plate.1 + MARGIN * 2.0;
        let left = ((WIDTH as f32 - width) / 2.0).round();
        let top = ((HEIGHT as f32 - height) / 2.0).round();
        let (right, bottom) = (left + width.round(), top + height.round());
        if std::env::var_os("MUNDUS_PILL_DUMP").is_some() {
            super::log(&format!(
                "shape {:.0}x{:.0} rgn {left:.0},{top:.0},{right:.0},{bottom:.0}",
                plate.0, plate.1
            ));
        }
        let corner = height.round();
        unsafe {
            let region = CreateRoundRectRgn(
                left as i32,
                top as i32,
                right as i32,
                bottom as i32,
                corner as i32,
                corner as i32,
            );
            if region == 0 {
                return;
            }
            // Windows owns the region once it is set; only a failure frees it.
            if SetWindowRgn(hwnd, region, 1) == 0 {
                DeleteObject(region);
            }
        }
    }

    #[link(name = "user32")]
    extern "system" {
        fn SetWindowRgn(window: *mut c_void, region: isize, redraw: i32) -> i32;
        fn ShowWindow(window: *mut c_void, command: i32) -> i32;
    }

    /// Hide with no animation and no activation bookkeeping.
    const SW_HIDE: i32 = 0;
    /// Show without activating: the pill never takes the person's focus.
    const SW_SHOWNA: i32 = 8;

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> isize;
        fn CreateRoundRectRgn(
            left: i32,
            top: i32,
            right: i32,
            bottom: i32,
            width: i32,
            height: i32,
        ) -> isize;
        fn DeleteObject(object: isize) -> i32;
    }
}

#[cfg(target_os = "macos")]
pub(super) mod macos {
    use std::ffi::c_void;

    use gpui::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    pub fn overlay(window: &Window) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(view) = handle.as_raw() else {
            return;
        };
        unsafe {
            let view = view.ns_view.as_ptr();
            let ns_window = msg0(view, c"window".as_ptr());
            if ns_window.is_null() {
                return;
            }
            msg_bool(ns_window, c"setIgnoresMouseEvents:".as_ptr(), true);
            msg_bool(ns_window, c"setHasShadow:".as_ptr(), false);
            msg_bool(ns_window, c"setOpaque:".as_ptr(), false);
            msg_bool(ns_window, c"setHidesOnDeactivate:".as_ptr(), false);
            // Above the Dock, and still there when another app is in front.
            msg_i64(ns_window, c"setLevel:".as_ptr(), 25);
            msg_u64(ns_window, c"setCollectionBehavior:".as_ptr(), 1 | 16 | 256);
            msg0(ns_window, c"orderFrontRegardless".as_ptr());
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct CGPoint {
        pub x: f64,
        pub y: f64,
    }

    /// The pointer's place in the screen coordinates CoreGraphics reports, the
    /// same ones GPUI lays its displays out in.
    pub unsafe fn pointer() -> Option<(f32, f32)> {
        let event = CGEventCreate(std::ptr::null_mut());
        if event.is_null() {
            return None;
        }
        let place = CGEventGetLocation(event);
        CFRelease(event);
        Some((place.x as f32, place.y as f32))
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *mut c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(value: *const c_void);
    }

    unsafe fn msg0(obj: *mut c_void, sel: *const i8) -> *mut c_void {
        let sel = sel_registerName(sel);
        let call: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        call(obj, sel)
    }

    unsafe fn msg_bool(obj: *mut c_void, sel: *const i8, value: bool) {
        let sel = sel_registerName(sel);
        let call: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
            std::mem::transmute(objc_msgSend as *const ());
        call(obj, sel, value);
    }

    unsafe fn msg_i64(obj: *mut c_void, sel: *const i8, value: i64) {
        let sel = sel_registerName(sel);
        let call: unsafe extern "C" fn(*mut c_void, *mut c_void, i64) =
            std::mem::transmute(objc_msgSend as *const ());
        call(obj, sel, value);
    }

    unsafe fn msg_u64(obj: *mut c_void, sel: *const i8, value: u64) {
        let sel = sel_registerName(sel);
        let call: unsafe extern "C" fn(*mut c_void, *mut c_void, u64) =
            std::mem::transmute(objc_msgSend as *const ());
        call(obj, sel, value);
    }

    #[link(name = "objc")]
    extern "C" {
        fn sel_registerName(name: *const i8) -> *mut c_void;
        fn objc_msgSend();
    }
}
