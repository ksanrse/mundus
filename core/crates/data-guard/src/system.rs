//! Where this user's live data really is, asked from the operating system and
//! not only from `HOME`/`APPDATA`: overriding a variable must not move the
//! fence. `None` when the system cannot say, which refuses everything.

use std::path::PathBuf;

use crate::LiveRoots;

/// `Kosmos` is the pre-rename name (MIGRATION(KOS-267)).
const LIVE_NAMES: [&str; 3] = ["Mundus", "Kosmos", "mundus-server"]; // MIGRATION(KOS-267)

pub(crate) fn live_roots() -> Option<LiveRoots> {
    let mut bases = system_bases()?;
    // A real session may move these; they only ever widen the fence.
    for name in env_bases() {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            bases.push(PathBuf::from(value));
        }
    }
    Some(LiveRoots::new(
        bases
            .iter()
            .flat_map(|base| LIVE_NAMES.iter().map(move |name| base.join(name)))
            .collect(),
    ))
}

#[cfg(windows)]
fn env_bases() -> &'static [&'static str] {
    &[]
}

#[cfg(target_os = "macos")]
fn env_bases() -> &'static [&'static str] {
    &[]
}

#[cfg(all(unix, not(target_os = "macos")))]
fn env_bases() -> &'static [&'static str] {
    &["XDG_CONFIG_HOME", "XDG_DATA_HOME"]
}

#[cfg(unix)]
fn system_bases() -> Option<Vec<PathBuf>> {
    let home = passwd_home()?;
    let mut bases = vec![home.join(".config"), home.join(".local/share")];
    if cfg!(target_os = "macos") {
        bases.push(home.join("Library/Application Support"));
    }
    Some(bases)
}

#[cfg(unix)]
fn passwd_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut buffer = vec![0 as libc::c_char; 64 * 1024];
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer refers to a live local of the advertised size.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() {
        return None;
    }
    // SAFETY: a non-null result means `entry` is filled and `pw_dir` is a
    // NUL-terminated string inside `buffer`.
    let directory = unsafe { std::ffi::CStr::from_ptr((*found).pw_dir) };
    let bytes = directory.to_bytes().to_vec();
    (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(windows)]
fn system_bases() -> Option<Vec<PathBuf>> {
    use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData};

    Some(vec![
        known_folder(&FOLDERID_RoamingAppData)?,
        known_folder(&FOLDERID_LocalAppData)?,
    ])
}

#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY};

    // SAFETY: the returned buffer is NUL-terminated and freed exactly once.
    unsafe {
        let wide = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(wide.as_wide()));
        CoTaskMemFree(Some(wide.0 as *const _));
        Some(path)
    }
}
