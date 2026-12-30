use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::channel::UpdateChannel;
#[cfg(unix)]
use super::macos;
use super::release_manifest::ManifestFile;
use super::state::{Phase, UpdaterStatus};
use super::{cleanup, download, feed, install, version, UpdaterError};

const STARTUP_GRACE: Duration = Duration::from_secs(5);
// Engine-owned discovery: Manager polls `updater.status`, which is
// side-effect free, so it must never be the only trigger. Recheck the feed
// periodically so an update released while Mundus is running still surfaces.
const RECHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone)]
struct PendingUpdate {
    version: String,
    asset_url: String,
    sha512: String,
    size: u64,
    installer_path: PathBuf,
}

struct Inner {
    status: UpdaterStatus,
    pending: Option<PendingUpdate>,
    /// The version «Пропустить» deferred: it installs when the Engine exits
    /// (`install_on_quit`), never under the session that deferred it.
    deferred: Option<String>,
    /// «Обновить сейчас» on a version that is not downloaded yet: the install
    /// follows the download the same press started.
    apply_after_download: bool,
}

pub struct UpdaterService {
    // The current installer is Windows-only. UI consumes this capability,
    // never guesses it from its own OS, and other hosts don't download .exe.
    install_supported: bool,
    // `manifest.json` platforms key this Engine updates from.
    platform: &'static str,
    // Where a check reads. `None` leaves it to the channel
    // (`feed::feed_base_for`), as the real Engine does; a test injects its mock
    // server instead.
    fixed_feed_base: Option<String>,
    // The update channel from the settings. It moves while the Engine runs: the
    // Manager writes a new one, and the next check reads another feed.
    channel: Mutex<UpdateChannel>,
    downloads_dir: PathBuf,
    client: reqwest::Client,
    // Baked-in product version this binary runs as, fixed for the life of
    // the service; tests inject their own since a test build has no
    // MUNDUS_PRODUCT_VERSION and reports `dev`, which is not semver.
    current_version: String,
    inner: Mutex<Inner>,
    downloading: AtomicBool,
    /// Reentrancy guard for `start_mac_install` — the Windows arm spawns
    /// instantly and needs none.
    #[cfg(unix)]
    installing: AtomicBool,
}

impl UpdaterService {
    pub fn new(data_dir: PathBuf) -> Arc<Self> {
        let channel = UpdateChannel::persisted(&data_dir);
        Self::try_new(
            data_dir,
            None,
            channel,
            version::current_version(),
            // An unofficial build never replaces the installed product.
            data_guard::OFFICIAL_BUILD && (cfg!(windows) || cfg!(target_os = "macos")),
            feed::host_platform(),
        )
        .expect("updater HTTP client")
    }

    fn try_new(
        data_dir: PathBuf,
        fixed_feed_base: Option<String>,
        channel: UpdateChannel,
        current_version: String,
        install_supported: bool,
        platform: &'static str,
    ) -> Result<Arc<Self>, UpdaterError> {
        let downloads_dir = data_dir.join("updates");
        // a fresh service has no pending update and no live download,
        // so every payload in `updates/` is a leftover from a previous run
        // (applied installer, superseded version, crashed .part).
        let report = cleanup::sweep_downloads(&downloads_dir, &cleanup::keep_set(None));
        if report.removed > 0 || report.failed > 0 {
            tracing::info!(
                removed = report.removed,
                failed = report.failed,
                "updater sweep"
            );
        }
        Ok(Arc::new(Self {
            install_supported,
            platform,
            fixed_feed_base,
            channel: Mutex::new(channel),
            downloads_dir,
            client: feed::build_client()?,
            current_version: current_version.clone(),
            inner: Mutex::new(Inner {
                status: UpdaterStatus::idle(current_version),
                pending: None,
                deferred: None,
                apply_after_download: false,
            }),
            downloading: AtomicBool::new(false),
            #[cfg(unix)]
            installing: AtomicBool::new(false),
        }))
    }

    #[cfg(test)]
    fn with_feed_base(data_dir: PathBuf, feed_base: String, current_version: &str) -> Arc<Self> {
        Self::try_new(
            data_dir,
            Some(feed_base),
            UpdateChannel::DEFAULT,
            current_version.to_string(),
            true,
            "win",
        )
        .unwrap()
    }

    fn status_json(&self, status: &UpdaterStatus) -> Value {
        let mut value = status.to_json();
        // Two different questions, two flags. `canInstall` answers "a package is
        // here and pressing install would do something"; `installSupported`
        // answers "this platform can install at all". They used to be one field,
        // which lit the Manager's install button on every Windows machine — with
        // nothing to install.
        value["canInstall"] =
            (self.install_supported && matches!(status.phase, Phase::Downloaded)).into();
        value["installSupported"] = self.install_supported.into();
        // «Пропустить» was pressed on exactly this version: the UI drops its
        // launch prompt until the Engine installs it at exit.
        value["deferred"] = self
            .deferred()
            .zip(status.new_version.as_deref())
            .is_some_and(|(deferred, offered)| deferred == offered)
            .into();
        if !self.install_supported {
            value["installUnavailableReason"] =
                "Автоматическая установка обновлений для этого пакета пока не поддерживается."
                    .into();
        }
        value
    }

    fn set_status(&self, status: UpdaterStatus) -> Value {
        let json = self.status_json(&status);
        self.lock().status = status;
        json
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn status(&self) -> Value {
        self.status_json(&self.snapshot())
    }

    /// The channel's newest installable release for this platform: `None` when
    /// the channel offers nothing — no stable release published, or a release
    /// without a build for this platform (the macOS job attaches its half
    /// after the release exists).
    async fn resolve_release(
        &self,
    ) -> Result<Option<(String, ManifestFile, String)>, UpdaterError> {
        let Some(feed_base) = self.feed_base().await? else {
            return Ok(None);
        };
        let release = feed::fetch_release(&self.client, &feed_base, self.platform).await?;
        let Some(file) = release.file else {
            return Ok(None);
        };
        let asset_url = feed::installer_url(&feed_base, &file, self.platform)?;
        Ok(Some((release.version, file, asset_url)))
    }

    /// Where a check reads: the address a test injected, or the one the current
    /// channel names.
    async fn feed_base(&self) -> Result<Option<String>, UpdaterError> {
        match &self.fixed_feed_base {
            Some(base) => Ok(Some(base.clone())),
            None => feed::feed_base_for(&self.client, self.channel()).await,
        }
    }

    pub(crate) async fn check(self: &Arc<Self>) -> Value {
        if self.downloading.load(Ordering::SeqCst) {
            return self.status();
        }
        self.set_status(UpdaterStatus {
            phase: Phase::Checking,
            ..self.snapshot()
        });
        let current = self.current_version.clone();
        let result = self.resolve_release().await;
        let checked_at_ms = now_ms();
        match result {
            Ok(Some((new_version, file, asset_url)))
                if version::is_newer(&new_version, &current) =>
            {
                let pending = PendingUpdate {
                    version: new_version.clone(),
                    asset_url,
                    sha512: file.sha512,
                    size: file.size,
                    installer_path: self.downloads_dir.join(file.url),
                };
                let keep = cleanup::keep_set(Some(&pending.installer_path));
                {
                    let mut inner = self.lock();
                    // Отложенной остаётся только та версия, которую человек
                    // пропустил; новая — снова его выбор.
                    if inner.deferred.as_deref() != Some(new_version.as_str()) {
                        inner.deferred = None;
                    }
                    inner.pending = Some(pending);
                }
                // Superseded payloads go away once the new pending is known.
                cleanup::sweep_downloads(&self.downloads_dir, &keep);
                let json = self.set_status(UpdaterStatus {
                    phase: Phase::Available,
                    current_version: current,
                    new_version: Some(new_version),
                    percent: None,
                    message: None,
                    checked_at_ms: Some(checked_at_ms),
                });
                // No background download: the user opts in via `download()`.
                json
            }
            Ok(_) => {
                self.reset_pending();
                // No pending update — nothing in updates/ is still needed.
                cleanup::sweep_downloads(&self.downloads_dir, &cleanup::keep_set(None));
                self.set_status(UpdaterStatus {
                    phase: Phase::NotAvailable,
                    current_version: current,
                    new_version: None,
                    percent: None,
                    message: None,
                    checked_at_ms: Some(checked_at_ms),
                })
            }
            Err(error) => self.set_error(error, Some(checked_at_ms)),
        }
    }

    pub(crate) fn download(self: &Arc<Self>) -> Value {
        if !self.install_supported {
            return self.set_error(
                UpdaterError::UnsupportedPlatform,
                self.snapshot().checked_at_ms,
            );
        }
        if matches!(
            self.snapshot().phase,
            Phase::Downloading | Phase::Downloaded
        ) {
            return self.status();
        }
        if self.snapshot_pending().is_none() {
            return self.set_error(
                UpdaterError::NoUpdateAvailable,
                self.snapshot().checked_at_ms,
            );
        }
        self.start_download();
        self.status()
    }

    pub(crate) fn install(self: &Arc<Self>) -> Value {
        if !self.install_supported {
            return self.set_error(
                UpdaterError::UnsupportedPlatform,
                self.snapshot().checked_at_ms,
            );
        }
        let Some(pending) = self.snapshot_pending() else {
            return self.set_error(
                UpdaterError::NoUpdateAvailable,
                self.snapshot().checked_at_ms,
            );
        };
        if self.snapshot().phase != Phase::Downloaded {
            return self.set_error(UpdaterError::NotDownloaded, self.snapshot().checked_at_ms);
        }
        match self.platform {
            "win" => match install::launch_silent_detached(&pending.installer_path) {
                Ok(()) => self.status(),
                Err(error) => self.set_error(error, self.snapshot().checked_at_ms),
            },
            #[cfg(unix)]
            "mac" => self.start_mac_install(pending.installer_path.clone()),
            _ => self.set_error(
                UpdaterError::UnsupportedPlatform,
                self.snapshot().checked_at_ms,
            ),
        }
    }

    /// macOS apply: mount the DMG, stage the `.app` next to the
    /// running bundle, spawn the detached swap+relaunch helper. Runs on a
    /// spawned task — staging a ~40 MB app takes seconds — so the RPC
    /// returns immediately with the current status; failures land in
    /// `Phase::Error` for the UI.
    #[cfg(unix)]
    fn start_mac_install(self: &Arc<Self>, dmg: std::path::PathBuf) -> Value {
        if self.installing.swap(true, Ordering::SeqCst) {
            return self.status();
        }
        let this = self.clone();
        tokio::spawn(async move {
            if let Err(error) = macos::apply_update(&dmg).await {
                this.set_error(error, this.snapshot().checked_at_ms);
            }
            this.installing.store(false, Ordering::SeqCst);
        });
        self.status()
    }

    fn set_error(&self, error: UpdaterError, checked_at_ms: Option<i64>) -> Value {
        self.set_status(UpdaterStatus {
            phase: Phase::Error,
            current_version: self.current_version.clone(),
            new_version: None,
            percent: None,
            message: Some(error.to_string()),
            checked_at_ms,
        })
    }

    /// Nothing is on offer any more, so nothing is deferred and nothing waits
    /// for a download to install itself.
    fn reset_pending(&self) {
        let mut inner = self.lock();
        inner.pending = None;
        inner.deferred = None;
        inner.apply_after_download = false;
    }

    fn deferred(&self) -> Option<String> {
        self.lock().deferred.clone()
    }

    /// Whoever armed «Обновить сейчас» takes the flag, so an install runs once.
    fn take_apply_after_download(&self) -> bool {
        std::mem::take(&mut self.lock().apply_after_download)
    }

    fn snapshot(&self) -> UpdaterStatus {
        self.lock().status.clone()
    }

    fn snapshot_pending(&self) -> Option<PendingUpdate> {
        self.lock().pending.clone()
    }

    /// Engine-owned update discovery: one check shortly after
    /// startup, then a recheck every `RECHECK_INTERVAL` for the life of the
    /// process. Runs unconditionally — desktop authority previously gated the
    /// startup check, so with Manager already connected a new release was
    /// never discovered without the manual button.
    pub async fn run_check_loop(self: Arc<Self>) {
        tokio::time::sleep(STARTUP_GRACE).await;
        loop {
            self.check_tick().await;
            tokio::time::sleep(RECHECK_INTERVAL).await;
        }
    }

    /// One iteration of `run_check_loop`. Skipped once an installer is
    /// downloaded — a recheck would only re-download the same payload and
    /// flicker the status; the next Engine restart discovers anything newer.
    /// An in-flight download already makes `check()` a no-op.
    async fn check_tick(self: &Arc<Self>) {
        if self.snapshot().phase != Phase::Downloaded {
            self.check().await;
        }
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[path = "service_download.rs"]
mod service_download;

#[path = "service_actions.rs"]
mod service_actions;

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "service_tests_macos.rs"]
mod macos_tests;
