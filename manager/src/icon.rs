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
    #[cfg(not(target_os = "macos"))]
    let _ = variant;
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_char, c_void};

    const LIGHT_PNG: &[u8] = include_bytes!("../assets/app-icons/light.png");
    const DARK_PNG: &[u8] = include_bytes!("../assets/app-icons/dark.png");
    const COLOR_PNG: &[u8] = include_bytes!("../assets/app-icons/color.png");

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
