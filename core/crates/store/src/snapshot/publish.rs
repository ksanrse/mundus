use std::fs;
use std::io;
use std::path::Path;

/// Publish a staged file to `dest` without overwriting an existing destination.
///
/// Uses `fs::hard_link` where the OS allows it; falls back to `fs::rename` when
/// hard links are forbidden by policy or filesystem (for example Android
/// SELinux `untrusted_app` denies `link(2)`/`linkat(2)` with `EACCES`).
pub(super) fn publish_no_clobber(src: &Path, dest: &Path) -> io::Result<()> {
    publish_with(src, dest, |from, to| fs::hard_link(from, to))
}

/// Publish a copy of `src` at `dest` without overwriting `dest` and without
/// removing `src`. Falls back to `create_new` copy + sync when `hard_link` is
/// disallowed by OS policy or filesystem.
pub(super) fn copy_no_clobber(src: &Path, dest: &Path) -> io::Result<()> {
    copy_with(src, dest, |from, to| fs::hard_link(from, to))
}

fn is_hard_link_disallowed(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::Unsupported
    )
}

fn publish_with<F>(src: &Path, dest: &Path, link: F) -> io::Result<()>
where
    F: FnOnce(&Path, &Path) -> io::Result<()>,
{
    match link(src, dest) {
        Ok(()) => Ok(()),
        Err(error) if is_hard_link_disallowed(&error) => {
            if dest.exists() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "destination already exists",
                ));
            }
            fs::rename(src, dest)
        }
        Err(error) => Err(error),
    }
}

fn copy_with<F>(src: &Path, dest: &Path, link: F) -> io::Result<()>
where
    F: FnOnce(&Path, &Path) -> io::Result<()>,
{
    match link(src, dest) {
        Ok(()) => Ok(()),
        Err(error) if is_hard_link_disallowed(&error) => {
            let mut input = fs::File::open(src)?;
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dest)?;
            let result = io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
            if result.is_err() {
                drop(output);
                let _ = fs::remove_file(dest);
            }
            result
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eacces(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    }

    #[test]
    fn publish_falls_back_to_rename_on_eacces_and_refuses_overwrite() {
        let dir = crate::test_support::test_temp_dir().expect("tempdir");
        let src = dir.path().join("staged.tmp");
        let dest = dir.path().join("final.json");
        fs::write(&src, b"hello").expect("write src");

        publish_with(&src, &dest, eacces).expect("fallback publish");
        assert_eq!(fs::read(&dest).expect("read dest"), b"hello");
        assert!(!src.exists());

        let second = dir.path().join("staged2.tmp");
        fs::write(&second, b"other").expect("write second");
        let err = publish_with(&second, &dest, eacces).expect_err("must not overwrite");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&dest).expect("read dest after refuse"), b"hello");
    }

    #[test]
    fn copy_falls_back_on_eacces_preserves_source_and_refuses_overwrite() {
        let dir = crate::test_support::test_temp_dir().expect("tempdir");
        let src = dir.path().join("capsule.db");
        let dest = dir.path().join("visible.db");
        fs::write(&src, b"capsule-bytes").expect("write src");

        copy_with(&src, &dest, eacces).expect("fallback copy");
        assert_eq!(fs::read(&src).expect("src still present"), b"capsule-bytes");
        assert_eq!(fs::read(&dest).expect("dest copied"), b"capsule-bytes");

        let err = copy_with(&src, &dest, eacces).expect_err("must not overwrite");
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }
}
