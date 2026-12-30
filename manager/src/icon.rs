//! Значок приложения по выбору человека: светлый, тёмный, цветной или тот,
//! что лежит в бандле. Значок в Dock меняется только на главном потоке.

const ICON_PREF_FILE: &str = "manager-app-icon.txt";

/// Sanitises an icon preference to one of the four known variants.
pub fn normalize_app_icon(raw: &str) -> &'static str {
    match raw.trim() {
        "light" => "light",
        "dark" => "dark",
        "color" => "color",
        _ => "dynamic",
    }
}

/// Reads the persisted app icon choice, defaulting to `"dynamic"`.
pub fn saved_app_icon() -> String {
    let Some(home) = crate::engine::data_home() else {
        return "dynamic".into();
    };
    std::fs::read_to_string(home.join(ICON_PREF_FILE))
        .ok()
        .map(|s| normalize_app_icon(&s).to_owned())
        .unwrap_or_else(|| "dynamic".into())
}

/// Persists and applies the chosen app icon (`dynamic`, `light`, `dark`, `color`).
pub fn set_app_icon(choice: &str) -> &'static str {
    let variant = normalize_app_icon(choice);
    if let Some(home) = crate::engine::data_home() {
        let _ = std::fs::create_dir_all(&home);
        let _ = std::fs::write(home.join(ICON_PREF_FILE), variant);
    }
    apply_app_icon(variant);
    variant
}

/// Handles the `settings.appIcon` bridge command: persists, applies, and emits the updated state.
pub fn handle_app_icon_command(
    args: &serde_json::Value,
    state: &std::sync::Mutex<serde_json::Value>,
    context: &crate::events::Events,
) {
    let choice = args
        .get("value")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("dynamic");
    let variant = set_app_icon(choice);
    if let Ok(mut guard) = state.lock() {
        guard["settings"]["appIcon"] = serde_json::json!(variant);
        context.emit("state", guard.clone());
    }
}

/// Applies the persisted app icon choice on startup.
pub fn apply_saved_app_icon() {
    let variant = saved_app_icon();
    apply_app_icon(&variant);
}

fn apply_app_icon(variant: &str) {
    #[cfg(target_os = "macos")]
    {
        let variant = normalize_app_icon(variant);
        dispatch2::DispatchQueue::main().exec_async(move || macos::apply_app_icon(variant));
    }
    #[cfg(target_os = "windows")]
    {
        let variant = normalize_app_icon(variant);
        windows::apply_app_icon(variant);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = variant;
}

#[cfg(target_os = "macos")]
const LIGHT_PNG: &[u8] = include_bytes!("../assets/app-icons/light.png");
#[cfg(target_os = "macos")]
const DARK_PNG: &[u8] = include_bytes!("../assets/app-icons/dark.png");
#[cfg(target_os = "macos")]
const COLOR_PNG: &[u8] = include_bytes!("../assets/app-icons/color.png");

#[cfg(target_os = "windows")]
const LIGHT_PNG: &[u8] = include_bytes!("../assets/app-icons/windows/light.png");
#[cfg(target_os = "windows")]
const DARK_PNG: &[u8] = include_bytes!("../assets/app-icons/windows/dark.png");
#[cfg(target_os = "windows")]
const COLOR_PNG: &[u8] = include_bytes!("../assets/app-icons/windows/color.png");

#[cfg(target_os = "macos")]
mod macos {
    use super::{COLOR_PNG, DARK_PNG, LIGHT_PNG};
    use std::ffi::{c_char, c_void};

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
    }

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    unsafe fn is_dark_appearance(app: *mut c_void) -> bool {
        let msg0: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let msg0_cstr: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        let appearance = msg0(app, sel_registerName(c"effectiveAppearance".as_ptr()));
        if appearance.is_null() {
            return true;
        }
        let name = msg0(appearance, sel_registerName(c"name".as_ptr()));
        if name.is_null() {
            return true;
        }
        let utf8 = msg0_cstr(name, sel_registerName(c"UTF8String".as_ptr()));
        if utf8.is_null() {
            return true;
        }
        std::ffi::CStr::from_ptr(utf8)
            .to_string_lossy()
            .contains("Dark")
    }

    /// True when this process runs inside an `.app` bundle that ships a compiled
    /// `Assets.car` (both packaged releases and `Mundus Dev.app` from `just demo`),
    /// so macOS can render the native Liquid Glass adaptive icon itself.
    fn has_compiled_asset_catalog() -> bool {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let Some(contents) = exe.parent().and_then(|p| p.parent()) else {
            return false;
        };
        contents.join("Resources").join("Assets.car").is_file()
    }

    pub fn apply_app_icon(variant: &str) {
        unsafe {
            let msg0: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
                std::mem::transmute(objc_msgSend as *const ());
            let msg1_ptr: unsafe extern "C" fn(
                *mut c_void,
                *mut c_void,
                *mut c_void,
            ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());
            let msg1_void: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
                std::mem::transmute(objc_msgSend as *const ());
            let msg2_data: unsafe extern "C" fn(
                *mut c_void,
                *mut c_void,
                *const c_void,
                usize,
            ) -> *mut c_void = std::mem::transmute(objc_msgSend as *const ());

            let ns_app_cls = objc_getClass(c"NSApplication".as_ptr());
            let app = msg0(ns_app_cls, sel_registerName(c"sharedApplication".as_ptr()));
            if app.is_null() {
                return;
            }
            let set_icon_sel = sel_registerName(c"setApplicationIconImage:".as_ptr());
            let bytes = match variant {
                "light" => Some(LIGHT_PNG),
                "dark" => Some(DARK_PNG),
                "color" => Some(COLOR_PNG),
                // Without a compiled `Assets.car` (raw `cargo run`), `nil` falls back
                // to the generic macOS `exec` icon — apply the matching theme PNG.
                _ if !has_compiled_asset_catalog() => Some(if is_dark_appearance(app) {
                    DARK_PNG
                } else {
                    LIGHT_PNG
                }),
                _ => None,
            };
            let Some(png) = bytes else {
                // `nil` restores the bundle's native adaptive macOS icon (`Assets.car`).
                msg1_void(app, set_icon_sel, std::ptr::null_mut());
                return;
            };
            let ns_data_cls = objc_getClass(c"NSData".as_ptr());
            let data = msg2_data(
                ns_data_cls,
                sel_registerName(c"dataWithBytes:length:".as_ptr()),
                png.as_ptr().cast(),
                png.len(),
            );
            if data.is_null() {
                return;
            }
            let ns_image_cls = objc_getClass(c"NSImage".as_ptr());
            let alloc = msg0(ns_image_cls, sel_registerName(c"alloc".as_ptr()));
            let image = msg1_ptr(alloc, sel_registerName(c"initWithData:".as_ptr()), data);
            if !image.is_null() {
                msg1_void(app, set_icon_sel, image);
                let _ = msg0(image, sel_registerName(c"release".as_ptr()));
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::{COLOR_PNG, DARK_PNG, LIGHT_PNG};
    use std::ffi::c_void;
    use std::sync::Mutex;

    type Hwnd = *mut c_void;
    type Hicon = *mut c_void;
    type Hkey = isize;
    type Bool = i32;

    const WM_SETICON: u32 = 0x0080;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const SM_CXSMICON: i32 = 49;
    const SM_CYSMICON: i32 = 50;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const HKEY_CURRENT_USER: Hkey = -0x7fff_ffff_isize; // 0x8000_0001
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;

    static ACTIVE_ICONS: Mutex<(usize, usize)> = Mutex::new((0, 0));

    #[link(name = "user32")]
    extern "system" {
        fn CreateIconFromResourceEx(
            presbits: *const u8,
            dw_res_size: u32,
            f_icon: Bool,
            dw_ver: u32,
            cx_desired: i32,
            cy_desired: i32,
            flags: u32,
        ) -> Hicon;
        fn DestroyIcon(hicon: Hicon) -> Bool;
        fn EnumWindows(
            enum_func: unsafe extern "system" fn(Hwnd, isize) -> Bool,
            lparam: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, process_id: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: Hwnd) -> Bool;
        fn GetSystemMetrics(index: i32) -> i32;
        fn SendMessageTimeoutW(
            hwnd: Hwnd,
            msg: u32,
            wparam: usize,
            lparam: isize,
            flags: u32,
            timeout: u32,
            result: *mut usize,
        ) -> isize;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: Hkey,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn is_dark_theme() -> bool {
        let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let value = wide("AppsUseLightTheme");
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        status != 0 || data == 0
    }

    fn png_for_variant(variant: &str) -> &'static [u8] {
        match variant {
            "light" => LIGHT_PNG,
            "dark" => DARK_PNG,
            "color" => COLOR_PNG,
            _ => {
                if is_dark_theme() {
                    DARK_PNG
                } else {
                    LIGHT_PNG
                }
            }
        }
    }

    fn create_icon(png: &[u8], width: i32, height: i32) -> Hicon {
        let Ok(len) = u32::try_from(png.len()) else {
            return std::ptr::null_mut();
        };
        unsafe { CreateIconFromResourceEx(png.as_ptr(), len, 1, 0x0003_0000, width, height, 0) }
    }

    struct ApplyCtx {
        pid: u32,
        big: Hicon,
        small: Hicon,
        applied: usize,
    }

    unsafe extern "system" fn enum_window_proc(hwnd: Hwnd, lparam: isize) -> Bool {
        let ctx = &mut *(lparam as *mut ApplyCtx);
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == ctx.pid && IsWindowVisible(hwnd) != 0 {
            let mut result = 0usize;
            if !ctx.big.is_null() {
                SendMessageTimeoutW(
                    hwnd,
                    WM_SETICON,
                    ICON_BIG,
                    ctx.big as isize,
                    SMTO_ABORTIFHUNG,
                    500,
                    &mut result,
                );
            }
            if !ctx.small.is_null() {
                SendMessageTimeoutW(
                    hwnd,
                    WM_SETICON,
                    ICON_SMALL,
                    ctx.small as isize,
                    SMTO_ABORTIFHUNG,
                    500,
                    &mut result,
                );
            }
            ctx.applied += 1;
        }
        1
    }

    fn apply_to_process_windows(big: Hicon, small: Hicon) -> usize {
        let mut ctx = ApplyCtx {
            pid: unsafe { GetCurrentProcessId() },
            big,
            small,
            applied: 0,
        };
        unsafe {
            EnumWindows(enum_window_proc, (&mut ctx as *mut ApplyCtx) as isize);
        }
        ctx.applied
    }

    pub fn apply_app_icon(variant: &str) {
        let png = png_for_variant(variant);
        let (sm_w, sm_h) = unsafe {
            (
                GetSystemMetrics(SM_CXSMICON).max(16),
                GetSystemMetrics(SM_CYSMICON).max(16),
            )
        };
        let big = create_icon(png, 0, 0);
        let small = create_icon(png, sm_w, sm_h);
        if big.is_null() && small.is_null() {
            return;
        }

        let prev = {
            let Ok(mut guard) = ACTIVE_ICONS.lock() else {
                return;
            };
            let prev = *guard;
            *guard = (big as usize, small as usize);
            prev
        };

        let applied = apply_to_process_windows(big, small);

        unsafe {
            if prev.0 != 0 {
                DestroyIcon(prev.0 as Hicon);
            }
            if prev.1 != 0 {
                DestroyIcon(prev.1 as Hicon);
            }
        }

        if applied == 0 {
            // At startup `Manager::start()` can run before the window is visible;
            // retry briefly until the window appears.
            std::thread::spawn(|| {
                for _ in 0..15 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    let (b, s) = match ACTIVE_ICONS.lock() {
                        Ok(g) => *g,
                        Err(_) => return,
                    };
                    if b == 0 && s == 0 {
                        return;
                    }
                    if apply_to_process_windows(b as Hicon, s as Hicon) > 0 {
                        return;
                    }
                }
            });
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn creates_hicon_from_every_embedded_png() {
            for png in [LIGHT_PNG, DARK_PNG, COLOR_PNG] {
                let big = create_icon(png, 0, 0);
                assert!(!big.is_null(), "expected non-null big HICON");
                let small = create_icon(png, 16, 16);
                assert!(!small.is_null(), "expected non-null small HICON");
                unsafe {
                    DestroyIcon(big);
                    DestroyIcon(small);
                }
            }
        }
    }
}
