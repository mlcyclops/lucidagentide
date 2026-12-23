// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `png_stream.test.ts`, plus the option refusals.
#![expect(clippy::as_conversions, reason = "test sizes are small")]

mod export_common;

use std::sync::atomic::{AtomicBool, Ordering};

use export_common::{be32, chunks, idat, kinds, noise, unfilter};
use lucid_design::export::{ExportError, IDAT_MAX_BYTES, PngOptions, encode_png_tiled};

fn rows_of<'a>(src: &'a [u8], w: u32) -> impl FnMut(u32, u32) -> &'a [u8] {
    let rb = w as usize * 4;
    move |y0, rows| &src[y0 as usize * rb..(y0 + rows) as usize * rb]
}

fn options(rows_per_strip: u32) -> PngOptions<'static> {
    PngOptions {
        rows_per_strip: Some(rows_per_strip),
        ..PngOptions::default()
    }
}

/// IHDR size and the unfiltered pixels.
fn decode(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let cs = chunks(png);
    let (w, h) = (be32(&cs[0].data, 0), be32(&cs[0].data, 4));
    (w, h, unfilter(&idat(&cs), w as usize, h as usize))
}

#[test]
fn a_gradient_in_strips_of_7_rows_round_trips_exactly() {
    let (w, h) = (300_u32, 200_u32);
    let src: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .flat_map(|(x, y)| [x, y, x * y, 255 - x % 50].map(|v| v.to_le_bytes()[0]))
        .collect();
    let mut calls = Vec::new();
    let mut progress = Vec::new();
    let mut report = |done, total| {
        assert_eq!(total, h);
        progress.push(done);
    };
    let mut rows = rows_of(&src, w);
    let png = encode_png_tiled(
        w,
        h,
        |y0, n| {
            calls.push((y0, n));
            rows(y0, n)
        },
        PngOptions {
            rows_per_strip: Some(7),
            on_progress: Some(&mut report),
            ..PngOptions::default()
        },
    )
    .expect("encode");
    assert_eq!(decode(&png), (w, h, src.clone()));
    let cs = chunks(&png);
    let names = kinds(&cs);
    assert_eq!((names[0], names[names.len() - 1]), ("IHDR", "IEND"));
    assert!(
        names.iter().all(|k| matches!(*k, "IHDR" | "IDAT" | "IEND")),
        "{names:?}"
    );
    assert_eq!(calls.len(), 200_usize.div_ceil(7));
    assert_eq!(calls.last(), Some(&(196, 4)));
    assert_eq!(progress.last(), Some(&h));

    let decoded = image::load_from_memory(&png)
        .expect("image crate")
        .to_rgba8();
    assert_eq!(decoded.into_raw(), src);
}

#[test]
fn incompressible_data_is_split_into_idat_chunks_of_at_most_1_mib() {
    let (w, h) = (640_u32, 480_u32);
    let src = noise(640 * 480 * 4, 0x9E37_79B9);
    let png = encode_png_tiled(w, h, rows_of(&src, w), options(33)).expect("encode");
    let cs = chunks(&png);
    let sizes: Vec<usize> = cs
        .iter()
        .filter(|c| c.kind == "IDAT")
        .map(|c| c.data.len())
        .collect();
    assert!(sizes.len() >= 2, "{sizes:?}");
    assert!(sizes.iter().all(|&n| n <= IDAT_MAX_BYTES), "{sizes:?}");
    assert_eq!(decode(&png).2, src);
}

/// The TypeScript reuses one buffer; here each strip is owned, so what can go wrong is the row carried
/// from one strip to the next.
#[test]
fn owned_strips_carry_the_previous_row_across() {
    let (w, h) = (5_u32, 9_u32);
    let src: Vec<u8> = (0..5 * 9 * 4_u32)
        .map(|i| (i * 37).to_le_bytes()[0])
        .collect();
    let mut rows = rows_of(&src, w);
    let png = encode_png_tiled(w, h, |y0, n| rows(y0, n).to_vec(), options(2)).expect("encode");
    assert_eq!(decode(&png).2, src);
}

#[test]
fn a_strip_of_the_wrong_length_is_refused() {
    let err = encode_png_tiled(4, 4, |_, _| [0_u8; 3], PngOptions::default()).unwrap_err();
    assert!(err.to_string().contains("exactly 64 bytes"), "{err}");
}

#[test]
fn a_set_cancel_flag_aborts_before_or_during_encoding() {
    let flag = AtomicBool::new(true);
    let pre = encode_png_tiled(
        4,
        4,
        |_, _| [0_u8; 64],
        PngOptions {
            cancel: Some(&flag),
            ..PngOptions::default()
        },
    );
    assert_eq!(pre, Err(ExportError::Aborted));

    let mid = AtomicBool::new(false);
    let src = vec![0_u8; 8 * 8 * 4];
    let mut stop_at_4 = |done, _| {
        if done == 4 {
            mid.store(true, Ordering::Relaxed);
        }
    };
    let during = encode_png_tiled(
        8,
        8,
        rows_of(&src, 8),
        PngOptions {
            rows_per_strip: Some(2),
            cancel: Some(&mid),
            on_progress: Some(&mut stop_at_4),
        },
    );
    assert_eq!(during, Err(ExportError::Aborted));
}

#[test]
fn refuses_sides_outside_1_to_65535_and_zero_rows_a_strip() {
    let none = |_: u32, _: u32| Vec::<u8>::new();
    assert!(encode_png_tiled(0, 4, none, PngOptions::default()).is_err());
    assert!(encode_png_tiled(4, 0, none, PngOptions::default()).is_err());
    let wide = encode_png_tiled(65_536, 1, none, PngOptions::default()).unwrap_err();
    assert!(wide.to_string().contains("side limit"), "{wide}");
    let huge = encode_png_tiled(65_535, 65_535, none, PngOptions::default()).unwrap_err();
    assert!(huge.to_string().contains("2^31"), "{huge}");
    assert!(encode_png_tiled(4, 4, none, options(0)).is_err());
}
