// Win32 active-window sampler. Portированно из services/usage-tracker (Phase E1
// refactor). Sync-API: caller вызывает `capture_foreground_window` из контекста
// `tokio::task::spawn_blocking`.

use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
};

pub const PLATFORM: &str = "windows";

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

pub fn capture_foreground_window_with_diagnostics(
    idle_threshold: Duration,
    diagnostics: &mut ProcessProbeDiagnostics,
) -> Result<Option<ForegroundWindowSample>, String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return Ok(None);
        }

        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return Ok(None);
        }

        let exe_path = process_image_path_into(pid, diagnostics)?;
        if exe_path.trim().is_empty() {
            return Ok(None);
        }

        let normalized_exe_path = normalize_exe_path(&exe_path);
        let process_name = Path::new(&exe_path)
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("")
            .to_string();
        let native_title = read_window_title(hwnd);
        let (window_title, is_private) =
            privacy_safe_window_title(hwnd, &process_name, native_title);
        let idle_duration = current_idle_duration()?;

        Ok(Some(ForegroundWindowSample {
            tracked_app_id: tracked_app_id_for(&exe_path),
            exe_path,
            normalized_exe_path,
            process_name,
            window_title,
            pid,
            is_idle: idle_duration >= idle_threshold,
            is_private,
        }))
    }
}

/// Image path of a live process. The media probe uses it to recognise an audio
/// session that renders in a child process of the foreground app.
pub(super) fn process_image_path(pid: u32) -> Result<String, String> {
    process_image_path_into(pid, &mut ProcessProbeDiagnostics::default())
}

fn process_image_path_into(
    pid: u32,
    diagnostics: &mut ProcessProbeDiagnostics,
) -> Result<String, String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
            .map_err(|error| error.to_string())?;
        let path = query_image_path(handle);
        let _ = CloseHandle(handle);
        diagnostics.process_path_queries = diagnostics.process_path_queries.saturating_add(1);
        path
    }
}

fn query_image_path(handle: HANDLE) -> Result<String, String> {
    unsafe {
        let mut buffer = vec![0u16; 2048];
        let mut size = buffer.len() as u32;
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .map_err(|error| error.to_string())?;
        Ok(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

thread_local! {
    static UI_AUTOMATION: RefCell<Option<IUIAutomation>> = const { RefCell::new(None) };
}

pub(super) fn is_supported_browser(process_name: &str) -> bool {
    matches!(
        process_name.to_ascii_lowercase().as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "chromium.exe"
            | "arc.exe"
            | "floorp.exe"
            | "librewolf.exe"
            | "waterfox.exe"
            | "zen.exe"
    )
}

fn browser_private_marker(process_name: &str) -> String {
    let browser = process_name
        .strip_suffix(".exe")
        .or_else(|| process_name.strip_suffix(".EXE"))
        .unwrap_or(process_name);
    format!("{browser} — private mode")
}

fn has_private_marker(title: &str) -> bool {
    let title = title.to_lowercase();
    [
        "incognito",
        "inprivate",
        "private browsing",
        "private window",
        "navigation privée",
        "navegación privada",
        "приватн",
        "инкогнито",
    ]
    .iter()
    .any(|marker| title.contains(marker))
}

fn titles_indicate_private(native_title: &str, accessible_title: &str) -> bool {
    has_private_marker(native_title)
        || has_private_marker(accessible_title)
        || accessible_title != native_title
}

fn accessible_window_title(hwnd: HWND) -> Result<String, String> {
    UI_AUTOMATION.with(|slot| {
        if slot.borrow().is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let automation: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                        .map_err(|error| error.to_string())?;
                *slot.borrow_mut() = Some(automation);
            }
        }
        let slot = slot.borrow();
        let automation = slot
            .as_ref()
            .ok_or_else(|| "UI Automation unavailable".to_string())?;
        let name = unsafe {
            automation
                .ElementFromHandle(hwnd)
                .and_then(|element| element.CurrentName())
                .map_err(|error| error.to_string())?
        };
        Ok(name.to_string())
    })
}

fn privacy_safe_window_title(
    hwnd: HWND,
    process_name: &str,
    native_title: Option<String>,
) -> (Option<String>, bool) {
    if !is_supported_browser(process_name) {
        return (native_title, false);
    }
    let marker = || Some(browser_private_marker(process_name));
    let Some(native_title) = native_title else {
        return (marker(), true);
    };
    let accessible_title = match accessible_window_title(hwnd) {
        Ok(title) if !title.trim().is_empty() => title,
        _ => return (marker(), true),
    };
    let accessible = accessible_title.trim();
    let private = titles_indicate_private(&native_title, accessible);
    if private {
        (marker(), true)
    } else {
        (Some(native_title), false)
    }
}

fn read_window_title(hwnd: HWND) -> Option<String> {
    unsafe {
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return None;
        }

        let mut buffer = vec![0u16; length as usize + 1];
        let written = GetWindowTextW(hwnd, &mut buffer);
        if written <= 0 {
            return None;
        }

        let title = String::from_utf16_lossy(&buffer[..written as usize]);
        let trimmed = title.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

/// How long the machine has gone without input, from the platform's own clock.
pub(super) fn current_idle_duration() -> Result<Duration, String> {
    unsafe {
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if !GetLastInputInfo(&mut info).as_bool() {
            return Err("GetLastInputInfo failed".to_string());
        }

        let now = GetTickCount64();
        Ok(Duration::from_millis(
            now.saturating_sub(info.dwTime as u64),
        ))
    }
}

pub fn normalize_exe_path(input: &str) -> String {
    input.trim().replace('/', "\\").to_ascii_lowercase()
}

/// App identity hashes the canonical exe path: version-looking
/// directories are stripped so an update that moves the exe — Squirrel
/// `app-1.0.x`, per-version browser dirs — keeps one tracked_app row instead
/// of spawning a duplicate. The shared domain identity rule merges
/// pre-change ids the same way at query time.
pub fn tracked_app_id_for(exe_path: &str) -> String {
    let normalized = normalize_exe_path(exe_path);
    let canonical = domain::app_identity::canonical_app_key(&normalized, "");
    let mut hasher = Sha256::new();
    hasher.update(format!("{PLATFORM}:{canonical}").as_bytes());
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_windows_paths() {
        assert_eq!(
            normalize_exe_path("C:/Games/Demo/Game.EXE"),
            "c:\\games\\demo\\game.exe"
        );
    }

    #[test]
    fn tracked_app_id_is_stable() {
        let first = tracked_app_id_for("C:/Games/Demo/Game.EXE");
        let second = tracked_app_id_for("c:\\games\\demo\\game.exe");
        assert_eq!(first, second);
    }

    #[test]
    fn tracked_app_id_survives_version_folder_updates() {
        // Regression: a Squirrel-style update moves the exe into a new
        // `app-<version>` dir — the app must keep one id, not double-list.
        let before =
            tracked_app_id_for("C:\\Users\\k\\AppData\\Local\\Discord\\app-1.0.1\\Discord.exe");
        let after =
            tracked_app_id_for("C:\\Users\\k\\AppData\\Local\\Discord\\app-1.0.2\\Discord.exe");
        assert_eq!(before, after);
        let other = tracked_app_id_for("C:\\Other\\Discord.exe");
        assert_ne!(before, other);
    }

    #[test]
    fn chromium_accessibility_prefix_marks_private_without_storing_it() {
        assert!(titles_indicate_private(
            "Facebook - Google Chrome",
            "Incognito - Facebook - Google Chrome"
        ));
        assert!(!titles_indicate_private(
            "Facebook - Google Chrome",
            "Facebook - Google Chrome"
        ));
        assert_eq!(
            browser_private_marker("chrome.exe"),
            "chrome — private mode"
        );
    }

    #[test]
    fn a_visible_window_query_reads_this_process() {
        // Regression: the foreground probe must resolve the image path of a live
        // process without the birth-time dance the session probe needed.
        let path = process_image_path(std::process::id()).unwrap();
        assert!(!path.trim().is_empty());
        assert!(normalize_exe_path(&path).ends_with(".exe"));
    }
}
