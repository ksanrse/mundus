//! Engine install-root layout derived from an exe path.
//!
//! Moved verbatim from `engine::engine_versions::prune` so
//! `privileged::firewall::validation` can resolve the calling user's
//! versioned install root without a back-edge into engine; engine
//! re-exports [`engine_root_of_exe`] at the old path.

use std::path::{Path, PathBuf};

use semver::Version;

use crate::brand;

/// Версия, которой можно назвать каталог установки: `X.Y.Z` или ночная
/// `X.Y.Z-nightly.N`. `semver::Version` шире — принимает ещё build-метаданные
/// и произвольный prerelease, — а таких имён installer не пишет и каталогом
/// они не называются.
///
/// Один владелец правила: `installer::manifest` и `engine_versions::prune`
/// спрашивают здесь, иначе ночная сборка попала бы в установку как мусор.
pub fn install_root_version(name: &str) -> Option<Version> {
    let version = Version::parse(name).ok()?;
    let nightly = version
        .pre
        .as_str()
        .strip_prefix("nightly.")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    (version.build.is_empty() && (version.pre.is_empty() || nightly)).then_some(version)
}

/// Корень установки Engine (`<root>` в `<root>/versions/<v>/mundus-engine.exe`),
/// выведенный из пути запущенного exe. Возвращает None при любом отклонении
/// от формата — в частности, для dev-сборки из `target/` (`debug`/`release`
/// не являются semver), поэтому dev-run никогда ничего не чистит.
pub fn engine_root_of_exe(exe_path: &Path) -> Option<PathBuf> {
    let file_name = exe_path.file_name()?.to_str()?;
    if !file_name.eq_ignore_ascii_case(&format!("{}.exe", brand::ENGINE_BINARY_STEM)) {
        return None;
    }
    let version_dir = exe_path.parent()?;
    install_root_version(version_dir.file_name()?.to_str()?)?;
    let versions_dir = version_dir.parent()?;
    if versions_dir.file_name()?.to_str()? != "versions" {
        return None;
    }
    Some(versions_dir.parent()?.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::install_root_version;

    #[test]
    fn a_release_and_a_nightly_both_name_an_install_root() {
        assert_eq!(
            install_root_version("0.11.0").map(|v| v.to_string()),
            Some("0.11.0".to_owned())
        );
        assert_eq!(
            install_root_version("0.11.0-nightly.3").map(|v| v.to_string()),
            Some("0.11.0-nightly.3".to_owned())
        );
    }

    #[test]
    fn other_suffixes_never_name_an_install_root() {
        for name in [
            "0.11.0-rc.1",
            "0.11.0-nightly",
            "0.11.0-nightly.",
            "0.11.0-nightly.x",
            "0.11.0+build.7",
            "debug",
            "0.11",
        ] {
            assert!(install_root_version(name).is_none(), "{name}");
        }
    }
}
