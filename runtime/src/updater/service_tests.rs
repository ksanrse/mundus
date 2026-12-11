use super::*;
use base64::Engine as _;
use httpmock::MockServer;
use sha2::{Digest, Sha512};

pub(super) fn hash(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes))
}

async fn service_with_manifest(
    manifest: String,
    current_version: &str,
) -> (tempfile::TempDir, Arc<UpdaterService>) {
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200).body(manifest);
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service = UpdaterService::with_feed_base(
        dir.path().to_path_buf(),
        server.base_url(),
        current_version,
    );
    (dir, service)
}

#[tokio::test]
async fn equal_and_older_versions_are_not_available() {
    for candidate in ["0.5.0", "0.0.1"] {
        let manifest = win_manifest(candidate, "a.exe", "AAA", 1);
        let (_dir, service) = service_with_manifest(manifest, "0.5.0").await;
        assert_eq!(service.check().await["state"], "not-available");
    }
}

#[tokio::test]
async fn unsupported_package_reports_release_without_downloading_foreign_installer() {
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200)
                .body(win_manifest("99.0.0", "a.exe", "AAA", 1));
        })
        .await;
    let payload = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/a.exe");
            then.status(200).body("x");
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service = UpdaterService::try_new(
        dir.path().to_owned(),
        Some(server.base_url()),
        UpdateChannel::DEFAULT,
        crate::build_info::display_version().to_string(),
        false,
        "win",
    )
    .unwrap();
    let status = service.check().await;
    assert_eq!(status["state"], "available");
    assert_eq!(status["newVersion"], "99.0.0");
    assert_eq!(
        status["currentVersion"],
        crate::build_info::display_version()
    );
    assert_eq!(status["channel"], crate::build_info::channel());
    assert_eq!(status["canInstall"], false);
    assert!(!status["installUnavailableReason"]
        .as_str()
        .unwrap()
        .is_empty());
    assert!(!service.downloading.load(Ordering::SeqCst));
    assert_eq!(service.download()["state"], "error");
    assert_eq!(service.install()["state"], "error");
    payload.assert_calls_async(0).await;
    assert!(!dir.path().join("updates/a.exe").exists());
}

#[tokio::test]
async fn feed_failure_is_an_error_state() {
    let dir = tempfile::tempdir().unwrap();
    let service = UpdaterService::with_feed_base(
        dir.path().to_path_buf(),
        "http://127.0.0.1:1".into(),
        "0.5.0",
    );
    assert_eq!(service.check().await["state"], "error");
}

#[tokio::test]
async fn download_after_check_verifies_update() {
    let body = b"installer payload".repeat(50);
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200).body(win_manifest(
                "99.0.0",
                "Mundus-Setup-99.0.0.exe",
                &hash(&body),
                body.len(),
            ));
        })
        .await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/Mundus-Setup-99.0.0.exe");
            then.status(200).body(body.clone());
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service =
        UpdaterService::with_feed_base(dir.path().to_path_buf(), server.base_url(), "0.5.0");

    assert_eq!(service.check().await["state"], "available");
    assert!(!service.downloading.load(Ordering::SeqCst));
    service.download();
    for _ in 0..200 {
        if service.status()["state"] == "downloaded" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.status()["state"], "downloaded");
    assert_eq!(
        tokio::fs::read(dir.path().join("updates/Mundus-Setup-99.0.0.exe"))
            .await
            .unwrap(),
        body
    );
    assert!(!dir
        .path()
        .join("updates/Mundus-Setup-99.0.0.exe.part")
        .exists());
}

#[tokio::test]
async fn download_without_check_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let service = UpdaterService::new(dir.path().to_path_buf());
    assert_eq!(service.download()["state"], "error");
}

#[tokio::test]
async fn install_requires_finished_download() {
    let dir = tempfile::tempdir().unwrap();
    let service = UpdaterService::new(dir.path().to_path_buf());
    service.inner.lock().unwrap().pending = Some(PendingUpdate {
        version: "9.9.9".into(),
        asset_url: "http://example.invalid/a.exe".into(),
        sha512: "AAA".into(),
        size: 1,
        installer_path: dir.path().join("a.exe"),
    });
    assert_eq!(service.install()["state"], "error");
}

#[test]
fn construction_sweeps_payloads_left_by_a_previous_run() {
    // applied installers and crashed `.part` downloads used to
    // accumulate in updates/ forever.
    let dir = tempfile::tempdir().unwrap();
    let updates = dir.path().join("updates");
    std::fs::create_dir(&updates).unwrap();
    std::fs::write(updates.join("Mundus-Setup-1.0.0.exe"), b"x").unwrap();
    std::fs::write(updates.join("Mundus-Setup-1.1.0.exe.part"), b"x").unwrap();

    let _service = UpdaterService::new(dir.path().to_path_buf());

    assert!(std::fs::read_dir(&updates).unwrap().next().is_none());
}

#[tokio::test]
async fn check_replacing_pending_drops_the_superseded_installer() {
    let body = b"installer payload".repeat(50);
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200).body(win_manifest(
                "99.0.0",
                "Mundus-Setup-99.0.0.exe",
                &hash(&body),
                body.len(),
            ));
        })
        .await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/Mundus-Setup-99.0.0.exe");
            then.status(200).body(body.clone());
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let updates = dir.path().join("updates");
    std::fs::create_dir(&updates).unwrap();

    let service =
        UpdaterService::with_feed_base(dir.path().to_path_buf(), server.base_url(), "0.5.0");
    // A payload staged by a previous pending (construction already swept
    // anything older); check() must drop it once pending moves to 99.0.0.
    std::fs::write(updates.join("Mundus-Setup-98.0.0.exe"), b"old").unwrap();
    service.check().await;

    assert_eq!(service.status()["newVersion"], "99.0.0");
    assert!(!updates.join("Mundus-Setup-98.0.0.exe").exists());
}

#[tokio::test]
async fn desktop_lease_does_not_block_update_discovery_kos_357() {
    // Regression: the startup check used to skip when the desktop authority
    // registry held a lease, so with Manager connected an update was never
    // discovered without the manual button. The Engine-owned check loop
    // must consult the feed regardless of leases.
    let manifest = win_manifest("99.0.0", "a.exe", "AAA", 1);
    let (_dir, service) = service_with_manifest(manifest, "0.5.0").await;
    let authority = crate::desktop_authority::DesktopAuthorityRegistry::new();
    authority.register("session".into(), 1, 123, "credential");
    assert!(!authority.is_empty());

    service.check_tick().await;

    assert_eq!(service.status()["state"], "available");
    assert_eq!(service.status()["newVersion"], "99.0.0");
}

#[tokio::test]
async fn check_tick_skips_the_feed_once_an_installer_is_downloaded() {
    let server = MockServer::start_async().await;
    let feed_mock = server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200)
                .body(win_manifest("99.0.0", "a.exe", "AAA", 1));
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service =
        UpdaterService::with_feed_base(dir.path().to_path_buf(), server.base_url(), "0.5.0");
    service.set_status(UpdaterStatus {
        phase: Phase::Downloaded,
        current_version: "0.5.0".into(),
        new_version: Some("99.0.0".into()),
        percent: Some(100),
        message: None,
        checked_at_ms: Some(1),
    });

    service.check_tick().await;

    assert_eq!(service.status()["state"], "downloaded");
    feed_mock.assert_calls_async(0).await;
}

pub(super) fn manifest_json(version: &str, platforms: &str) -> String {
    format!(
        concat!(
            r#"{{"schema":"mundus-release-manifest","schema_version":1,"#,
            r#""version":"{}","platforms":{{{}}}}}"#
        ),
        version, platforms
    )
}

fn win_manifest(version: &str, file: &str, sha512: &str, size: usize) -> String {
    manifest_json(
        version,
        &format!(r#""win":{{"file":"{file}","size":{size},"sha512":"{sha512}"}}"#),
    )
}

#[tokio::test]
async fn check_uses_manifest_json_for_the_download_kos_350() {
    let body = b"manifest installer".repeat(40);
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200).body(manifest_json(
                "99.1.0",
                &format!(
                    r#""win":{{"file":"Mundus-Setup-99.1.0.exe","size":{},"sha512":"{}"}}"#,
                    body.len(),
                    hash(&body)
                ),
            ));
        })
        .await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/Mundus-Setup-99.1.0.exe");
            then.status(200).body(body.clone());
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service =
        UpdaterService::with_feed_base(dir.path().to_path_buf(), server.base_url(), "0.5.0");

    assert_eq!(service.check().await["newVersion"], "99.1.0");
    service.download();
    for _ in 0..200 {
        if service.status()["state"] == "downloaded" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(service.status()["state"], "downloaded");
}

#[tokio::test]
async fn release_without_a_build_for_this_platform_is_not_available() {
    let server = MockServer::start_async().await;
    server
        .mock_async(|when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200).body(manifest_json(
                "99.0.0",
                r#""mac":{"file":"Mundus-99.0.0.dmg","size":1,"sha512":"AAA"}"#,
            ));
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service =
        UpdaterService::with_feed_base(dir.path().to_path_buf(), server.base_url(), "0.5.0");
    assert_eq!(service.check().await["state"], "not-available");
}

/// A service whose feed offers 99.0.0 and whose mock serves that installer:
/// the download/install half of the buttons, without network.
async fn service_with_installer(
    server: &MockServer,
    body: &[u8],
) -> (tempfile::TempDir, Arc<UpdaterService>) {
    let manifest = manifest_json(
        "99.0.0",
        &format!(
            r#""win":{{"file":"Mundus-Setup-99.0.0.exe","size":{},"sha512":"{}"}}"#,
            body.len(),
            hash(body)
        ),
    );
    server
        .mock_async(move |when, then| {
            when.method(httpmock::Method::GET).path("/manifest.json");
            then.status(200).body(manifest);
        })
        .await;
    let payload = body.to_vec();
    server
        .mock_async(move |when, then| {
            when.method(httpmock::Method::GET)
                .path("/Mundus-Setup-99.0.0.exe");
            then.status(200).body(payload);
        })
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service =
        UpdaterService::with_feed_base(dir.path().to_path_buf(), server.base_url(), "0.5.0");
    (dir, service)
}

async fn wait_for_state(service: &Arc<UpdaterService>, wanted: &str) {
    for _ in 0..200 {
        if service.status()["state"] == wanted {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("state never became {wanted}: {}", service.status());
}

/// «Пропустить»: the version is deferred to the Engine's exit, and the package
/// is fetched now so that exit has something to install.
#[tokio::test]
async fn skipping_defers_the_offer_and_downloads_it_for_the_quit() {
    let body = b"deferred installer".repeat(40);
    let server = MockServer::start_async().await;
    let (_dir, service) = service_with_installer(&server, &body).await;
    assert_eq!(service.check().await["deferred"], false);

    let skipped = service.skip();
    assert_eq!(skipped["newVersion"], "99.0.0");
    assert_eq!(skipped["deferred"], true, "the prompt stops asking");

    wait_for_state(&service, "downloaded").await;
    let status = service.status();
    assert_eq!(status["deferred"], true);
    assert_eq!(status["canInstall"], true);
}

/// An offer nobody skipped installs nothing when the Engine exits: only the
/// press of «Пропустить» may hand the package to the quit.
#[tokio::test]
async fn an_offer_alone_installs_nothing_on_quit() {
    let (_dir, service) =
        service_with_manifest(win_manifest("99.0.0", "a.exe", "AAA", 1), "0.5.0").await;
    assert_eq!(service.check().await["state"], "available");

    service.install_on_quit();

    assert_eq!(service.status()["state"], "available");
}

/// «Обновить сейчас» on a version that is not downloaded yet arms the install
/// and starts the download it waits for (`service_download` runs the install
/// the moment the package is verified), so the press is one.
#[tokio::test]
async fn install_now_arms_the_install_for_the_download_it_starts() {
    let body = b"installer".repeat(40);
    let server = MockServer::start_async().await;
    let (_dir, service) = service_with_installer(&server, &body).await;
    assert_eq!(service.check().await["state"], "available");

    let armed = service.install_now();
    assert_eq!(armed["newVersion"], "99.0.0");
    assert!(
        service.lock().apply_after_download,
        "the install waits for the package it just asked for"
    );
}

#[tokio::test]
async fn install_now_without_an_offer_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let service = UpdaterService::new(dir.path().to_path_buf());
    assert_eq!(service.install_now()["state"], "error");
}

/// A channel switch drops the offer the other feed made and asks the new one
/// right away — the launch prompt must not name a version the chosen channel
/// does not publish.
#[tokio::test]
async fn a_channel_switch_drops_the_old_offer_and_checks_again() {
    let (_dir, service) =
        service_with_manifest(win_manifest("99.0.0", "a.exe", "AAA", 1), "0.5.0").await;
    assert_eq!(service.check().await["state"], "available");
    assert_eq!(service.channel(), UpdateChannel::DEFAULT);

    service.set_channel("beta");
    assert_eq!(service.channel(), UpdateChannel::DEFAULT, "not a channel");

    service.set_channel("nightly");
    assert_eq!(service.channel(), UpdateChannel::Nightly);
    wait_for_state(&service, "available").await;
    assert_eq!(service.status()["newVersion"], "99.0.0");
}
