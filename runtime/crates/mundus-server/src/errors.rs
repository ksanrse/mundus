//! The last-error surface reported by `status`.
//!
//! Transient errors (a failed state poll) clear on the next successful poll
//! or idle iteration; sticky errors (a declined pairing) stay visible until
//! a pairing actually connects. Messages never contain tokens or codes.

use std::sync::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
struct LastError {
    message: String,
    transient: bool,
}

#[derive(Default)]
pub(crate) struct ErrorLog {
    inner: Mutex<Option<LastError>>,
}

impl ErrorLog {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<LastError>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A recoverable failure (e.g. a failed snapshot poll).
    pub(crate) fn set_transient(&self, message: String) {
        *self.lock() = Some(LastError {
            message,
            transient: true,
        });
    }

    /// A terminal outcome that must stay visible (e.g. pairing declined).
    pub(crate) fn set_sticky(&self, message: String) {
        *self.lock() = Some(LastError {
            message,
            transient: false,
        });
    }

    /// Clear transient errors after a successful poll or an idle iteration;
    /// sticky errors stay visible.
    pub(crate) fn clear_transient(&self) {
        let mut guard = self.lock();
        if guard.as_ref().is_some_and(|error| error.transient) {
            *guard = None;
        }
    }

    /// A successful pairing clears everything, including an older decline.
    pub(crate) fn on_pairing_connected(&self) {
        *self.lock() = None;
    }

    pub(crate) fn message(&self) -> Option<String> {
        self.lock().as_ref().map(|error| error.message.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::ErrorLog;

    #[test]
    fn transient_clears_on_success_sticky_stays() {
        let log = ErrorLog::default();
        assert_eq!(log.message(), None);

        log.set_transient("poll failed".to_string());
        assert_eq!(log.message().as_deref(), Some("poll failed"));
        log.clear_transient();
        assert_eq!(log.message(), None);

        log.set_sticky("pairing declined".to_string());
        log.clear_transient();
        assert_eq!(log.message().as_deref(), Some("pairing declined"));
    }

    #[test]
    fn successful_pairing_clears_everything() {
        let log = ErrorLog::default();
        log.set_sticky("pairing declined".to_string());
        log.on_pairing_connected();
        assert_eq!(log.message(), None);
    }
}
