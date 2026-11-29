use super::*;
use httpmock::MockServer;

const MANIFEST: &str = r#"{"schema":"mundus-release-manifest","schema_version":1,
  "version":"0.6.0","platforms":{"win":{"file":"Mundus-Setup-0.6.0.exe","size":10,
  "sha512":"MANIFEST=="},"mac":{"file":"Mundus-0.6.0.dmg","size":7,"sha512":"MAC=="}}}"#;

async fn mock<'a>(
    server: &'a MockServer,
    path: &str,
    status: u16,
    body: &str,
) -> httpmock::Mock<'a> {
    let body = body.to_owned();
    let path = path.to_owned();
    server
        .mock_async(move |when, then| {
            when.method(httpmock::Method::GET).path(path);
            then.status(status).body(body);
        })
        .await
}

#[tokio::test]
async fn win_reads_its_own_manifest_entry() {
    let server = MockServer::start_async().await;
    let manifest = mock(&server, "/manifest.json", 200, MANIFEST).await;
    let release = fetch_release(&build_client().unwrap(), &server.base_url(), "win")
        .await
        .unwrap();
    assert_eq!(release.version, "0.6.0");
    let file = release.file.unwrap();
    assert_eq!(file.url, "Mundus-Setup-0.6.0.exe");
    assert_eq!(file.sha512, "MANIFEST==");
    manifest.assert_async().await;
}

#[tokio::test]
async fn mac_reads_its_own_manifest_entry() {
    let server = MockServer::start_async().await;
    mock(&server, "/manifest.json", 200, MANIFEST).await;
    let release = fetch_release(&build_client().unwrap(), &server.base_url(), "mac")
        .await
        .unwrap();
    assert_eq!(release.file.unwrap().url, "Mundus-0.6.0.dmg");
}

#[tokio::test]
async fn surfaces_non_success_status_as_network_error() {
    let server = MockServer::start_async().await;
    mock(&server, "/manifest.json", 404, "").await;
    let error = fetch_release(&build_client().unwrap(), &server.base_url(), "win")
        .await
        .unwrap_err();
    assert!(matches!(error, UpdaterError::Network(_)));
}

#[test]
fn default_feed_is_the_rolling_pointer_not_the_latest_release() {
    assert_eq!(
        DEFAULT_FEED_BASE,
        "https://github.com/makekosmos/cortex/releases/download/nightly"
    );
    assert!(
        DEFAULT_FEED_BASE.starts_with(RELEASE_DOWNLOAD_ROOT),
        "the document and the installers it names are one release host"
    );
    assert!(
        !DEFAULT_FEED_BASE.contains("/releases/latest/"),
        "a component release can take the latest badge; the pointer cannot"
    );
    assert_eq!(MANIFEST_FILE, "manifest.json");
}

fn manifest_file(
    name: &str,
    absolute: Option<&str>,
) -> super::super::release_manifest::ManifestFile {
    super::super::release_manifest::ManifestFile {
        url: name.to_owned(),
        absolute_url: absolute.map(str::to_owned),
        sha512: "SHA==".to_owned(),
        size: 10,
    }
}

#[test]
fn installer_url_prefers_the_address_the_document_carries() {
    let name = "Mundus-Setup-0.11.0-nightly.2.exe";
    let url = format!("{RELEASE_DOWNLOAD_ROOT}/v0.11.0-nightly.2/{name}");
    let file = manifest_file(name, Some(&url));
    assert_eq!(installer_url(DEFAULT_FEED_BASE, &file, "win").unwrap(), url);
    assert!(
        installer_url(DEFAULT_FEED_BASE, &file, "mac").is_err(),
        "a .exe is not a mac installer, with or without an address"
    );
}

#[test]
fn installer_url_falls_back_to_the_feed_base_for_foreign_addresses() {
    let file = manifest_file("Mundus-Setup-0.11.0.exe", None);
    assert_eq!(
        installer_url("https://example.test/dl", &file, "win").unwrap(),
        "https://example.test/dl/Mundus-Setup-0.11.0.exe"
    );
    for address in [
        "https://evil.test/makekosmos/cortex/releases/download/v1/Mundus-Setup-1.0.0.exe",
        "http://github.com/makekosmos/cortex/releases/download/v1/Mundus-Setup-1.0.0.exe",
        "https://github.com/other/repo/releases/download/v1/Mundus-Setup-1.0.0.exe",
        "https://github.com/makekosmos/cortex/releases/download/v1/../../evil.exe",
        "https://github.com/makekosmos/cortex/releases/download/v1/notes.txt",
    ] {
        let file = manifest_file("Mundus-Setup-0.11.0.exe", Some(address));
        assert_eq!(
            installer_url("https://example.test/dl", &file, "win").unwrap(),
            "https://example.test/dl/Mundus-Setup-0.11.0.exe",
            "{address} must not be downloaded from"
        );
    }
}

#[test]
fn host_platform_is_a_manifest_key() {
    assert!(["win", "mac", "linux"].contains(&host_platform()));
}

#[test]
fn asset_url_accepts_only_safe_installer_filenames_for_the_platform() {
    assert_eq!(
        asset_url("https://example.test/dl", "Mundus-Setup-0.5.3.exe", "win").unwrap(),
        "https://example.test/dl/Mundus-Setup-0.5.3.exe"
    );
    assert_eq!(
        asset_url("https://example.test/dl", "Mundus-0.5.3.dmg", "mac").unwrap(),
        "https://example.test/dl/Mundus-0.5.3.dmg"
    );
    for filename in [
        "../evil.exe",
        "dir/evil.exe",
        "evil.exe?x=1",
        "notes.txt",
        ".exe",
    ] {
        assert!(asset_url("https://example.test/dl", filename, "win").is_err());
    }
    assert!(asset_url("https://example.test/dl", "Mundus-0.5.3.dmg", "win").is_err());
    assert!(asset_url("https://example.test/dl", "Mundus-Setup-0.5.3.exe", "mac").is_err());
    assert!(asset_url("https://example.test/dl", "Mundus-0.5.3.exe", "linux").is_err());
}

#[tokio::test]
async fn a_manifest_missing_the_platform_entry_reports_no_update() {
    let server = MockServer::start_async().await;
    let win_only = r#"{"schema":"mundus-release-manifest","schema_version":1,
      "version":"0.10.11","platforms":{"win":{"file":"Mundus-Setup-0.10.11.exe",
      "size":10,"sha512":"WIN=="}}}"#;
    mock(&server, "/manifest.json", 200, win_only).await;
    let release = fetch_release(&build_client().unwrap(), &server.base_url(), "mac")
        .await
        .unwrap();
    assert_eq!(release.version, "0.10.11");
    assert!(release.file.is_none());
}
