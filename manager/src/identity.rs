//! The Manager's own names, in one place.
//!
//! A product rename must touch this file, `brand.mjs`/`engine-base::brand` on
//! the Engine side and the packaging scripts — not string literals scattered
//! through the tree. The client class is a role, not a framework: the Engine
//! accepts it next to the class managers installed before 0.10.27 send.

/// Window title, About heading and the packaged binary's description.
pub const PRODUCT_NAME: &str = "Mundus";

/// True when running an unpackaged or debug binary (local dev / demo).
pub fn is_dev_run() -> bool {
    if cfg!(debug_assertions) {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        !is_macos_app_bundle()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// True when the current executable lives inside a macOS `.app` bundle.
#[cfg(target_os = "macos")]
pub fn is_macos_app_bundle() -> bool {
    std::env::current_exe()
        .ok()
        .map(|path| path.to_string_lossy().contains(".app/Contents/MacOS/"))
        .unwrap_or(false)
}

/// Display name used for the window title and menu bar: `Mundus Dev` in local
/// development, `Mundus` in packaged releases.
pub fn app_name() -> &'static str {
    if is_dev_run() {
        "Mundus Dev"
    } else {
        PRODUCT_NAME
    }
}

/// The window's title: the product's name, unless the run names its own.
///
/// A demo instance and a soak run both set `MUNDUS_WINDOW_TITLE`. The
/// single-instance check in `lifecycle` keys on this exact string, so two
/// instances with different titles are two windows and neither reveals the
/// other — which is what lets `mundus-demo-1` and `mundus-demo-2` run side by
/// side. `MUNDUS_TRACE_TITLE` is the older name of the same override, kept so
/// the soak scripts keep working.
pub fn window_title() -> String {
    for name in ["MUNDUS_WINDOW_TITLE", "MUNDUS_TRACE_TITLE"] {
        if let Ok(title) = std::env::var(name) {
            let title = title.trim();
            if !title.is_empty() {
                return title.to_owned();
            }
        }
    }
    app_name().to_owned()
}

/// Identity the pages and the platform use (nsh.json carries the same id).
pub const BUNDLE_ID: &str = "computer.mundus.app";

/// The header the class travels in. Neutral like the class itself: the Engine
/// reads the same name from `engine_base::brand::CLIENT_CLASS_HEADER`.
pub const CLIENT_CLASS_HEADER: &str = "X-Client-Class";

/// The Manager's role on the Engine wire. Empty of both the old and the current
/// product name, so a rename never reaches the protocol.
pub const CLIENT_CLASS: &str = "manager";
