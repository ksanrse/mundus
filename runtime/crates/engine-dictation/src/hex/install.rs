use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::{base_url, build_client, read_discovery, DISCOVERY_FILENAME};

pub const HEX_RELEASE_BASE_URL_DEFAULT: &str = "https://anoma.ly";
pub const HEX_RELEASE_MANIFEST_PATH: &str = "/release/hex/desktop/stable.json";
const MAX_HEX_ARCHIVE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_HEX_ZIP_ENTRIES: usize = 16_384;

#[derive(Debug, Clone, Deserialize)]
pub struct HexReleaseDoc {
    pub release: HexReleaseInfo,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HexReleaseInfo {
    pub version: String,
    pub targets: HashMap<String, HexReleaseTarget>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HexReleaseTarget {
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledHexArtifact {
    pub version: String,
    pub executable: String,
    pub sha256: String,
    pub size: u64,
    pub release_tag: String,
}

pub fn hex_release_base_url() -> String {
    std::env::var("HEX_RELEASE_BASE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| HEX_RELEASE_BASE_URL_DEFAULT.to_owned())
}

pub fn hex_release_target() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos-arm64"
    } else if cfg!(windows) {
        "windows-x64"
    } else {
        "linux-x64"
    }
}

pub fn hex_executable_rel(target: &str) -> &'static str {
    match target {
        "macos-arm64" => "Hex.app/Contents/MacOS/hex",
        "windows-x64" => "hex.exe",
        _ => "hex",
    }
}

pub fn resolve_release_url(base: &str, target_url: &str) -> Result<reqwest::Url, String> {
    let trimmed = target_url.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return reqwest::Url::parse(trimmed).map_err(|e| format!("invalid release url: {e}"));
    }
    let root = if base.ends_with('/') {
        base.to_owned()
    } else {
        format!("{base}/")
    };
    let base_url = reqwest::Url::parse(&root).map_err(|e| format!("invalid base url: {e}"))?;
    base_url
        .join(trimmed)
        .map_err(|e| format!("invalid relative release url: {e}"))
}

pub async fn fetch_release_manifest() -> Result<(HexReleaseInfo, String), String> {
    let base = hex_release_base_url();
    let manifest_url = resolve_release_url(&base, HEX_RELEASE_MANIFEST_PATH)?;
    let client = engine_base::http::client_builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| format!("hex release client error: {e}"))?;
    let resp = client
        .get(manifest_url)
        .send()
        .await
        .map_err(|e| format!("failed to fetch Hex manifest: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Hex manifest HTTP {}", resp.status()));
    }
    let doc: HexReleaseDoc = resp
        .json()
        .await
        .map_err(|e| format!("invalid Hex manifest JSON: {e}"))?;
    Ok((doc.release, base))
}

pub async fn download_and_stage_hex(apps_app_dir: &Path) -> Result<InstalledHexArtifact, String> {
    let (release, base) = fetch_release_manifest().await?;
    let target = hex_release_target();
    let spec = release
        .targets
        .get(target)
        .ok_or_else(|| format!("Hex release missing target '{target}'"))?;
    let version = release.version.trim().trim_start_matches('v').to_owned();
    if version.is_empty() {
        return Err("Hex release version is empty".to_owned());
    }
    let executable_rel = hex_executable_rel(target);
    let url = resolve_release_url(&base, &spec.url)?;
    fs::create_dir_all(apps_app_dir).map_err(|e| format!("create app dir failed: {e}"))?;

    let download_path = apps_app_dir.join(format!(".hex-download-{}.tmp", std::process::id()));
    let _cleanup = TempPathGuard(download_path.clone());
    download_to_file(url, &download_path, spec.size).await?;
    engine_base::file_hash::verify_size_and_sha256(&download_path, spec.size, &spec.sha256)
        .map_err(|e| format!("Hex download verification failed: {e}"))?;

    let staging = apps_app_dir.join(format!(".staging-hex-{}", std::process::id()));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    if let Err(err) = stage_artifact(&download_path, &spec.url, &staging, executable_rel) {
        let _ = fs::remove_dir_all(&staging);
        return Err(err);
    }

    let final_dir = apps_app_dir.join(&version);
    if final_dir.exists() {
        fs::remove_dir_all(&final_dir).map_err(|e| format!("replace version dir failed: {e}"))?;
    }
    fs::rename(&staging, &final_dir).map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        format!("commit version dir failed: {e}")
    })?;

    Ok(InstalledHexArtifact {
        release_tag: format!("v{version}"),
        version,
        executable: executable_rel.to_owned(),
        sha256: spec.sha256.to_ascii_lowercase(),
        size: spec.size,
    })
}

async fn download_to_file(
    url: reqwest::Url,
    dest: &Path,
    expected_size: u64,
) -> Result<(), String> {
    if expected_size > MAX_HEX_ARCHIVE_BYTES {
        return Err("Hex release artifact exceeds size limit".to_owned());
    }
    let client = engine_base::http::client_builder()
        .timeout(Duration::from_secs(600))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("hex download client error: {e}"))?;
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Hex download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Hex download HTTP {}", resp.status()));
    }
    let mut file =
        fs::File::create(dest).map_err(|e| format!("create download file failed: {e}"))?;
    let mut total: u64 = 0;
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(45), resp.chunk())
        .await
        .map_err(|_| "Hex download timed out".to_owned())?
        .map_err(|e| format!("Hex download stream error: {e}"))?
    {
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_HEX_ARCHIVE_BYTES {
            return Err("Hex download exceeds size limit".to_owned());
        }
        file.write_all(&chunk)
            .map_err(|e| format!("write download failed: {e}"))?;
    }
    file.flush()
        .map_err(|e| format!("flush download failed: {e}"))?;
    Ok(())
}

fn stage_artifact(
    download_path: &Path,
    source_url: &str,
    staging: &Path,
    executable_rel: &str,
) -> Result<(), String> {
    fs::create_dir_all(staging).map_err(|e| format!("create staging failed: {e}"))?;
    let is_zip = source_url
        .split('?')
        .next()
        .unwrap_or(source_url)
        .to_ascii_lowercase()
        .ends_with(".zip")
        || starts_with_zip_magic(download_path);
    if is_zip {
        extract_zip_tree(download_path, staging)?;
    } else {
        let target_exe = staging.join(executable_rel);
        if let Some(parent) = target_exe.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create exe dir failed: {e}"))?;
        }
        fs::copy(download_path, &target_exe).map_err(|e| format!("copy binary failed: {e}"))?;
        ensure_executable_mode(&target_exe, 0o755)?;
    }
    let exe = staging.join(executable_rel);
    if !exe.is_file() {
        return Err(format!(
            "Hex executable missing after extract: {executable_rel}"
        ));
    }
    ensure_executable_mode(&exe, 0o755)?;
    Ok(())
}

fn starts_with_zip_magic(path: &Path) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).is_ok() && magic == [0x50, 0x4b, 0x03, 0x04]
}

fn extract_zip_tree(archive_path: &Path, staging: &Path) -> Result<(), String> {
    let file = fs::File::open(archive_path).map_err(|e| format!("open zip failed: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("invalid zip: {e}"))?;
    if zip.len() > MAX_HEX_ZIP_ENTRIES {
        return Err("Hex zip has too many entries".to_owned());
    }
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|e| format!("zip entry failed: {e}"))?;
        let Some(rel) = entry.enclosed_name().map(Path::to_path_buf) else {
            return Err("unsafe path in Hex zip".to_owned());
        };
        let target = staging.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| format!("mkdir failed: {e}"))?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        let unix_mode = entry.unix_mode();
        if is_unix_symlink(unix_mode) {
            extract_unix_symlink(&mut entry, &target)?;
            continue;
        }
        let mut out = fs::File::create(&target).map_err(|e| format!("create file failed: {e}"))?;
        io::copy(&mut entry, &mut out).map_err(|e| format!("extract file failed: {e}"))?;
        if let Some(mode) = unix_mode {
            let clean = mode & 0o777;
            if clean != 0 {
                ensure_executable_mode(&target, clean)?;
            }
        }
    }
    Ok(())
}

fn is_unix_symlink(unix_mode: Option<u32>) -> bool {
    unix_mode.is_some_and(|mode| (mode & 0o170000) == 0o120000)
}

#[cfg(unix)]
fn extract_unix_symlink(entry: &mut zip::read::ZipFile<'_>, target: &Path) -> Result<(), String> {
    // Windows has no symlink entries to check, so the import lives here
    // rather than at the top: an unused one fails `-D warnings` there.
    use std::path::Component;

    let mut link_target = String::new();
    entry
        .read_to_string(&mut link_target)
        .map_err(|e| format!("read symlink failed: {e}"))?;
    let trimmed = link_target.trim();
    let rel = Path::new(trimmed);
    if trimmed.is_empty() || rel.is_absolute() {
        return Err("unsafe absolute symlink in Hex zip".to_owned());
    }
    let mut depth: i32 = 0;
    for comp in rel.components() {
        match comp {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            _ => return Err("unsafe symlink component in Hex zip".to_owned()),
        }
        if depth < -4 {
            return Err("unsafe escaping symlink in Hex zip".to_owned());
        }
    }
    if target.symlink_metadata().is_ok() {
        let _ = fs::remove_file(target);
    }
    std::os::unix::fs::symlink(rel, target).map_err(|e| format!("create symlink failed: {e}"))
}

#[cfg(not(unix))]
fn extract_unix_symlink(_entry: &mut zip::read::ZipFile<'_>, _target: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn ensure_executable_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o777))
        .map_err(|e| format!("set permissions failed: {e}"))
}

#[cfg(not(unix))]
fn ensure_executable_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

pub fn find_system_hex_executable() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let system = PathBuf::from("/Applications/Hex.app/Contents/MacOS/hex");
        if system.is_file() {
            return Some(system);
        }
        if let Some(home) = std::env::var_os("HOME") {
            let user_app = PathBuf::from(home).join("Applications/Hex.app/Contents/MacOS/hex");
            if user_app.is_file() {
                return Some(user_app);
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local);
            for rel in ["Programs/Hex/hex.exe", "hex/hex.exe"] {
                let candidate = base.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub(crate) fn find_installed_hex_executable(data_dir: &Path) -> Option<PathBuf> {
    let mut roots = vec![data_dir.join("Apps")];
    if let Some(local) = engine_base::data_dir::mundus_local_data_dir() {
        roots.push(local.join("Apps"));
    }
    for root in roots {
        let app_dir = root.join("computer.mundus.dictation");
        let Ok(bytes) = fs::read(app_dir.join("install.json")) else {
            continue;
        };
        let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let Some(version) = val.get("version").and_then(Value::as_str) else {
            continue;
        };
        let Some(exe_rel) = val.get("executable").and_then(Value::as_str) else {
            continue;
        };
        let exe = app_dir.join(version).join(exe_rel);
        if exe.is_file() {
            return Some(exe);
        }
    }
    find_system_hex_executable()
}

pub(crate) fn spawn_hex_detached(executable: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new(executable)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new(executable).spawn()?;
    }
    Ok(())
}

pub async fn quit_hex(support_dir: &Path) {
    let Ok(record) = read_discovery(support_dir) else {
        return;
    };
    let client = build_client();
    let url = format!("{}/control", base_url(record.port));
    let _ = client
        .post(&url)
        .bearer_auth(&record.token)
        .json(&json!({ "version": 4, "command": "quit", "force": true }))
        .send()
        .await;
    for _ in 0..20 {
        if !pid_alive(record.pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(125)).await;
    }
    if pid_alive(record.pid) {
        terminate_pid(record.pid);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = fs::remove_file(support_dir.join(DISCOVERY_FILENAME));
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    let Ok(pid_i32) = i32::try_from(pid) else {
        return false;
    };
    if pid_i32 <= 0 {
        return false;
    }
    unsafe { libc::kill(pid_i32, 0) == 0 }
}

#[cfg(unix)]
fn terminate_pid(pid: u32) {
    if let Ok(pid_i32) = i32::try_from(pid) {
        if pid_i32 > 0 {
            unsafe {
                libc::kill(pid_i32, libc::SIGTERM);
            }
        }
    }
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code).is_ok();
        let _ = CloseHandle(handle);
        ok && code == STILL_ACTIVE
    }
}

#[cfg(windows)]
fn terminate_pid(pid: u32) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F", "/T"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

struct TempPathGuard(PathBuf);

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
