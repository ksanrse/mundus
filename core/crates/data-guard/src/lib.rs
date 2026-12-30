#![cfg_attr(test, allow(clippy::unwrap_used))]
//! The one gate between unofficial builds and the user's live Mundus data.
//!
//! A build is official only when `MUNDUS_OFFICIAL_BUILD=1` was set while it was
//! compiled; only the release workflows set it. Every other build (debug, local
//! `--release`, local packaging, tests) keeps its data in `Mundus Dev` and is
//! refused any path that is, is inside, or contains a live data directory.
//!
//! Every place that opens a database, a discovery lock or a data directory goes
//! through [`check`] (usually by building a [`DataPath`]);
//! `scripts/check-live-data.mjs` keeps it that way.

use std::fmt;
use std::ops::Deref;
use std::path::{Path, PathBuf};

mod foreign_lock;
mod launch;
mod live;
mod lock_origin;
#[cfg(feature = "sqlite")]
pub mod sqlite;
mod system;
#[cfg(test)]
mod tests;

pub use launch::check_launch;
pub use live::LiveRoots;
pub use lock_origin::{check_lock_origin, ForeignLock};

/// Whether this binary was built by a release workflow.
pub const OFFICIAL_BUILD: bool = is_one(option_env!("MUNDUS_OFFICIAL_BUILD"));

/// Directory name under the platform config and local data roots.
pub const PRODUCT_DIR_NAME: &str = if OFFICIAL_BUILD {
    "Mundus"
} else {
    "Mundus Dev"
};

/// Data directory name of the standalone server.
pub const SERVER_DIR_NAME: &str = if OFFICIAL_BUILD {
    "mundus-server"
} else {
    "mundus-server-dev"
};

/// What `--build-info` prints; the release workflows compare it verbatim.
pub const BUILD_INFO: &str = if OFFICIAL_BUILD {
    "mundus-build: official"
} else {
    "mundus-build: unofficial"
};

const fn is_one(value: Option<&str>) -> bool {
    match value {
        Some(value) => matches!(value.as_bytes(), b"1"),
        None => false,
    }
}

/// An unofficial build was pointed at live data (or could not rule it out).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDataRefused {
    pub path: PathBuf,
    /// Set when the folder is refused for the lock file lying in it.
    pub foreign_lock: Option<PathBuf>,
}

impl fmt::Display for LiveDataRefused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(lock) = &self.foreign_lock {
            return write!(
                formatter,
                "Неофициальная сборка Mundus не открывает эту папку: по файлу {} с ней \
                 работает официальная или старая программа (нет \"official_build\": \
                 false). Укажите другую папку",
                lock.display()
            );
        }
        write!(
            formatter,
            "Неофициальная сборка Mundus не открывает рабочие данные: {}. \
             Они доступны только официальной сборке. Уберите MUNDUS_DATA_DIR, \
             KOSMOS_DATA_DIR, MUNDUS_DB_PATH или --data-dir либо укажите другую папку",
            self.path.display()
        )
    }
}

impl std::error::Error for LiveDataRefused {}

/// Refuses `path` in an unofficial build when it touches live data.
pub fn check(path: &Path) -> Result<(), LiveDataRefused> {
    // A phone app lives in its own sandbox: there is no desktop data to reach.
    if OFFICIAL_BUILD || cfg!(any(target_os = "android", target_os = "ios")) {
        return Ok(());
    }
    if extra::touches(path) {
        return Err(refused(path, None));
    }
    outside_live(system::live_roots(), path)?;
    match foreign_lock::find(path) {
        Some(lock) => Err(refused(path, Some(lock))),
        None => Ok(()),
    }
}

/// Refuses everything when the system cannot say where the live data is.
fn outside_live(roots: Option<LiveRoots>, path: &Path) -> Result<(), LiveDataRefused> {
    roots
        .filter(|roots| !roots.touches(path))
        .map(|_| ())
        .ok_or_else(|| refused(path, None))
}

fn refused(path: &Path, foreign_lock: Option<PathBuf>) -> LiveDataRefused {
    LiveDataRefused {
        path: path.to_path_buf(),
        foreign_lock,
    }
}

pub use extra::{also_refuse, ExtraRoot};
pub use foreign_lock::mark_official_folder;

mod extra {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use crate::LiveRoots;

    thread_local! {
        static EXTRA: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    /// Lets a test stand a temp folder in for the live one and drive the real
    /// openers against it. It only ever refuses more, so nothing can use it to
    /// get past the fence. Ends when the value is dropped, on this thread.
    pub fn also_refuse(root: impl Into<PathBuf>) -> ExtraRoot {
        EXTRA.with_borrow_mut(|roots| roots.push(root.into()));
        ExtraRoot(std::marker::PhantomData)
    }

    #[must_use]
    pub struct ExtraRoot(std::marker::PhantomData<*const ()>);

    impl Drop for ExtraRoot {
        fn drop(&mut self) {
            EXTRA.with_borrow_mut(Vec::pop);
        }
    }

    pub(crate) fn touches(path: &Path) -> bool {
        EXTRA.with_borrow(|roots| !roots.is_empty() && LiveRoots::new(roots.clone()).touches(path))
    }
}

/// Refuses the data-dir environment overrides that name live data, so a binary
/// can fail at start instead of quietly looking somewhere else.
pub fn check_env_overrides() -> Result<(), LiveDataRefused> {
    for name in [
        "MUNDUS_DATA_DIR",
        "KOSMOS_DATA_DIR", // MIGRATION(KOS-267)
        "MUNDUS_DB_PATH",
        "MUNDUS_APPS_DIR",
    ] {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            check(Path::new(&value))?;
        }
    }
    Ok(())
}

/// A path this build is allowed to open. There is no other way to make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataPath(PathBuf);

impl DataPath {
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, LiveDataRefused> {
        let path = path.into();
        check(&path)?;
        Ok(Self(path))
    }

    pub fn into_path_buf(self) -> PathBuf {
        self.0
    }
}

impl Deref for DataPath {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for DataPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}
