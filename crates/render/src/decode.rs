//! Decoding source images for pixelize: PNG, JPEG and WebP (what generators return).

use std::path::Path;

use crate::Image;

/// What [`decode`] read: the pixels, and whether the format was lossy (JPEG, lossy WebP), which
/// pixelize's grid detection needs to know.
pub struct Decoded {
    pub image: Image,
    pub lossy: bool,
}

/// Decode PNG, JPEG or WebP bytes (any bit depth or colour type) to RGBA8.
pub fn decode(bytes: &[u8]) -> std::io::Result<Decoded> {
    use image::ImageFormat;
    let format = image::guess_format(bytes).map_err(std::io::Error::other)?;
    let img = image::load_from_memory_with_format(bytes, format).map_err(std::io::Error::other)?.into_rgba8();
    let lossy = match format {
        ImageFormat::Jpeg => true,
        // VP8 (lossy) vs VP8L (lossless) chunk after the RIFF header.
        ImageFormat::WebP => bytes.get(12..16) == Some(b"VP8 "),
        _ => false,
    };
    let (w, h) = (img.width() as usize, img.height() as usize);
    Ok(Decoded { image: Image { width: w, height: h, data: img.into_raw() }, lossy })
}

/// [`decode`] a file.
pub fn decode_file(path: &Path) -> std::io::Result<Decoded> {
    decode(&std::fs::read(path)?)
}
