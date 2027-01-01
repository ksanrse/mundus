//! Image classification and single-image loading for `import.obsidian.run`.

use super::walk::WalkedImage;

/// Matches `kernel::content_files::MAX_FILE_BYTES` (64 MiB).
pub const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

pub struct PreparedImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
    pub file_name: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub fn classify_image_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "avif" => Some("image/avif"),
        "gif" => Some("image/gif"),
        "svg" => Some("image/svg+xml"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

pub fn prepare_image_for_import(img: &WalkedImage) -> Result<PreparedImage, String> {
    let raw = std::fs::read(&img.abs_path)
        .map_err(|e| format!("Failed to read image {}: {e}", img.rel_path))?;

    let (width, height) = if matches!(img.ext.as_str(), "png" | "jpg" | "jpeg") {
        image::image_dimensions(&img.abs_path)
            .map(|(w, h)| (Some(w), Some(h)))
            .unwrap_or((None, None))
    } else {
        (None, None)
    };

    Ok(PreparedImage {
        bytes: raw,
        mime_type: img.mime_type.to_owned(),
        file_name: img.file_name.clone(),
        width,
        height,
    })
}
