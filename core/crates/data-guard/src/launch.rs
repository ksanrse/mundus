//! An unofficial build never starts an official Mundus binary: that binary
//! would open the live data on the unofficial build's behalf.
//!
//! The file is inspected, never run. Versions that predate `--build-info`
//! ignore the flag and start for real, so asking them is not an option; a file
//! without the unofficial marker counts as official.

use std::path::Path;

/// Refuses to let an unofficial build launch `binary`.
pub fn check_launch(binary: &Path) -> Result<(), String> {
    if crate::OFFICIAL_BUILD || is_unofficial_binary(binary) {
        return Ok(());
    }
    Err(format!(
        "Неофициальная сборка Mundus не запускает официальный Engine: {}. \
         Соберите Engine из исходников или укажите его в MUNDUS_ENGINE_PATH",
        binary.display()
    ))
}

fn is_unofficial_binary(binary: &Path) -> bool {
    // Assembled at run time so that no binary carries the marker merely
    // because it can look for it.
    let marker = ["mundus-build:", "unofficial"].map(std::hint::black_box);
    let marker = marker.join(" ");
    std::fs::read(binary).is_ok_and(|bytes| {
        bytes
            .windows(marker.len())
            .any(|window| window == marker.as_bytes())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_marked_binaries_may_be_launched() {
        let temp = tempfile::tempdir().unwrap();
        let write = |name: &str, body: &str| {
            let path = temp.path().join(name);
            std::fs::write(&path, body).unwrap();
            path
        };
        let ours = write("ours", "\0\0mundus-build: unofficial\0");
        assert!(check_launch(&ours).is_ok());
        for official in [
            write("official", "\0mundus-build: official\0"),
            write("old", "an Engine from before the marker existed"),
            temp.path().join("missing"),
        ] {
            let error = check_launch(&official).unwrap_err();
            assert!(error.contains("не запускает официальный Engine"), "{error}");
        }
    }
}
