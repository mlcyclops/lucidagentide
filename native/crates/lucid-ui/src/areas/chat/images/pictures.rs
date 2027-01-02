// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pixels of a tool image: decoded away from the UI thread, one picture at a time, and kept as a
//! texture no larger than its card shows. The texture lives in the [`ChatImage`](super::ChatImage) it
//! belongs to, so it is freed with it.

use std::fmt;
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};

use super::super::views::images::decode_base64;
use super::parse_image_data_url;

/// The longest side of a picture on screen, in points (`.tool-img`).
pub const SHOWN_SIDE: u16 = 360;
/// The longest side of its texture: [`SHOWN_SIDE`] on a 2x screen.
const TEXTURE_SIDE: u32 = 720;
/// A picture with more pixels is not decoded: a few kilobytes can claim billions of them.
const MAX_PIXELS: u64 = 48 * 1024 * 1024;
/// Nor one whose decoded pixels take more bytes than this (16 bits a channel).
const MAX_DECODED_BYTES: u64 = 192 * 1024 * 1024;

/// Held while a picture is decoded, so that only one is in memory at full size.
static TURN: Mutex<()> = Mutex::new(());

/// `None` inside: the data is not a picture this can show.
type Slot = OnceLock<Option<TextureHandle>>;

/// Where a picture stands.
#[non_exhaustive]
pub enum Shown<'a> {
    /// Not decoded yet.
    Decoding,
    /// Ready to draw.
    Ready(&'a TextureHandle),
    /// Broken, of another format, or too large.
    Broken,
}

impl fmt::Debug for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Decoding => "Decoding",
            Self::Ready(_) => "Ready",
            Self::Broken => "Broken",
        })
    }
}

/// The texture of one image, shared by its clones.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Picture(Option<Arc<Slot>>);

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture").finish_non_exhaustive()
    }
}

impl Picture {
    /// What there is to draw of `data_url`. The first call starts decoding it on another thread,
    /// which asks `ctx` for a repaint when it is done.
    pub fn show(&mut self, ctx: &Context, data_url: &Arc<str>) -> Shown<'_> {
        let slot = self.0.get_or_insert_with(|| {
            let slot = Arc::default();
            start(ctx.clone(), Arc::clone(data_url), Arc::downgrade(&slot));
            slot
        });
        match slot.get() {
            None => Shown::Decoding,
            Some(None) => Shown::Broken,
            Some(Some(texture)) => Shown::Ready(texture),
        }
    }
}

/// The decoding of one picture. However it ends, also in a panic of a decoder, a slot it did not fill
/// reads broken and the window is drawn again.
struct Job {
    ctx: Context,
    slot: Weak<Slot>,
}

impl Drop for Job {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.upgrade() {
            // Already set when the decode succeeded.
            _ = slot.set(None);
            self.ctx.request_repaint();
        }
    }
}

fn start(ctx: Context, data_url: Arc<str>, slot: Weak<Slot>) {
    std::thread::spawn(move || {
        let job = Job { ctx, slot };
        // The lock guards no data, so a decode that panicked leaves nothing half done.
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        // The conversation may be gone by now.
        if job.slot.strong_count() == 0 {
            return;
        }
        if let Some(pixels) = pixels(&data_url)
            && let Some(slot) = job.slot.upgrade()
        {
            let texture = job
                .ctx
                .load_texture("tool-image", pixels, TextureOptions::LINEAR);
            _ = slot.set(Some(texture));
        }
    });
}

/// The pixels of an image data URL, at most [`TEXTURE_SIDE`] on a side; `None` for data that is
/// broken, not one of the four allowed formats, or too large.
fn pixels(data_url: &str) -> Option<ColorImage> {
    let bytes = decode_base64(parse_image_data_url(data_url)?.base64)?;
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    // As for an `<img>`, the bytes say what they are, whatever the URL declares.
    if !matches!(
        reader.format()?,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_DECODED_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PIXELS
        || decoder.total_bytes() > MAX_DECODED_BYTES
    {
        return None;
    }
    let turn = decoder.orientation().ok()?;
    // The first frame of an animation.
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    if picture.width() > TEXTURE_SIDE || picture.height() > TEXTURE_SIDE {
        picture = picture.thumbnail(TEXTURE_SIDE, TEXTURE_SIDE);
    }
    picture.apply_orientation(turn);
    let rgba = picture.into_rgba8();
    let size = [rgba.width(), rgba.height()].map(|n| usize::try_from(n).unwrap_or_default());
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use base64::Engine as _;

    use super::*;

    fn url(mime: &str, bytes: &[u8]) -> Arc<str> {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("data:{mime};base64,{data}").into()
    }

    fn encoded(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::new(width, height)
            .write_to(&mut out, format)
            .expect("encodes");
        out.into_inner()
    }

    /// A whole, valid black and white PNG: small as a file, 64 million pixels once decoded.
    fn bomb() -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 8000, 8000);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        encoder
            .write_header()
            .expect("header")
            .write_image_data(&vec![0; 8000 / 8 * 8000])
            .expect("pixels");
        out
    }

    fn wait<'a>(picture: &'a mut Picture, ctx: &Context, data_url: &Arc<str>) -> Shown<'a> {
        let end = Instant::now() + Duration::from_secs(60);
        while matches!(picture.show(ctx, data_url), Shown::Decoding) {
            assert!(Instant::now() < end, "still decoding");
            std::thread::sleep(Duration::from_millis(5));
        }
        picture.show(ctx, data_url)
    }

    #[test]
    fn a_png_becomes_a_texture_off_the_calling_thread() {
        let ctx = Context::default();
        let png = url("image/png", &encoded(1440, 360, ImageFormat::Png));
        let mut picture = Picture::default();
        // While another decode has the turn, this thread gets an answer and no pixels.
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(matches!(picture.show(&ctx, &png), Shown::Decoding));
        std::thread::sleep(Duration::from_millis(50));
        assert!(matches!(picture.show(&ctx, &png), Shown::Decoding));
        drop(turn);
        let Shown::Ready(texture) = wait(&mut picture, &ctx, &png) else {
            panic!("a good PNG is shown");
        };
        assert_eq!(texture.resolution(), [720, 180]);
        let id = texture.id();
        // The texture goes with the image that holds it.
        let clone = picture.clone();
        drop(picture);
        assert!(ctx.tex_manager().read().meta(id).is_some());
        drop(clone);
        assert!(ctx.tex_manager().read().meta(id).is_none());
    }

    #[test]
    fn jpeg_gif_and_webp_decode_and_small_ones_are_not_enlarged() {
        for (mime, format) in [
            ("image/jpeg", ImageFormat::Jpeg),
            ("image/gif", ImageFormat::Gif),
            ("image/webp", ImageFormat::WebP),
        ] {
            let pixels = pixels(&url(mime, &encoded(30, 20, format))).expect("decodes");
            assert_eq!(pixels.resolution(), [30, 20], "{mime}");
        }
    }

    #[test]
    fn broken_data_and_other_formats_read_broken() {
        let whole = encoded(64, 64, ImageFormat::Png);
        let cases = [
            ("not an image", url("image/png", b"hello")),
            ("cut off", url("image/png", &whole[..whole.len() / 2])),
            ("padding inside", "data:image/png;base64,iV=BOR".into()),
            ("BMP", url("image/png", &encoded(4, 4, ImageFormat::Bmp))),
        ];
        let ctx = Context::default();
        for (what, data_url) in cases {
            let mut picture = Picture::default();
            let shown = wait(&mut picture, &ctx, &data_url);
            assert!(matches!(shown, Shown::Broken), "{what}");
        }
    }

    #[test]
    fn a_picture_that_claims_too_many_pixels_is_not_decoded() {
        let bomb = bomb();
        assert!(bomb.len() < 100_000, "{} bytes", bomb.len());
        assert!(pixels(&url("image/png", &bomb)).is_none());
    }
}
