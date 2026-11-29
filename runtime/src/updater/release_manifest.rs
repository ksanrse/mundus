//! Parser for the release `manifest.json` — the one release
//! document `desktop/scripts/release-manifest.mjs` writes and publishes next
//! to the installers. The updater needs only `version` and the entry for its
//! own platform (`file`, `size`, `sha512`); every other field (source
//! commit, toolchain, target, …) is for the release tooling and is ignored
//! here, as are unknown additive keys. One exception: `url`, the installer's
//! absolute address. The feed document lives in a rolling pointer release
//! that carries no installers, so its entries point at the versioned release
//! and the address in the document, not the feed base, is the download.
//!
//! ```json
//! {
//!   "schema": "mundus-release-manifest",
//!   "schema_version": 1,
//!   "version": "0.10.6",
//!   "platforms": {
//!     "win": { "file": "Mundus-Setup-0.10.6.exe", "size": 123, "sha512": "base64…" },
//!     "mac": { "file": "Mundus-0.10.6.dmg", "size": 456, "sha512": "base64…" }
//!   }
//! }
//! ```

use std::collections::BTreeMap;

use serde::Deserialize;

use super::UpdaterError;

pub(crate) const MANIFEST_SCHEMA: &str = "mundus-release-manifest";
pub(crate) const MANIFEST_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
struct Document {
    schema: String,
    schema_version: u32,
    version: String,
    platforms: BTreeMap<String, PlatformEntry>,
}

#[derive(Debug, Deserialize)]
struct PlatformEntry {
    file: String,
    #[serde(default)]
    url: Option<String>,
    size: u64,
    sha512: String,
}

/// The installer for one platform: filename, its address when the document
/// carries one, base64 sha512 and byte size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestFile {
    /// File name inside the release. The download lands under this name in
    /// the updater's own directory, so it never carries a path.
    pub(crate) url: String,
    /// Absolute address of the same file, when the document has one. The
    /// pointer release holds only the document, so this is what the updater
    /// downloads from; `feed::installer_url` decides how far to trust it.
    pub(crate) absolute_url: Option<String>,
    pub(crate) sha512: String,
    pub(crate) size: u64,
}

/// What `manifest.json` says about the newest release for one platform. `file` is
/// `None` when the release exists but has no build for this platform (for
/// example the macOS job has not attached its DMG yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeedRelease {
    pub(crate) version: String,
    pub(crate) file: Option<ManifestFile>,
}

pub(crate) fn parse_release_manifest(
    text: &str,
    platform: &str,
) -> Result<FeedRelease, UpdaterError> {
    let document: Document =
        serde_json::from_str(text).map_err(|_| UpdaterError::MalformedManifest)?;
    if document.schema != MANIFEST_SCHEMA
        || document.schema_version != MANIFEST_SCHEMA_VERSION
        || document.version.trim().is_empty()
        || document.platforms.is_empty()
    {
        return Err(UpdaterError::MalformedManifest);
    }
    let file = match document.platforms.get(platform) {
        None => None,
        Some(entry) if entry.file.is_empty() || entry.sha512.is_empty() || entry.size == 0 => {
            return Err(UpdaterError::MalformedManifest);
        }
        Some(entry) => Some(ManifestFile {
            url: entry.file.clone(),
            absolute_url: entry
                .url
                .clone()
                .map(|url| url.trim().to_owned())
                .filter(|url| !url.is_empty()),
            sha512: entry.sha512.clone(),
            size: entry.size,
        }),
    };
    Ok(FeedRelease {
        version: document.version,
        file,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
      "schema": "mundus-release-manifest",
      "schema_version": 1,
      "product": "mundus",
      "version": "0.10.6",
      "channel": "production",
      "source": { "repository": "makekosmos/cortex", "commit": "aaaa" },
      "platforms": {
        "win": {
          "file": "Mundus-Setup-0.10.6.exe",
          "url": "https://example.test/v0.10.6/Mundus-Setup-0.10.6.exe",
          "size": 122041993,
          "sha512": "CX4w1234==",
          "target": "x86_64-pc-windows-msvc"
        },
        "mac": { "file": "Mundus-0.10.6.dmg", "size": 5, "sha512": "MAC==" }
      },
      "future_field": { "ignored": true }
    }"#;

    #[test]
    fn picks_the_entry_for_the_requested_platform() {
        let win = parse_release_manifest(FIXTURE, "win").unwrap();
        assert_eq!(win.version, "0.10.6");
        let file = win.file.unwrap();
        assert_eq!(file.url, "Mundus-Setup-0.10.6.exe");
        assert_eq!(file.sha512, "CX4w1234==");
        assert_eq!(file.size, 122_041_993);
        let mac = parse_release_manifest(FIXTURE, "mac").unwrap();
        assert_eq!(mac.file.unwrap().url, "Mundus-0.10.6.dmg");
    }

    #[test]
    fn a_platform_without_a_build_has_no_file() {
        let linux = parse_release_manifest(FIXTURE, "linux").unwrap();
        assert_eq!(linux.version, "0.10.6");
        assert!(linux.file.is_none());
    }

    #[test]
    fn rejects_other_schemas_versions_and_broken_entries() {
        for text in [
            "not json",
            "{}",
            &FIXTURE.replace("\"schema_version\": 1", "\"schema_version\": 2"),
            &FIXTURE.replace("mundus-release-manifest", "other"),
            &FIXTURE.replace("\"size\": 122041993", "\"size\": 0"),
            &FIXTURE.replace("\"sha512\": \"CX4w1234==\"", "\"sha512\": \"\""),
            concat!(
                r#"{"schema":"mundus-release-manifest","schema_version":1,"#,
                r#""version":"1.0.0","platforms":{}}"#
            ),
        ] {
            assert!(
                matches!(
                    parse_release_manifest(text, "win"),
                    Err(UpdaterError::MalformedManifest)
                ),
                "{text}"
            );
        }
    }
}
