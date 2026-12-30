//! Pure path comparison against an injected set of live roots.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// Symlink hops before a path is treated as unresolvable (and so refused).
const MAX_LINKS: usize = 40;

/// The live data directories of one user.
#[derive(Debug, Clone)]
pub struct LiveRoots(Vec<PathBuf>);

impl LiveRoots {
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self(roots)
    }

    /// Whether `path` is a live root, lies inside one, or contains one. A path
    /// that cannot be resolved counts as touching: the gate fails closed.
    pub fn touches(&self, path: &Path) -> bool {
        // SQLite's own names for "no file at all".
        if path.as_os_str().is_empty() || path == Path::new(":memory:") {
            return false;
        }
        // `file:` URIs would be resolved by SQLite, not by this comparison.
        if path.to_string_lossy().starts_with("file:") {
            return true;
        }
        let Some(path) = resolve(path) else {
            return true;
        };
        self.0.iter().any(|root| {
            resolve(root).is_none_or(|root| inside(&path, &root) || inside(&root, &path))
        })
    }
}

/// Absolute, with `.`, `..` and every symlink (dangling ones too) resolved; the
/// part that does not exist yet is kept as written.
pub(crate) fn resolve(path: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    let mut pending: VecDeque<OsString> = parts(&absolute);
    let mut resolved = PathBuf::new();
    let mut links = 0;
    while let Some(part) = pending.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::CurDir) | None => {}
            Some(Component::ParentDir) => {
                resolved.pop();
            }
            Some(Component::Prefix(_) | Component::RootDir) => resolved.push(&part),
            Some(Component::Normal(_)) => {
                let next = resolved.join(&part);
                match std::fs::read_link(&next) {
                    Ok(target) => {
                        links += 1;
                        if links > MAX_LINKS {
                            return None;
                        }
                        if target.is_absolute() {
                            resolved = PathBuf::new();
                        }
                        let mut rest = parts(&target);
                        rest.append(&mut pending);
                        pending = rest;
                    }
                    Err(_) => resolved = next,
                }
            }
        }
    }
    Some(resolved)
}

fn parts(path: &Path) -> VecDeque<OsString> {
    path.components()
        .map(|component| component.as_os_str().to_owned())
        .collect()
}

/// Whether `path` is `root` or below it, by name or by file identity.
fn inside(path: &Path, root: &Path) -> bool {
    if names_start_with(path, root) {
        return true;
    }
    // Names differ, but an alias (macOS firmlink, Windows short name or UNC
    // path) can still reach the same directory: compare what exists by identity.
    let Some(anchor) = root.ancestors().find(|ancestor| ancestor.exists()) else {
        return false;
    };
    let Ok(tail) = root.strip_prefix(anchor) else {
        return false;
    };
    path.ancestors()
        .filter(|ancestor| same_file(ancestor, anchor))
        .any(|ancestor| {
            path.strip_prefix(ancestor)
                .is_ok_and(|rest| names_start_with(rest, tail))
        })
}

fn names_start_with(path: &Path, prefix: &Path) -> bool {
    let mut names = path.components();
    prefix.components().all(|expected| {
        names
            .next()
            .is_some_and(|name| fold(name) == fold(expected))
    })
}

/// macOS and Windows volumes ignore letter case (and Windows trailing dots and
/// spaces), so the comparison does too.
fn fold(component: Component<'_>) -> OsString {
    let name = component.as_os_str();
    if cfg!(windows) {
        name.to_string_lossy()
            .trim_end_matches(['.', ' '])
            .to_lowercase()
            .into()
    } else if cfg!(target_os = "macos") {
        name.to_string_lossy().to_lowercase().into()
    } else {
        name.to_owned()
    }
}

#[cfg(unix)]
fn same_file(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(left), std::fs::metadata(right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => false,
    }
}

#[cfg(windows)]
fn same_file(left: &Path, right: &Path) -> bool {
    ::same_file::is_same_file(left, right).unwrap_or(false)
}
