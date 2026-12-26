//! Read-only live-process enumeration and image-path containment checks.
//!
//! Processes are only ever opened with query rights and never terminated —
//! the cleanup never kills anything. Without an enumeration backend
//! (non-Windows) [`running_image_paths`] returns `None` and the scan fails
//! closed, preserving every candidate.

use std::path::{Path, PathBuf};

/// Live process image paths, enumerated read-only. `None` on platforms
/// without an enumeration backend — the scan then fails closed.
#[cfg(windows)]
pub(crate) fn running_image_paths() -> Option<Vec<PathBuf>> {
    Some(windows_images::snapshot())
}

#[cfg(not(windows))]
pub(crate) fn running_image_paths() -> Option<Vec<PathBuf>> {
    None
}

#[cfg(windows)]
fn normalize(path: &Path) -> String {
    // canonicalize resolves junctions and 8.3 short names; keep a plain
    // absolute fallback for paths that no longer exist on disk.
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .to_lowercase()
}

#[cfg(not(windows))]
fn normalize(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// `path` sits inside `dir` (case-insensitive on Windows, after
/// junction/8.3 normalization).
pub(crate) fn is_under(path: &Path, dir: &Path) -> bool {
    let path = normalize(path);
    let dir = normalize(dir);
    #[cfg(windows)]
    {
        path.starts_with(&format!("{dir}\\"))
    }
    #[cfg(not(windows))]
    {
        path.starts_with(&format!("{dir}/"))
    }
}

#[cfg(windows)]
mod windows_images {
    //! Read-only process enumeration (ToolHelp snapshot + image-path
    //! query), mirroring `installer::processes` without any terminate
    //! rights: processes are only ever opened for query and never killed.

    use std::path::PathBuf;

    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    pub fn snapshot() -> Vec<PathBuf> {
        let mut images = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return images;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut next = Process32FirstW(snap, &mut entry);
            while next.is_ok() {
                if let Some(path) = image_path(entry.th32ProcessID) {
                    images.push(path);
                }
                next = Process32NextW(snap, &mut entry);
            }
            let _ = CloseHandle(snap);
        }
        images
    }

    /// Full image path of `pid`; `None` when the process already exited or
    /// refuses the query (other users' system processes). The tombstone
    /// rename stays the in-use guard of last resort for those.
    fn image_path(pid: u32) -> Option<PathBuf> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = vec![0u16; 32768];
            let mut len = buffer.len() as u32;
            let result = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buffer.as_mut_ptr()),
                &mut len,
            );
            let _ = CloseHandle(handle);
            result.ok()?;
            Some(PathBuf::from(String::from_utf16_lossy(
                &buffer[..len as usize],
            )))
        }
    }
}
