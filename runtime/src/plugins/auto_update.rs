//! The update nobody presses (MNDS-3).
//!
//! A manifest says where a plugin comes from, and the release cache says what
//! the newest release of it is. The two are compared here: a newer release whose
//! manifest says it works with this Engine's API installs itself, and a release
//! that needs an Engine the person does not have waits for «Обновить» — an
//! update is not worth breaking the app it lives in.
//!
//! Nothing here polls. The check runs on the release refresh the Engine already
//! does — once at startup, and again from `plugins.releases`, whose cache is
//! what paces it ([`super::releases`]) — so there is no second prober and no
//! second background system. Updating is the same `install` the button runs, so
//! settings stay where they are: they belong to the person, not to the archive.

use std::sync::atomic::{AtomicBool, Ordering};

use super::manifest::PluginManifest;
use super::PluginStore;
use crate::protocol_version::API_VERSION_CURRENT;

/// One check at a time: a startup and a page opening at once would otherwise
/// download and unpack the same release twice.
static CHECKING: AtomicBool = AtomicBool::new(false);

/// Starts the check in the background: a download is seconds, and neither the
/// startup nor the page that asked for the releases should wait for it.
pub fn spawn() {
    if CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async {
        check().await;
        CHECKING.store(false, Ordering::SeqCst);
    });
}

/// What the registry names, then the installs that are newer and fit.
async fn check() {
    let Ok(answer) = super::catalog::fetch().await else {
        return;
    };
    let manifests = answer.catalog.plugins;
    let releases = super::releases::latest(&manifests).await;
    let Ok(store) = PluginStore::new() else {
        return;
    };
    for plugin in store.installed() {
        let Some(latest) = releases.get(&plugin.id) else {
            continue;
        };
        // The catalog describes the release it points at now; a plugin it no
        // longer lists keeps what its own install wrote.
        let Some(manifest) = manifests
            .iter()
            .find(|manifest| manifest.id == plugin.id)
            .or(plugin.manifest.as_ref())
        else {
            continue;
        };
        if !takes_on_its_own(&plugin.version, &latest.version, manifest) {
            continue;
        }
        tracing::info!(
            target: "plugins",
            plugin = %plugin.id,
            from = %plugin.version,
            to = %latest.version,
            "installing a compatible release without a press"
        );
        match store.install(manifest).await {
            Ok(installed) => tracing::info!(
                target: "plugins",
                plugin = %plugin.id,
                version = %installed.version,
                "release installed on its own"
            ),
            Err(error) => tracing::warn!(
                target: "plugins",
                plugin = %plugin.id,
                %error,
                "self-install failed; the page keeps its button"
            ),
        }
    }
}

/// Whether `latest` is taken without a press: it has to be newer than the
/// install — an older release is not an update, and a version this does not
/// read is not worth guessing at — and its manifest has to fit this API.
pub fn takes_on_its_own(installed: &str, latest: &str, manifest: &PluginManifest) -> bool {
    is_newer(latest, installed) && manifest.compatible_with_api(&API_VERSION_CURRENT)
}

/// `latest` names a version after `installed`, by the numbers they carry. A
/// shape this does not read answers `false`: an unknown version stays the
/// person's call.
fn is_newer(latest: &str, installed: &str) -> bool {
    let (Some(latest), Some(installed)) = (version_numbers(latest), version_numbers(installed))
    else {
        return false;
    };
    latest > installed
}

/// The numbers of a version as published: `1.2.3`, `v1.2.3`, `1.2.3-beta.1` all
/// answer their parts. Components are compared in order, so a missing tail is
/// older than a longer one (`1.2` before `1.2.1`).
fn version_numbers(version: &str) -> Option<Vec<u64>> {
    version
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse().ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest(min_api: Option<&str>) -> PluginManifest {
        serde_json::from_value(json!({
            "schema_version": 1,
            "id": "computer.mundus.dictation",
            "name": "Диктовка",
            "source": { "kind": "release", "repository": "anomalyco/hex", "asset": "hex" },
            "min_api": min_api,
        }))
        .expect("manifest")
    }

    #[test]
    fn a_newer_release_is_taken_and_an_older_one_is_left_alone() {
        let fits = manifest(None);
        assert!(takes_on_its_own("0.9.5", "0.9.6", &fits));
        assert!(takes_on_its_own("0.9.9", "0.10.0", &fits));
        // An install ahead of the registry is not a downgrade to take.
        assert!(!takes_on_its_own("0.9.6", "0.9.5", &fits));
        // The same release twice is nothing to do.
        assert!(!takes_on_its_own("0.9.6", "0.9.6", &fits));
    }

    #[test]
    fn a_version_shape_this_does_not_read_waits_for_the_button() {
        let fits = manifest(None);
        assert!(!takes_on_its_own("0.9.5", "nightly", &fits));
        assert!(!takes_on_its_own("nightly", "0.9.6", &fits));
        assert!(!takes_on_its_own("", "0.9.6", &fits));
        // A tag and a bare number name the same release.
        assert!(!takes_on_its_own("v0.9.5", "0.9.5", &fits));
    }

    #[test]
    fn a_release_that_needs_another_engine_is_not_installed_on_its_own() {
        // This Engine speaks API 1.0.0; a release that asks for more of it is
        // exactly the one that must not arrive by itself.
        let current = API_VERSION_CURRENT;
        assert!(!takes_on_its_own(
            "0.9.5",
            "0.9.6",
            &manifest(Some("1.1.0"))
        ));
        assert!(!takes_on_its_own(
            "0.9.5",
            "0.9.6",
            &manifest(Some("2.0.0"))
        ));
        assert!(takes_on_its_own("0.9.5", "0.9.6", &manifest(Some("1.0.0"))));
        // A floor at or below what the Engine has is a plugin that still works.
        let floor = format!("{}.{}.{}", current.major, current.minor, current.patch);
        assert!(takes_on_its_own(
            "0.9.5",
            "0.9.6",
            &manifest(Some(floor.as_str()))
        ));
    }
}
