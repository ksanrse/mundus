//! Which feed the updater reads.
//!
//! One product, two channels: `stable` takes the release a person downloads on
//! purpose, `nightly` also takes the trial builds the nightly workflow cuts
//! every evening. The choice is a setting (`engine_settings::update_channel`),
//! read when the service starts and again whenever the Manager changes it, so
//! the feed follows the setting instead of a hardcoded address.

use std::path::Path;

use crate::engine_settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UpdateChannel {
    /// Finished releases only: `vX.Y.Z`.
    Stable,
    /// Everything that was published, refreshing trial builds included.
    Nightly,
}

impl UpdateChannel {
    /// Stable unless the settings say otherwise — a trial build must not reach
    /// a machine whose owner never asked for one.
    pub(crate) const DEFAULT: Self = Self::Stable;

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Nightly => "nightly",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "stable" => Some(Self::Stable),
            "nightly" => Some(Self::Nightly),
            _ => None,
        }
    }

    /// The channel the data dir's settings file holds.
    pub(crate) fn persisted(data_dir: &Path) -> Self {
        Self::parse(&engine_settings::update_channel(data_dir)).unwrap_or(Self::DEFAULT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_two_names_are_channels_and_the_default_is_stable() {
        assert_eq!(UpdateChannel::DEFAULT, UpdateChannel::Stable);
        assert_eq!(UpdateChannel::DEFAULT.as_str(), "stable");
        for channel in [UpdateChannel::Stable, UpdateChannel::Nightly] {
            assert_eq!(UpdateChannel::parse(channel.as_str()), Some(channel));
        }
        for value in ["", "production", "Nightly", "beta"] {
            assert_eq!(UpdateChannel::parse(value), None, "{value}");
        }
    }

    #[test]
    fn a_dir_without_settings_reads_as_stable() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            UpdateChannel::persisted(dir.path()),
            UpdateChannel::Stable,
            "no file yet: the default channel"
        );
    }
}
