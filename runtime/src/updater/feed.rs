use serde::Deserialize;

use super::channel::UpdateChannel;
use super::release_manifest::{parse_release_manifest, FeedRelease, ManifestFile};
use super::UpdaterError;

/// Every asset we accept comes from this repository's release downloads.
pub(crate) const RELEASE_DOWNLOAD_ROOT: &str =
    "https://github.com/makekosmos/cortex/releases/download";

/// Nightly channel: a rolling pointer release with a fixed tag, never
/// `/releases/latest`. Each publish refreshes the pointer with the newest
/// product document (nightly and stable runs alike,
/// `desktop/scripts/publish-release.mjs::refreshFeedPointer`), so this address
/// always answers.
pub(crate) const NIGHTLY_FEED_BASE: &str =
    "https://github.com/makekosmos/cortex/releases/download/nightly";

/// Stable channel: the releases API, the one address that says which release
/// is stable. Stable publishes carry no pointer tag of their own, and the
/// `latest` badge cannot stand in for one — a component release took it once,
/// so `releases/latest/download/manifest.json` answered 404 while the newest
/// product release sat below it.
pub(crate) const RELEASES_API: &str = "https://api.github.com/repos/makekosmos/cortex/releases";
/// One page of that listing. Nightlies land daily, so this page still reaches
/// weeks back — the newest stable release is always inside it.
const RELEASES_PAGE: usize = 30;

/// The one document a feed carries: the release's own, published next to the
/// installers it names.
pub(crate) const MANIFEST_FILE: &str = "manifest.json";

/// Where the updater's user agent comes from. GitHub's API refuses a request
/// without one, and the release downloads read it in their logs.
const USER_AGENT: &str = concat!("mundus-engine/", env!("CARGO_PKG_VERSION"));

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
    // No total request timeout on the shared client: the installer download
    // runs minutes on a slow link, and a 30 s cap killed it mid-body with
    // «error decoding response body» at ~70%. Feed reads bound themselves
    // per request (FEED_TIMEOUT), the download bounds only its connect.
    engine_base::http::client_builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|error| UpdaterError::Network(error.to_string()))
}

/// Feed documents are small: a slow one is a dead one, so its whole request
/// is capped. The download path does not use this.
const FEED_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

async fn fetch_optional_text(
    client: &reqwest::Client,
    url: &str,
) -> Result<Option<String>, UpdaterError> {
    let response = client
        .get(url)
        .timeout(FEED_TIMEOUT)
        .header(reqwest::header::USER_AGENT, USER_AGENT)
        .send()
        .await
        .map_err(|error| UpdaterError::Network(error.to_string()))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(UpdaterError::Network(format!(
            "GET {url}: HTTP {}",
            response.status()
        )));
    }
    response
        .text()
        .await
        .map(Some)
        .map_err(|error| UpdaterError::Network(error.to_string()))
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, UpdaterError> {
    fetch_optional_text(client, url).await?.ok_or_else(|| {
        UpdaterError::Network(format!(
            "GET {url}: HTTP {}",
            reqwest::StatusCode::NOT_FOUND
        ))
    })
}

/// The feed a channel reads: the rolling pointer for nightly, the newest
/// stable release's own document for stable. `None` when the channel has
/// nothing to offer yet — no stable release published, nowhere to point.
pub(crate) async fn feed_base_for(
    client: &reqwest::Client,
    channel: UpdateChannel,
) -> Result<Option<String>, UpdaterError> {
    match channel {
        UpdateChannel::Nightly => Ok(Some(NIGHTLY_FEED_BASE.to_owned())),
        UpdateChannel::Stable => {
            let url = format!("{RELEASES_API}?per_page={RELEASES_PAGE}");
            let listing = fetch_text(client, &url).await?;
            newest_stable_feed(&listing)
        }
    }
}

/// The releases listing, narrowed to the newest release a stable channel may
/// install: the release itself (a nightly is a prerelease), its version, and
/// the document it carries. A release without `manifest.json` is skipped — the
/// macOS job attaches its half after the Windows job creates the release, so
/// the newest tag can be a release that has nothing to read yet.
fn newest_stable_feed(listing: &str) -> Result<Option<String>, UpdaterError> {
    let rows: Vec<ReleaseRow> =
        serde_json::from_str(listing).map_err(|_| UpdaterError::MalformedManifest)?;
    let newest = rows
        .iter()
        .filter(|row| !row.prerelease && !row.draft)
        .filter(|row| row.assets.iter().any(|asset| asset.name == MANIFEST_FILE))
        .filter_map(|row| {
            let version = semver::Version::parse(row.tag_name.trim().strip_prefix('v')?).ok()?;
            // A version that says it is a trial stays one, whatever GitHub
            // marked the release as.
            version.pre.is_empty().then_some(version)
        })
        .max();
    Ok(newest.map(|version| format!("{RELEASE_DOWNLOAD_ROOT}/v{version}")))
}

#[derive(Debug, Deserialize)]
struct ReleaseRow {
    tag_name: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<AssetRow>,
}

#[derive(Debug, Deserialize)]
struct AssetRow {
    name: String,
}

/// Newest release for `platform`. Prefers `manifest-<platform>.json` when
/// published (the smart static nightly feed writes one per platform so an
/// unrelated platform bump never disturbs other platforms), falling back to
/// `manifest.json` on 404.
pub(crate) async fn fetch_release(
    client: &reqwest::Client,
    feed_base: &str,
    platform: &str,
) -> Result<FeedRelease, UpdaterError> {
    let platform_url = format!("{feed_base}/manifest-{platform}.json");
    let text = match fetch_optional_text(client, &platform_url).await? {
        Some(text) => text,
        None => fetch_text(client, &format!("{feed_base}/{MANIFEST_FILE}")).await?,
    };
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
