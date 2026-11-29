//! `engine-manifest.json` validation and file hashing for `install` —
//! in-process port of `Assert-Manifest`/`Get-EngineSha256` from the removed
//! install-engine.ps1. The manifest is written by
//! `desktop/scripts/engine-distribution.mjs` next to the staged payload.

use std::path::Path;

use semver::Version;

const PRODUCTS: [&str; 1] = ["mundus-engine"];

#[derive(Debug)]
pub struct ManifestFile {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug)]
pub struct Manifest {
    pub version: Version,
    pub files: Vec<ManifestFile>,
}

/// `X.Y.Z` or a nightly `X.Y.Z-nightly.N` — the shapes the installer's pointer
/// writes, and exactly the names a version directory may carry. One owner:
/// `engine_indexes::install_layout::install_root_version` decides.
pub(crate) use engine_indexes::install_layout::install_root_version as strict_version;

fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_sha256(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn load(path: &Path) -> Result<Manifest, String> {
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).map_err(|e| format!("read {path:?}: {e}"))?)
            .map_err(|e| format!("invalid engine manifest: {e}"))?;
    let err = "invalid engine manifest";
    if raw.get("schema_version").and_then(|v| v.as_u64()) != Some(1)
        || !PRODUCTS.contains(&raw.get("product").and_then(|v| v.as_str()).unwrap_or(""))
    {
        return Err(err.into());
    }
    let version = raw
        .get("version")
        .and_then(|v| v.as_str())
        .and_then(strict_version)
        .ok_or(err)?;
    let files = raw.get("files").and_then(|v| v.as_array()).ok_or(err)?;
    if files.is_empty() {
        return Err("engine manifest files are required".into());
    }
    let mut parsed = Vec::with_capacity(files.len());
    for file in files {
        let name = file.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let sha256 = file.get("sha256").and_then(|v| v.as_str()).unwrap_or("");
        // as_u64 rejects floats like the PowerShell int/long check did.
        let size = file.get("size").and_then(|v| v.as_u64());
        if !valid_file_name(name) || !valid_sha256(sha256) || size.is_none() {
            return Err("invalid engine manifest file".into());
        }
        parsed.push(ManifestFile {
            name: name.to_owned(),
            sha256: sha256.to_ascii_lowercase(),
            size: size.unwrap_or_default(),
        });
    }
    Ok(Manifest {
        version,
        files: parsed,
    })
}

#[cfg(test)]
pub fn sha256_hex(path: &Path) -> Result<String, String> {
    crate::file_hash::file_sha256(path).map_err(|e| format!("hash {path:?}: {e}"))
}

/// Size+sha256 equality — the "file untampered" check for both the staged
/// payload and the installed copy.
pub fn verify_file(path: &Path, file: &ManifestFile) -> Result<(), String> {
    std::fs::metadata(path).map_err(|e| format!("engine file missing: {} ({e})", file.name))?;
    crate::file_hash::verify_size_and_sha256(path, file.size, &file.sha256).map_err(|e| match e {
        crate::file_hash::VerifyError::Io(e) => format!("hash {path:?}: {e}"),
        _ => format!("engine file mismatch: {}", file.name),
    })
}

/// All manifest files verified under `root` — the `Test-InstalledEngine`
/// content check.
pub fn verify_installed(version_root: &Path, manifest: &Manifest) -> bool {
    manifest
        .files
        .iter()
        .all(|file| verify_file(&version_root.join(&file.name), file).is_ok())
}

/// Same name=sha256 set on both sides — the `Test-SameEngineBuild` port.
/// A same-version rebuild differs here and must be replaced.
pub fn same_build(version_root: &Path, expected: &Manifest) -> bool {
    let Ok(installed) = load(&version_root.join("engine-manifest.json")) else {
        return false;
    };
    let key = |files: &[ManifestFile]| {
        let mut entries: Vec<String> = files
            .iter()
            .map(|f| format!("{}={}", f.name, f.sha256))
            .collect();
        entries.sort();
        entries.join(";")
    };
    key(&installed.files) == key(&expected.files)
}

/// Read and validate the installed `engine-manifest.json` in a version dir.
/// Returns None on any malformed shape — a corrupt manifest is a corrupt
/// install, not a parse error to surface separately.
pub fn load_installed(version_root: &Path) -> Option<Manifest> {
    load(&version_root.join("engine-manifest.json")).ok()
}
