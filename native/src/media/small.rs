//! Small pictures: avatars, logos of servers and thumbnails of attached files.

use base64::prelude::{Engine, BASE64_STANDARD as BASE64};
use iced::Size;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, RgbaImage};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use super::decode::{decode, open};
use super::download::MAX_IMAGE_BYTES;
use super::*;

/// Turns an image file into the logo of a server: a small square PNG in base64, kept in its settings.
pub fn read_logo(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    logo_from(&std::fs::read(path).ok()?)
}

/// The same for an image that was already read.
pub fn logo_from(bytes: &[u8]) -> Option<String> {
    // Twice the largest size it is shown in, for scaled screens.
    let image = open(bytes)?.resize_to_fill(128, 128, FilterType::Lanczos3);
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(BASE64.encode(png.into_inner()))
}

/// The logo from the settings of a server, ready to be shown.
pub fn logo(png: &str, size: f32, corner: f32) -> Option<Picture> {
    decode(&BASE64.decode(png).ok()?, Size::new(size, size), 2.0, corner, false, false, false)
}

/// A small square from an image file; None for other files.
pub fn thumbnail(bytes: &[u8]) -> Option<Picture> {
    let side = 2 * THUMBNAIL as u32;
    let pixels = open(bytes)?.resize_to_fill(side, side, FilterType::Triangle).into_rgba8();
    Some(Picture::new(pixels, Size::new(THUMBNAIL, THUMBNAIL), 2.0 * CORNER, None))
}

/// Turns an image file into the picture shown to other Lunas: a `data:` address of at most `max` characters.
pub fn read_face(path: &Path, max: usize) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let file = std::fs::read(path).ok()?;
    let address = |format: &str, bytes: &[u8]| format!("data:image/{format};base64,{}", BASE64.encode(bytes));
    // Four characters for every three bytes, after the start of the address.
    if let Some(gif) = crate::face::animated(&file, max.saturating_sub(address("gif", &[]).len()) / 4 * 3) {
        return Some(address("gif", &gif));
    }
    let image = open(&file)?.resize_to_fill(64, 64, FilterType::Lanczos3);
    let mut webp = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.to_rgba8()).write_to(&mut webp, ImageFormat::WebP).ok()?;
    let webp = address("webp", webp.get_ref());
    if webp.len() <= max {
        return Some(webp);
    }
    // JPEG has no transparency, so what is behind it becomes white.
    let mut plain = RgbaImage::from_pixel(64, 64, image::Rgba([255; 4]));
    image::imageops::overlay(&mut plain, &image.to_rgba8(), 0, 0);
    let plain = DynamicImage::ImageRgba8(plain).into_rgb8();
    [90, 80, 65, 50, 35, 20].into_iter().find_map(|quality| {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&plain).ok()?;
        Some(address("jpeg", &jpeg)).filter(|face| face.len() <= max)
    })
}

/// A picture that a Luna sent, round and ready to be shown.
pub fn face(address: &str) -> Option<Picture> {
    let (_, data) = address.strip_prefix("data:image/")?.split_once(";base64,")?;
    let mut face = decode(&BASE64.decode(data).ok()?, Size::new(64.0, 64.0), 2.0, 32.0, false, false, true)?;
    // Moving ones have half the pixels, but are shown as large as the others.
    face.size = Size::new(64.0, 64.0);
    if let Some(film) = face.film.as_mut().and_then(Arc::get_mut) {
        film.slow_down();
    }
    Some(face)
}
