//! sha256 integrity helpers for connector packages.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Lowercase hex sha256 of `bytes` — the format `entrySha256` pins.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(hex, "{byte:02x}").expect("writing into a String cannot fail");
    }
    hex
}

/// Lowercase hex sha256 of the file at `path`.
pub fn file_sha256(path: &Path) -> std::io::Result<String> {
    Ok(sha256_hex(&std::fs::read(path)?))
}

/// The sha256 digest over a package's file map — the format
/// `scripts/build-connectors.mjs` pins in `integrity.json` and in the
/// bundle `catalog.json` integrity block: the lowercase hex sha256 of
/// the concatenated `"<hash>  <name>\n"` lines (two spaces between hash
/// and name, newline-terminated) over the file names in sorted order.
///
/// `files` is a [`BTreeMap`], so iteration is already sorted; the build
/// sorts the same way (byte order, which matches the build's string
/// sort for the ASCII payload names connectors use — a pure-integer
/// file name would order differently in JS object iteration and does
/// not occur in connector payloads).
pub fn integrity_digest(files: &BTreeMap<String, String>) -> String {
    let mut input = String::new();
    for (name, hash) in files {
        writeln!(input, "{hash}  {name}").expect("writing into a String cannot fail");
    }
    sha256_hex(input.as_bytes())
}
