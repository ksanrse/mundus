use super::release_manifest::{parse_release_manifest, FeedRelease, ManifestFile};
use super::UpdaterError;

/// Every asset we accept comes from this repository's release downloads.
pub(crate) const RELEASE_DOWNLOAD_ROOT: &str =
    "https://github.com/makekosmos/cortex/releases/download";

/// The feed is a rolling pointer release with a fixed tag, never
/// `/releases/latest`: that address follows whichever release GitHub marks as
/// latest, and a component release (`dictation-v*`) once took it, leaving the
/// product without a `manifest.json` to read. Each publish refreshes the
/// pointer with the newest product document, so this address always answers.
pub(crate) const DEFAULT_FEED_BASE: &str =
    "https://github.com/makekosmos/cortex/releases/download/nightly";
/// the one release document.
pub(crate) const MANIFEST_FILE: &str = "manifest.json";

/// `platforms` key in `manifest.json` for the OS this Engine runs on.
pub(crate) fn host_platform() -> &'static str {
    if cfg!(windows) {
        "win"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

pub(crate) fn build_client() -> Result<reqwest::Client, UpdaterError> {
    engine_base::http::client_builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|error| UpdaterError::Network(error.to_string()))
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, UpdaterError> {
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| UpdaterError::Network(error.to_string()))?;
    if !response.status().is_success() {
        return Err(UpdaterError::Network(format!(
            "GET {url}: HTTP {}",
            response.status()
        )));
    }
    response
        .text()
        .await
        .map_err(|error| UpdaterError::Network(error.to_string()))
}

/// Newest release for `platform`. A manifest without an entry for it means
/// no installable update yet (`file: None`); the next check sees it once the
/// platform's build is merged in and the CDN refreshes.
pub(crate) async fn fetch_release(
    client: &reqwest::Client,
    feed_base: &str,
    platform: &str,
) -> Result<FeedRelease, UpdaterError> {
    let text = fetch_text(client, &format!("{feed_base}/{MANIFEST_FILE}")).await?;
    parse_release_manifest(&text, platform)
}

/// Where to download the installer a manifest entry names.
///
/// The pointer release carries the document only, so its entries carry an
/// absolute `url` into the versioned release the build published. That address
/// is used when it is one of ours (`RELEASE_DOWNLOAD_ROOT` + a plain installer
/// name for this platform); anything else falls back to the feed base, which is
/// how a document published next to its installers keeps working.
pub(crate) fn installer_url(
    feed_base: &str,
    file: &ManifestFile,
    platform: &str,
) -> Result<String, UpdaterError> {
    if let Some(url) = &file.absolute_url {
        if is_release_download(url, platform) {
            return Ok(url.clone());
        }
    }
    asset_url(feed_base, &file.url, platform)
}

/// True when `url` is `<our releases>/<tag>/<installer name>` for this
/// platform: https on github.com, our repository, one path segment of tag and
/// a plain file name with the platform's installer extension.
fn is_release_download(url: &str, platform: &str) -> bool {
    let Some(rest) = url.strip_prefix(RELEASE_DOWNLOAD_ROOT) else {
        return false;
    };
    let Some((tag, name)) = rest.strip_prefix('/').and_then(|rest| rest.split_once('/')) else {
        return false;
    };
    !tag.is_empty() && safe_installer_name(name, platform).is_ok()
}

/// Joins a manifest filename onto the feed base. Only a plain installer name
/// with the platform's installer extension is accepted.
pub(crate) fn asset_url(
    feed_base: &str,
    filename: &str,
    platform: &str,
) -> Result<String, UpdaterError> {
    let name = safe_installer_name(filename, platform)?;
    Ok(format!("{feed_base}/{name}"))
}

/// The file name itself, if it is a plain installer name for `platform`.
fn safe_installer_name<'a>(filename: &'a str, platform: &str) -> Result<&'a str, UpdaterError> {
    let extension = match platform {
        "win" => ".exe",
        "mac" => ".dmg",
        _ => return Err(UpdaterError::MalformedManifest),
    };
    let valid = filename.len() > extension.len()
        && filename.ends_with(extension)
        && !filename.starts_with('.')
        && filename
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
    if !valid {
        return Err(UpdaterError::MalformedManifest);
    }
    Ok(filename)
}

#[cfg(test)]
#[path = "feed_tests.rs"]
mod tests;
