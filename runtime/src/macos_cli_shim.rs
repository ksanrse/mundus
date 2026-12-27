// Auto-link `~/.local/bin/mundus` -> `<App>.app/Contents/MacOS/mundus-server`
// when `mundus-engine` runs from a macOS `.app` bundle. Dev/test binaries in
// `target/` are ignored so local runs never touch `~/.local/bin`.

use std::ffi::OsStr;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{fs, io};

const SERVER_BIN: &str = "mundus-server";
const SHIM_NAME: &str = "mundus";

#[derive(Debug, PartialEq, Eq)]
enum ShimOutcome {
    Created(PathBuf),
    Updated(PathBuf),
    Unchanged,
    Skipped,
    RefusedNotSymlink,
    RefusedUnrelatedSymlink(PathBuf),
}

/// Ensure `~/.local/bin/mundus` points to the bundled `mundus-server` binary.
/// Best-effort: logs warnings on failure and never blocks Engine startup.
pub fn ensure_cli_shim() {
    let (Ok(exe), Some(home)) = (
        std::env::current_exe(),
        std::env::var_os("HOME").filter(|v| !v.is_empty()),
    ) else {
        return;
    };
    match ensure_cli_shim_at(&exe, Path::new(&home)) {
        Ok(ShimOutcome::Created(to)) => {
            tracing::info!(target = %to.display(), "created ~/.local/bin/mundus CLI shim");
        }
        Ok(ShimOutcome::Updated(to)) => {
            tracing::info!(target = %to.display(), "updated ~/.local/bin/mundus CLI shim");
        }
        Ok(ShimOutcome::RefusedNotSymlink) => {
            tracing::warn!("~/.local/bin/mundus exists and is not a symlink; leaving untouched");
        }
        Ok(ShimOutcome::RefusedUnrelatedSymlink(existing)) => {
            tracing::warn!(
                existing = %existing.display(),
                "~/.local/bin/mundus points to an unrelated binary; leaving untouched"
            );
        }
        Ok(ShimOutcome::Unchanged | ShimOutcome::Skipped) => {}
        Err(error) => {
            tracing::warn!(error = %error, "failed to update ~/.local/bin/mundus CLI shim");
        }
    }
}

fn bundled_server_path(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name() == Some(OsStr::new("MacOS"))
        && contents.file_name() == Some(OsStr::new("Contents"))
        && app.extension() == Some(OsStr::new("app")))
    .then(|| macos.join(SERVER_BIN))
}

fn is_broken_symlink(link_path: &Path) -> bool {
    matches!(fs::metadata(link_path), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

fn replace_symlink_atomic(bin_dir: &Path, link_path: &Path, target: &Path) -> io::Result<()> {
    let tmp = bin_dir.join(format!(".{SHIM_NAME}.shim.tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    symlink(target, &tmp)?;
    if let Err(err) = fs::rename(&tmp, link_path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn ensure_cli_shim_at(exe: &Path, home_dir: &Path) -> io::Result<ShimOutcome> {
    let Some(target) = bundled_server_path(exe).filter(|p| p.is_file()) else {
        return Ok(ShimOutcome::Skipped);
    };
    let bin_dir = home_dir.join(".local/bin");
    let link_path = bin_dir.join(SHIM_NAME);
    match fs::symlink_metadata(&link_path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(&bin_dir)?;
            symlink(&target, &link_path)?;
            Ok(ShimOutcome::Created(target))
        }
        Err(err) => Err(err),
        Ok(meta) if !meta.file_type().is_symlink() => Ok(ShimOutcome::RefusedNotSymlink),
        Ok(_) => {
            let existing = fs::read_link(&link_path)?;
            if existing == target {
                return Ok(ShimOutcome::Unchanged);
            }
            let is_mundus = existing.file_name() == Some(OsStr::new(SERVER_BIN));
            if !is_mundus && !is_broken_symlink(&link_path) {
                return Ok(ShimOutcome::RefusedUnrelatedSymlink(existing));
            }
            replace_symlink_atomic(&bin_dir, &link_path, &target)?;
            Ok(ShimOutcome::Updated(target))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ShimOutcome::*;
    use super::*;
    use tempfile::TempDir;

    fn make_bundle(root: &Path, app_name: &str) -> (PathBuf, PathBuf) {
        let macos = root.join(app_name).join("Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        let (engine, server) = (macos.join("mundus-engine"), macos.join(SERVER_BIN));
        fs::write(&engine, b"engine").unwrap();
        fs::write(&server, b"server").unwrap();
        (engine, server)
    }

    fn make_home_bin(root: &Path) -> (PathBuf, PathBuf) {
        let home = root.join("home");
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        (home, bin.join(SHIM_NAME))
    }

    fn run(exe: &Path, home: &Path) -> ShimOutcome {
        ensure_cli_shim_at(exe, home).unwrap()
    }

    #[test]
    fn cli_shim_creates_symlink_when_absent_and_is_idempotent() {
        let tmp = TempDir::new().unwrap();
        let (engine, server) = make_bundle(tmp.path(), "Mundus.app");
        let home = tmp.path().join("home");

        assert_eq!(run(&engine, &home), Created(server.clone()));
        assert_eq!(
            fs::read_link(home.join(".local/bin/mundus")).unwrap(),
            server
        );
        assert_eq!(run(&engine, &home), Unchanged);
    }

    #[test]
    fn cli_shim_updates_stale_and_broken_symlinks() {
        let tmp = TempDir::new().unwrap();
        let (_, old_server) = make_bundle(tmp.path(), "OldMundus.app");
        let (engine, server) = make_bundle(tmp.path(), "Mundus.app");
        let (home, link) = make_home_bin(tmp.path());

        symlink(&old_server, &link).unwrap();
        assert_eq!(run(&engine, &home), Updated(server.clone()));
        assert_eq!(fs::read_link(&link).unwrap(), server);

        let vanished = tmp.path().join("gone/other-bin");
        replace_symlink_atomic(link.parent().unwrap(), &link, &vanished).unwrap();
        assert_eq!(run(&engine, &home), Updated(server.clone()));
        assert_eq!(fs::read_link(&link).unwrap(), server);
    }

    #[test]
    fn cli_shim_refuses_to_overwrite_regular_file() {
        let tmp = TempDir::new().unwrap();
        let (engine, _) = make_bundle(tmp.path(), "Mundus.app");
        let (home, existing) = make_home_bin(tmp.path());
        fs::write(&existing, b"user-script").unwrap();

        assert_eq!(run(&engine, &home), RefusedNotSymlink);
        assert_eq!(fs::read(&existing).unwrap(), b"user-script");
    }

    #[test]
    fn cli_shim_refuses_to_overwrite_unrelated_symlink() {
        let tmp = TempDir::new().unwrap();
        let (engine, _) = make_bundle(tmp.path(), "Mundus.app");
        let (home, link) = make_home_bin(tmp.path());
        let other = tmp.path().join("other-tool");
        fs::write(&other, b"other").unwrap();
        symlink(&other, &link).unwrap();

        assert_eq!(run(&engine, &home), RefusedUnrelatedSymlink(other.clone()));
        assert_eq!(fs::read_link(&link).unwrap(), other);
    }

    #[test]
    fn cli_shim_skips_outside_app_bundle() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("target/debug");
        fs::create_dir_all(&dir).unwrap();
        let engine = dir.join("mundus-engine");
        fs::write(&engine, b"engine").unwrap();
        fs::write(dir.join(SERVER_BIN), b"server").unwrap();
        let home = tmp.path().join("home");

        assert_eq!(run(&engine, &home), Skipped);
        assert!(!home.join(".local").exists());
    }
}
