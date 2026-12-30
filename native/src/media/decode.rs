//! Makes a picture that can be shown from the bytes of a file.

use crate::film::{is_film, Film};
use iced::advanced::image::Handle;
use iced::Size;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

/// Largest image in memory while it is made smaller.
const MAX_DECODED_BYTES: u64 = 200 * 1024 * 1024;
/// Smaller pictures, like avatars, stay as they are.
pub const MIN_PACKED_BYTES: usize = 32 * 1024;
#[derive(Debug, Clone)]
pub struct Picture {
    pub handle: Handle,
    /// On the screen, before scaling to the space there is.
    pub size: Size,
    pub bytes: usize,
    pub packed: Option<Packed>,
    /// Its frames, when it is an animated one.
    pub film: Option<Arc<Film>>,
}

impl Picture {
    pub fn new(mut pixels: RgbaImage, size: Size, corner: f32, packed: Option<Packed>) -> Self {
        round_corners(&mut pixels, corner);
        let (width, height) = pixels.dimensions();
        let bytes = pixels.into_raw();
        let film = packed
            .as_ref()
            .filter(|packed| is_film(&packed.file))
            .map(|packed| Arc::new(Film::new(packed.file.clone(), packed.pixels, corner)));
        Self { size, bytes: bytes.len(), handle: Handle::from_rgba(width, height, bytes), packed, film }
    }
}

/// A compressed preview, some 20 times smaller, from which the picture is made again without the network.
/// Of an animated one it is the whole file.
#[derive(Debug, Clone)]
pub struct Packed {
    pub file: Arc<[u8]>,
    pub size: Size,
    pub pixels: (u32, u32),
    pub corner: f32,
}

impl Packed {
    fn new(pixels: &RgbaImage, size: Size, corner: f32) -> Option<Self> {
        let mut file = Cursor::new(Vec::new());
        if pixels.pixels().all(|pixel| pixel.0[3] == 255) {
            let plain = DynamicImage::ImageRgba8(pixels.clone()).into_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 90).encode_image(&plain).ok()?;
        } else {
            // JPEG has no transparency.
            pixels.write_to(&mut file, ImageFormat::WebP).ok()?;
        }
        Some(Self { file: file.into_inner().into(), size, pixels: pixels.dimensions(), corner })
    }

    pub fn unpack(self) -> Option<Picture> {
        let mut image = open(&self.file)?;
        let (width, height) = self.pixels;
        if image.width() != width {
            image = image.thumbnail_exact(width, height);
        }
        Some(Picture::new(image.into_rgba8(), self.size, self.corner, Some(self)))
    }
}

/// shortcut: animated PNGs show their first frame, let `film.rs` read them when they get common.
pub fn decode(bytes: &[u8], max: Size, scale: f32, corner: f32, is_thumbnail: bool, packs: bool, plays: bool) -> Option<Picture> {
    // One at a time, because a photo needs far more memory than its preview.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|error| error.into_inner());

    let mut image = open(bytes)?;
    if is_thumbnail {
        // The thumbnail has black bars above and below.
        let height = image.width() * 9 / 16;
        image = image.crop_imm(0, image.height().saturating_sub(height) / 2, image.width(), height);
    }
    let natural = Size::new(image.width() as f32, image.height() as f32);
    let shrink = (max.width / natural.width).min(max.height / natural.height).min(1.0);
    let size = Size::new((natural.width * shrink).round().max(1.0), (natural.height * shrink).round().max(1.0));
    let (width, height) = ((size.width * scale).round() as u32, (size.height * scale).round() as u32);
    if width < image.width() {
        image = image.thumbnail_exact(width, height.max(1));
    }
    let pixels = image.into_rgba8();
    let corner = corner * pixels.width() as f32 / size.width;
    let packed = if plays && is_film(bytes) {
        Some(Packed { file: bytes.into(), size, pixels: pixels.dimensions(), corner })
    } else if packs && pixels.len() >= MIN_PACKED_BYTES {
        Packed::new(&pixels, size, corner)
    } else {
        None
    };
    Some(Picture::new(pixels, size, corner, packed))
}

/// Reads an image the right way up, unless it is too large.
pub fn open(bytes: &[u8]) -> Option<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image)
}

pub fn round_corners(image: &mut RgbaImage, radius: f32) {
    let (width, height) = (image.width() as f32, image.height() as f32);
    let radius = radius.min(width / 2.0).min(height / 2.0);
    let edge = radius.ceil() as u32;
    let (columns, rows) = image.dimensions();
    for y in (0..edge.min(rows)).chain(rows.saturating_sub(edge)..rows) {
        for x in (0..edge.min(columns)).chain(columns.saturating_sub(edge)..columns) {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let outside = |at: f32, length: f32| (radius - at).max(at - (length - radius)).max(0.0);
            let cover = (radius + 0.5 - outside(px, width).hypot(outside(py, height))).clamp(0.0, 1.0);
            let alpha = &mut image.get_pixel_mut(x, y).0[3];
            // A narrow image visits a pixel twice, so the result must not depend on the order.
            *alpha = (*alpha).min((255.0 * cover) as u8);
        }
    }
}
