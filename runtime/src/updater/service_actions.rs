// The three presses of the update UI — «Обновить сейчас», «Пропустить» and the
// exit an answer to the latter installs on — plus the channel switch that
// decides which feed they talk about. Kept separate so `service.rs` stays
// inside the review threshold; the state machine itself is there.

use std::sync::Arc;

use serde_json::Value;

use super::{cleanup, Phase, UpdateChannel, UpdaterError, UpdaterService, UpdaterStatus};

impl UpdaterService {
    /// «Обновить сейчас»: one press that downloads if it has to and installs
    /// as soon as the package is there. The install of an already downloaded
    /// package is `install()`'s, so the RPC answer stays the same shape.
    pub(crate) fn install_now(self: &Arc<Self>) -> Value {
        if !self.install_supported {
            return self.set_error(
                UpdaterError::UnsupportedPlatform,
                self.snapshot().checked_at_ms,
            );
        }
        if self.snapshot().phase == Phase::Downloaded {
            return self.install();
        }
        if self.snapshot_pending().is_none() {
            return self.set_error(
                UpdaterError::NoUpdateAvailable,
                self.snapshot().checked_at_ms,
            );
        }
        self.lock().apply_after_download = true;
        self.start_download();
        self.status()
    }

    /// «Пропустить»: not under this session. The version downloads in the
    /// background and installs when the Engine exits (`install_on_quit`), which
    /// is the user's own quit — nothing is installed behind their back, and
    /// nothing is forgotten either.
    pub(crate) fn skip(self: &Arc<Self>) -> Value {
        let Some(pending) = self.snapshot_pending() else {
            return self.set_error(
                UpdaterError::NoUpdateAvailable,
                self.snapshot().checked_at_ms,
            );
        };
        if !self.install_supported {
            return self.set_error(
                UpdaterError::UnsupportedPlatform,
                self.snapshot().checked_at_ms,
            );
        }
        self.lock().deferred = Some(pending.version);
        if self.snapshot().phase != Phase::Downloaded {
            self.start_download();
        }
        self.status()
    }

    /// The Engine is shutting down, so a deferred update installs now: the user
    /// said «Пропустить», not «не устанавливать». Everything else about the
    /// install is `install()`'s — detached installer, relaunch by the
    /// installer itself — and a deferred package that never finished
    /// downloading simply stays for the next run.
    pub fn install_on_quit(self: &Arc<Self>) {
        let Some(pending) = self.snapshot_pending() else {
            return;
        };
        if self.deferred().as_deref() != Some(pending.version.as_str()) {
            return;
        }
        if self.snapshot().phase == Phase::Downloaded {
            self.install();
        }
    }

    /// The Manager switched channels: the next check reads the other feed.
    /// The offer in hand came from the feed that is no longer chosen, so it is
    /// dropped — «Доступна версия» must not keep naming a version the chosen
    /// channel does not publish — and the new one is asked for right away.
    /// A name that is not a channel is already refused by
    /// `engine_settings`; it changes nothing here too.
    pub fn set_channel(self: &Arc<Self>, channel: &str) {
        let Some(channel) = UpdateChannel::parse(channel) else {
            return;
        };
        if channel == self.channel() {
            return;
        }
        *self
            .channel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = channel;
        self.reset_pending();
        cleanup::sweep_downloads(&self.downloads_dir, &cleanup::keep_set(None));
        self.set_status(UpdaterStatus {
            phase: Phase::Idle,
            current_version: self.current_version.clone(),
            new_version: None,
            percent: None,
            message: None,
            checked_at_ms: None,
        });
        // No runtime means no check can run here (a settings write before the
        // Engine serves): the periodic loop picks the channel up instead.
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let this = self.clone();
            handle.spawn(async move {
                this.check().await;
            });
        }
    }

    pub(super) fn channel(&self) -> UpdateChannel {
        *self
            .channel
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
