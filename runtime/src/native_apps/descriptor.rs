// The naming rules that tie GitHub Releases assets to install records. The
// product ships no hardcoded apps: Atlas and every other app is installed from
// its own release, described by [`ReleaseTarget`], never by a table in the
// binary.

/// One hardcoded store row: everything needed to name, locate and verify a
/// release asset without a catalog service. Ids are persisted identifiers
/// (`Apps/<id>`, `install.json`, dev env overrides) — never reuse them.
#[derive(Debug)]
pub struct NativeAppDescriptor {
    pub id: &'static str,
    /// Display name for the Manager store row.
    pub name: &'static str,
    /// GitHub `org/name` that publishes the releases.
    pub repository: &'static str,
    /// Release tag prefix before the bare semver: `v` or `gpui-v`.
    pub tag_prefix: &'static str,
    /// Asset filename stem: `<stem>-<version>-<target>.<ext>`, and the
    /// executable inside the archive (`<stem>.exe` on Windows targets,
    /// `<name>.app/Contents/MacOS/<stem>` on darwin, bare `<stem>` on other
    /// unix targets).
    pub asset_stem: &'static str,
    /// Dev-only env override naming an executable to launch instead of the
    /// installed one (`TEST_APP_EXECUTABLE` in the tests, via `brand::env`).
    pub env_override: &'static str,
}

/// The naming rules a release and its install agree on: which repository
/// publishes the assets, the tag prefix in front of the version, the asset name
/// stem, and the bundle name a darwin tarball ships.
///
/// Everything that reads a repository's releases works from this, so an app
/// installed from a release and one from [`NATIVE_APPS`] are described by the
/// same three strings rather than by a descriptor the code has to know.
#[derive(Debug, Clone, Copy)]
pub struct ReleaseTarget<'a> {
    pub repository: &'a str,
    pub tag_prefix: &'a str,
    pub asset_stem: &'a str,
    /// Darwin tarballs ship `<bundle_name>.app/Contents/MacOS/<asset_stem>`.
    pub bundle_name: &'a str,
}

impl<'a> ReleaseTarget<'a> {
    /// `v1.2.3` / `gpui-v1.2.3` release tag for a bare semver.
    pub fn release_tag(&self, version: &str) -> String {
        format!("{}{}", self.tag_prefix, version)
    }

    /// Strip the tag prefix back to a bare semver, if `tag` is one of ours.
    pub fn version_from_tag(&self, tag: &str) -> Option<String> {
        let version = tag.strip_prefix(self.tag_prefix)?;
        semver::Version::parse(version)
            .ok()
            .map(|_| version.to_owned())
    }

    /// Archive extension for a target: zip on Windows, tar.gz elsewhere.
    pub fn asset_extension(target: &str) -> &'static str {
        if is_windows_target(target) {
            "zip"
        } else {
            "tar.gz"
        }
    }

    /// Expected asset filename, e.g. `memoria-gpui-0.3.0-x86_64-pc-windows-msvc.zip`.
    pub fn asset_name(&self, version: &str, target: &str) -> String {
        format!(
            "{}-{}-{}.{}",
            self.asset_stem,
            version,
            target,
            Self::asset_extension(target)
        )
    }

    /// Executable path inside the archive for `target`. Darwin tarballs ship a
    /// signed `<Name>.app` bundle at the root — the launchable file is its
    /// `Contents/MacOS` binary, and launching it directly still registers the
    /// app with LaunchServices.
    pub fn executable(&self, target: &str) -> String {
        if is_windows_target(target) {
            format!("{}.exe", self.asset_stem)
        } else if target.ends_with("-apple-darwin") {
            format!(
                "{}.app/Contents/MacOS/{}",
                self.bundle_name, self.asset_stem
            )
        } else {
            self.asset_stem.to_owned()
        }
    }
}

/// The store's app list — empty, on purpose.
///
/// Atlas is the product's app, and it installs from its own releases like any
/// other: a new one is a new install record, not a new row here. The table
/// survives for the store that installs, launches and shortcuts whatever an
/// install record says ([`ReleaseTarget`] carries the naming rules), so nothing
/// in this file has to know an id.
pub const NATIVE_APPS: &[NativeAppDescriptor] = &[];

/// The descriptor the unit tests exercise — release naming, install layout,
/// shortcuts, dev env overrides. Not in [`NATIVE_APPS`]: the product ships no
/// hardcoded apps, and a fixture in the table would be one.
#[cfg(test)]
pub(crate) const TEST_APP: NativeAppDescriptor = NativeAppDescriptor {
    id: "computer.mundus.test-app",
    name: "Test App",
    repository: "makekosmos/test-app",
    tag_prefix: "v",
    asset_stem: "test-app",
    env_override: "TEST_APP_EXECUTABLE",
};

fn is_windows_target(target: &str) -> bool {
    target.ends_with("-pc-windows-msvc")
}

/// The host's app-release target triple, or `None` when this platform has no
/// published asset. Windows assets are zips; unix targets ship tar.gz, which
/// `install_archive` extracts via the same safety rules. Only aarch64 macOS
/// builds are published — x86_64 macOS and Linux get `None`.
pub fn host_app_target() -> Option<&'static str> {
    if cfg!(windows) && cfg!(target_arch = "x86_64") {
        Some("x86_64-pc-windows-msvc")
    } else if cfg!(windows) && cfg!(target_arch = "aarch64") {
        Some("aarch64-pc-windows-msvc")
    } else if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
        Some("aarch64-apple-darwin")
    } else {
        None
    }
}

impl NativeAppDescriptor {
    /// This app's naming rules, for the release and install paths.
    pub fn target(&self) -> ReleaseTarget<'_> {
        ReleaseTarget {
            repository: self.repository,
            tag_prefix: self.tag_prefix,
            asset_stem: self.asset_stem,
            bundle_name: self.name,
        }
    }

    /// `v1.2.3` / `gpui-v1.2.3` release tag for a bare semver.
    pub fn release_tag(&self, version: &str) -> String {
        self.target().release_tag(version)
    }

    /// Strip the tag prefix back to a bare semver, if `tag` is one of ours.
    pub fn version_from_tag(&self, tag: &str) -> Option<String> {
        self.target().version_from_tag(tag)
    }

    /// Archive extension for a target: zip on Windows, tar.gz elsewhere.
    pub fn asset_extension(target: &str) -> &'static str {
        ReleaseTarget::asset_extension(target)
    }

    /// Expected asset filename, e.g. `memoria-gpui-0.3.0-x86_64-pc-windows-msvc.zip`.
    pub fn asset_name(&self, version: &str, target: &str) -> String {
        self.target().asset_name(version, target)
    }

    /// Executable path inside the archive for `target`.
    pub fn executable(&self, target: &str) -> String {
        self.target().executable(target)
    }
}

pub fn app_descriptor(id: &str) -> Option<&'static NativeAppDescriptor> {
    NATIVE_APPS.iter().find(|app| app.id == id)
}
