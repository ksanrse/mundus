//! Streaming-import wire contract constants and validators
//! (`connectors.import.*`, contract v3).
//!
//! The import ops carry DATA only — window text, a file name label and
//! byte counters — never code bytes or filesystem paths. Every limit here
//! is enforced on the origin (fail fast, before a frame is sent) and again
//! on the target (authoritative gate) by the kernel parameter matrix, and
//! re-checked by the host runtime seam as defense in depth.

/// The maximum UTF-8 byte length of one `connectors.import.chunk` window
/// text (256 KiB). `connectors.import.begin` answers this as
/// `windowBytes` so the manager slices the file accordingly — at UTF-8
/// character boundaries, host-side.
pub const CONNECTOR_IMPORT_WINDOW_BYTES: usize = 256 * 1024;

/// The maximum declared `totalBytes` of one import (512 MiB) — the
/// target's disk spool cap. Larger imports are refused at begin with a
/// clear error; the single-message `connectors.run` input limit is
/// unchanged by this cap.
pub const CONNECTOR_IMPORT_TOTAL_BYTES_CAP: u64 = 512 * 1024 * 1024;

/// The import session time-to-live on the target (1 hour). A session with
/// no activity for this long is swept: its VM thread is dropped and its
/// temp spool file deleted.
pub const CONNECTOR_IMPORT_SESSION_TTL_SECS: u64 = 3600;

/// Validate the `connectors.import.begin` file name: a non-empty label of
/// at most 255 characters that is not a path (no separators, not `.`/`..`).
pub fn validate_import_file_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("connectors.import fileName must be a non-empty string".to_string());
    }
    if name.chars().count() > 255 {
        return Err("connectors.import fileName is over 255 characters".to_string());
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(format!(
            "connectors.import fileName {name:?} must be a name, not a path"
        ));
    }
    Ok(())
}

/// Validate the declared `totalBytes` against the disk spool cap.
pub fn validate_import_total_bytes(total_bytes: u64) -> Result<(), String> {
    if total_bytes > CONNECTOR_IMPORT_TOTAL_BYTES_CAP {
        return Err(format!(
            "connectors.import totalBytes {total_bytes} exceeds the 512 MiB spool cap ({} bytes)",
            CONNECTOR_IMPORT_TOTAL_BYTES_CAP
        ));
    }
    Ok(())
}

/// Validate one chunk window text against the 256 KiB window limit
/// (measured in UTF-8 bytes).
pub fn validate_import_chunk_text(text: &str) -> Result<(), String> {
    if text.len() > CONNECTOR_IMPORT_WINDOW_BYTES {
        return Err(format!(
            "connectors.import chunk text is {} bytes, over the 256 KiB window ({} bytes)",
            text.len(),
            CONNECTOR_IMPORT_WINDOW_BYTES
        ));
    }
    Ok(())
}

/// Validate an import session id: a single safe path component (it names
/// the target's temp spool file), at most 64 characters.
pub fn validate_import_id(import_id: &str) -> Result<(), String> {
    if import_id.is_empty() || import_id.chars().count() > 64 {
        return Err("connectors.import importId must be 1-64 characters".to_string());
    }
    if import_id == "." || import_id == ".." {
        return Err(format!("connectors.import invalid importId {import_id:?}"));
    }
    if !import_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!(
            "connectors.import importId {import_id:?} must be a single safe path component"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_file_name_validation() {
        assert!(validate_import_file_name("workouts.csv").is_ok());
        for bad in ["", "   ", ".", "..", "a/b", "a\\b", &"x".repeat(256)] {
            assert!(
                validate_import_file_name(bad).is_err(),
                "{bad:?} must be refused"
            );
        }
    }

    #[test]
    fn import_total_bytes_cap() {
        assert!(validate_import_total_bytes(0).is_ok());
        assert!(validate_import_total_bytes(CONNECTOR_IMPORT_TOTAL_BYTES_CAP).is_ok());
        let error = validate_import_total_bytes(CONNECTOR_IMPORT_TOTAL_BYTES_CAP + 1)
            .expect_err("over-cap refused");
        assert!(error.contains("512 MiB spool cap"), "{error}");
    }

    #[test]
    fn import_chunk_text_window() {
        assert!(validate_import_chunk_text("").is_ok());
        assert!(validate_import_chunk_text(&"x".repeat(CONNECTOR_IMPORT_WINDOW_BYTES)).is_ok());
        let error = validate_import_chunk_text(&"x".repeat(CONNECTOR_IMPORT_WINDOW_BYTES + 1))
            .expect_err("over-window refused");
        assert!(error.contains("256 KiB window"), "{error}");
        // Multi-byte characters count as their UTF-8 byte length.
        let multibyte = "é".repeat(CONNECTOR_IMPORT_WINDOW_BYTES / 2);
        assert!(validate_import_chunk_text(&multibyte).is_ok());
        assert!(validate_import_chunk_text(&(multibyte + "é")).is_err());
    }

    #[test]
    fn import_id_validation() {
        assert!(validate_import_id("imp-0000001-0001").is_ok());
        for bad in ["", ".", "..", "a/b", "a b", &"x".repeat(65)] {
            assert!(validate_import_id(bad).is_err(), "{bad:?} must be refused");
        }
    }
}
