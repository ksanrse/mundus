//! Пробный режим для замеров переноса (spike), в релиз не идёт.
//!
//! `MUNDUS_PROBE_OFFSCREEN=1`: окно ниже картинки рабочего стола и без
//! активации. У упакованного раннера NSH нет ключа `--headless`, поэтому это
//! делает сам модуль до `run_app`. `MUNDUS_STARTUP_TRACE=1`: отметки времени.

pub fn mark(label: &str) {
    if std::env::var_os("MUNDUS_STARTUP_TRACE").is_none() {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    eprintln!("boot: {label} at {now}");
}

pub fn install() {
    mark("native module");
    #[cfg(target_os = "macos")]
    if std::env::var_os("MUNDUS_PROBE_OFFSCREEN").is_some() {
        macos::offscreen();
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::runtime::{AnyObject, Bool, Imp, Sel};
    use objc2::{sel, ClassType, MainThreadMarker};
    use objc2_app_kit::NSApplication;

    type SetPolicy = extern "C" fn(*mut AnyObject, Sel, isize) -> Bool;
    static ORIGINAL: std::sync::OnceLock<SetPolicy> = std::sync::OnceLock::new();

    /// NSApplicationActivationPolicyProhibited.
    const PROHIBITED: isize = 2;

    extern "C" fn prohibited(app: *mut AnyObject, command: Sel, _policy: isize) -> Bool {
        match ORIGINAL.get() {
            Some(original) => original(app, command, PROHIBITED),
            None => Bool::NO,
        }
    }

    pub fn offscreen() {
        // Не на главном потоке окна прятать нечем — лучше не запускаться вовсе,
        // чем показать окно на чужом экране.
        let Some(mtm) = MainThreadMarker::new() else {
            eprintln!("probe: not on the main thread");
            std::process::exit(2);
        };
        let Some(method) = NSApplication::class().instance_method(sel!(setActivationPolicy:))
        else {
            std::process::exit(2);
        };
        // SAFETY: the replacement has the method's own signature and is set on
        // the main thread before the app exists.
        unsafe {
            let previous = method.implementation();
            let _ = ORIGINAL.set(std::mem::transmute::<Imp, SetPolicy>(previous));
            method.set_implementation(std::mem::transmute::<SetPolicy, Imp>(prohibited));
        }
        nsh_platform_apple::headless::enable(mtm);
        NSApplication::sharedApplication(mtm)
            .setActivationPolicy(objc2_app_kit::NSApplicationActivationPolicy::Prohibited);
    }
}
