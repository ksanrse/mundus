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
    // Самопроверка окна без кликов и прав доступности: печатает окно, меню и
    // значок, по желанию выбирает пункт меню. Официальная сборка её не слушает.
    #[cfg(target_os = "macos")]
    if let Some(act) = std::env::var_os("MUNDUS_PROBE_CHECK") {
        if !data_guard::OFFICIAL_BUILD {
            check::after_launch(act.to_string_lossy().into_owned());
        }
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

#[cfg(target_os = "macos")]
mod check {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSRect, NSSize, NSString};

    pub fn after_launch(act: String) {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            dispatch2::DispatchQueue::main().exec_async(move || run(&act));
        });
    }

    fn text(value: Option<Retained<NSString>>) -> String {
        value.map(|v| v.to_string()).unwrap_or_default()
    }

    /// `act`: `list` или `Меню/Пункт`, который надо выбрать.
    fn run(act: &str) {
        // SAFETY: стандартные селекторы AppKit на главном потоке.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let policy: isize = msg_send![&app, activationPolicy];
            let active: bool = msg_send![&app, isActive];
            eprintln!("check: policy={policy} active={active}");
            let windows: Retained<AnyObject> = msg_send![&app, windows];
            let count: usize = msg_send![&windows, count];
            for index in 0..count {
                let window: Retained<AnyObject> = msg_send![&windows, objectAtIndex: index];
                let title: Option<Retained<NSString>> = msg_send![&window, title];
                let style: usize = msg_send![&window, styleMask];
                let frame: NSRect = msg_send![&window, frame];
                let min: NSSize = msg_send![&window, minSize];
                let mini: bool = msg_send![&window, isMiniaturized];
                let visible: bool = msg_send![&window, isVisible];
                eprint!(
                    "check: window '{}' style={style:#x} size={}x{} min={}x{} \
                     mini={mini} visible={visible}",
                    text(title),
                    frame.size.width,
                    frame.size.height,
                    min.width,
                    min.height
                );
                for (name, kind) in [("close", 0usize), ("minimize", 1), ("zoom", 2)] {
                    let button: Option<Retained<AnyObject>> =
                        msg_send![&window, standardWindowButton: kind];
                    if let Some(button) = button {
                        let enabled: bool = msg_send![&button, isEnabled];
                        let hidden: bool = msg_send![&button, isHidden];
                        eprint!(" {name}:enabled={enabled},hidden={hidden}");
                    }
                }
                eprintln!();
            }
            // `close`: нажать кнопку закрытия окна, как мышью.
            if act == "close" && count > 0 {
                let window: Retained<AnyObject> = msg_send![&windows, objectAtIndex: 0usize];
                let button: Option<Retained<AnyObject>> =
                    msg_send![&window, standardWindowButton: 0usize];
                if let Some(button) = button {
                    eprintln!("check: perform close button");
                    let _: () = msg_send![&button, performClick: std::ptr::null::<AnyObject>()];
                }
            }
            let icon: Option<Retained<AnyObject>> = msg_send![&app, applicationIconImage];
            if let Some(icon) = icon {
                let data: Option<Retained<objc2_foundation::NSData>> =
                    msg_send![&icon, TIFFRepresentation];
                if let Some(data) = data {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    data.to_vec().hash(&mut hasher);
                    eprintln!(
                        "check: icon bytes={} hash={:x}",
                        data.len(),
                        hasher.finish()
                    );
                }
            }
            let menu: Option<Retained<AnyObject>> = msg_send![&app, mainMenu];
            let Some(menu) = menu else {
                eprintln!("check: no main menu");
                return;
            };
            let tops: isize = msg_send![&menu, numberOfItems];
            for top in 0..tops {
                let item: Retained<AnyObject> = msg_send![&menu, itemAtIndex: top];
                let sub: Option<Retained<AnyObject>> = msg_send![&item, submenu];
                let Some(sub) = sub else { continue };
                let name: Option<Retained<NSString>> = msg_send![&sub, title];
                let name = text(name);
                let items: isize = msg_send![&sub, numberOfItems];
                for index in 0..items {
                    let entry: Retained<AnyObject> = msg_send![&sub, itemAtIndex: index];
                    let title: Option<Retained<NSString>> = msg_send![&entry, title];
                    let title = text(title);
                    if title.is_empty() {
                        continue;
                    }
                    let key: Option<Retained<NSString>> = msg_send![&entry, keyEquivalent];
                    let mask: usize = msg_send![&entry, keyEquivalentModifierMask];
                    eprintln!(
                        "check: menu {name}/{title} key='{}' mask={mask:#x}",
                        text(key)
                    );
                    if act == format!("{name}/{title}") {
                        eprintln!("check: perform {act}");
                        let _: () = msg_send![&sub, performActionForItemAtIndex: index];
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_secs(2));
                            dispatch2::DispatchQueue::main().exec_async(|| run("after"));
                        });
                        return;
                    }
                }
            }
        }
    }
}
