// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Strip-wise PNG encoder for exports too large for one buffer (`png_stream.ts`).
//!
//! The caller hands rows over in strips, each strip is filtered (PNG adaptive filtering, minimum sum of
//! absolute signed residuals, PNG spec section 12.8) and written into one zlib stream, whose output is
//! cut into IDAT chunks of at most 1 MiB. Memory stays at the compressed output plus one strip. No
//! metadata chunks, ever.

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::Compression;
use flate2::write::ZlibEncoder;

use super::imaging::{PNG_SIGNATURE, ihdr_rgba8, push_chunk};
use super::{ExportError, dim, invalid};
use crate::limits::MAX_SIDE;

/// Largest IDAT payload this module emits.
pub const IDAT_MAX_BYTES: usize = 1 << 20;
/// The huge-export path is not bound by `MAX_RASTER_PIXELS`, only by this.
pub const PNG_STREAM_MAX_PIXELS: u64 = 1 << 31;
/// A single strip never exceeds this many raw bytes; the rows per strip are lowered to fit.
const MAX_STRIP_BYTES: usize = 64 << 20;
const DEFAULT_ROWS_PER_STRIP: u32 = 64;

/// How [`encode_png_tiled`] runs. The default is 64 rows a strip, no cancel, no progress.
#[derive(Default)]
pub struct PngOptions<'a> {
    /// Rows asked of `read_rows` at a time.
    pub rows_per_strip: Option<u32>,
    /// Set it to stop the encode with [`ExportError::Aborted`].
    pub cancel: Option<&'a AtomicBool>,
    /// Called after each strip with rows done and rows in total.
    pub on_progress: Option<&'a mut dyn FnMut(u32, u32)>,
}

impl std::fmt::Debug for PngOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PngOptions")
            .field("rows_per_strip", &self.rows_per_strip)
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// The five predictors (None, Sub, Up, Average, Paeth) from the left, above and above-left bytes.
fn predict(filter: u8, a: u8, b: u8, c: u8) -> u8 {
    match filter {
        0 => 0,
        1 => a,
        2 => b,
        3 => a.midpoint(b),
        _ => paeth(a, b, c),
    }
}

/// Left, above and above-left of byte `i` of `row`.
fn neighbors(row: &[u8], prev: &[u8], i: usize) -> (u8, u8, u8) {
    match i.checked_sub(4) {
        Some(left) => (row[left], prev[i], prev[left]),
        None => (0, prev[i], 0),
    }
}

/// PNG-filters the RGBA8 rows of `src` into `out`: per row one filter-type byte and the residuals of the
/// filter with the smallest sum of absolute signed residuals, ties going to the lower type. `prev` is the
/// row above the first one, all zero for the first row of the image.
pub(super) fn filter_rows(src: &[u8], row_bytes: usize, prev: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.reserve(src.len() + src.len() / row_bytes);
    let mut prev = prev;
    for row in src.chunks_exact(row_bytes) {
        let mut sums = [0_u64; 5];
        for (i, &x) in row.iter().enumerate() {
            let (a, b, c) = neighbors(row, prev, i);
            for (filter, sum) in (0..5).zip(&mut sums) {
                let residual = x.wrapping_sub(predict(filter, a, b, c));
                *sum += u64::from(residual.cast_signed().unsigned_abs());
            }
        }
        // `min_by_key` keeps the first of equal sums, which is the lower type.
        let (filter, _) = (0..5_u8)
            .zip(sums)
            .min_by_key(|&(_, sum)| sum)
            .expect("five filters");
        out.push(filter);
        out.extend(row.iter().enumerate().map(|(i, &x)| {
            let (a, b, c) = neighbors(row, prev, i);
            x.wrapping_sub(predict(filter, a, b, c))
        }));
        prev = row;
    }
}

/// Collects a deflate stream into IDAT chunks whose payload is at most [`IDAT_MAX_BYTES`].
struct IdatChunker {
    png: Vec<u8>,
    pending: Vec<u8>,
}

impl IdatChunker {
    fn emit(&mut self) {
        if !self.pending.is_empty() {
            push_chunk(&mut self.png, *b"IDAT", &[&self.pending]);
            self.pending.clear();
        }
    }
}

impl std::io::Write for IdatChunker {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = buf.len().min(IDAT_MAX_BYTES - self.pending.len());
        self.pending.extend_from_slice(&buf[..n]);
        if self.pending.len() == IDAT_MAX_BYTES {
            self.emit();
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used as the argument of map_err"
)]
fn deflate_failed(e: std::io::Error) -> ExportError {
    invalid(format!("encodePngTiled: deflate failed: {e}"))
}

/// Encodes a `width` x `height` RGBA8 PNG, pulling rows in strips. `read_rows(y0, rows)` must return
/// exactly `rows * width * 4` bytes.
///
/// # Errors
/// [`ExportError::Aborted`] when `opts.cancel` is set; [`ExportError::Invalid`] for a side outside
/// `1..=MAX_SIDE`, more than [`PNG_STREAM_MAX_PIXELS`], zero rows a strip, or a strip of the wrong
/// length.
pub fn encode_png_tiled<R: AsRef<[u8]>>(
    width: u32,
    height: u32,
    mut read_rows: impl FnMut(u32, u32) -> R,
    mut opts: PngOptions<'_>,
) -> Result<Vec<u8>, ExportError> {
    if width < 1 || height < 1 {
        return Err(invalid(
            "encodePngTiled: width and height must be positive integers",
        ));
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(invalid(format!(
            "encodePngTiled: {width}x{height} exceeds the {MAX_SIDE} px side limit"
        )));
    }
    if u64::from(width) * u64::from(height) > PNG_STREAM_MAX_PIXELS {
        return Err(invalid("encodePngTiled: image exceeds 2^31 pixels"));
    }
    let asked = opts.rows_per_strip.unwrap_or(DEFAULT_ROWS_PER_STRIP);
    if asked < 1 {
        return Err(invalid(
            "encodePngTiled: rowsPerStrip must be a positive integer",
        ));
    }
    let row_bytes = dim(width) * 4;
    let fits = u32::try_from(MAX_STRIP_BYTES / row_bytes).unwrap_or(u32::MAX);
    let per_strip = asked.min(height).min(fits).max(1);
    let cancelled = || opts.cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    if cancelled() {
        return Err(ExportError::Aborted);
    }

    let mut png = PNG_SIGNATURE.to_vec();
    push_chunk(&mut png, *b"IHDR", &[&ihdr_rgba8(width, height)]);
    let chunker = IdatChunker {
        png,
        pending: Vec::with_capacity(IDAT_MAX_BYTES),
    };
    let mut zlib = ZlibEncoder::new(chunker, Compression::default());
    let mut prev = vec![0; row_bytes];
    let mut filtered = Vec::new();
    let mut y0 = 0;
    while y0 < height {
        if cancelled() {
            return Err(ExportError::Aborted);
        }
        let rows = per_strip.min(height - y0);
        let strip = read_rows(y0, rows);
        let strip = strip.as_ref();
        let want = dim(rows) * row_bytes;
        if strip.len() != want {
            return Err(invalid(format!(
                "encodePngTiled: readRows({y0}, {rows}) must return exactly {want} bytes"
            )));
        }
        filter_rows(strip, row_bytes, &prev, &mut filtered);
        prev.copy_from_slice(&strip[want - row_bytes..]);
        zlib.write_all(&filtered).map_err(deflate_failed)?;
        y0 += rows;
        if let Some(progress) = opts.on_progress.as_deref_mut() {
            progress(y0, height);
        }
    }
    if cancelled() {
        return Err(ExportError::Aborted);
    }
    let mut chunker = zlib.finish().map_err(deflate_failed)?;
    chunker.emit();
    push_chunk(&mut chunker.png, *b"IEND", &[]);
    Ok(chunker.png)
}
