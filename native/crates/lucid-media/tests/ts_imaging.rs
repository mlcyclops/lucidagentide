// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ported from `harness/creator/imaging.test.ts` (without its meme layout cases).
use std::io::Read;

use flate2::read::ZlibDecoder;
use lucid_media::imaging::*;
use serde_json::{Value, json};

#[expect(clippy::many_single_char_names, reason = "a size and a color")]
fn solid(w: u32, h: u32, r: u8, g: u8, b: u8, a: u8) -> RgbaFrame {
    let pixels = usize::try_from(w * h).expect("small");
    RgbaFrame {
        width: w,
        height: h,
        rgba: [r, g, b, a].repeat(pixels),
    }
}

#[expect(clippy::many_single_char_names, reason = "a size and a color")]
fn opaque(w: u32, h: u32, r: u8, g: u8, b: u8) -> RgbaFrame {
    solid(w, h, r, g, b, 255)
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes(b[..4].try_into().expect("four bytes"))
}

fn crc(body: &[u8]) -> u32 {
    let mut c = flate2::Crc::new();
    c.update(body);
    c.sum()
}

/// An independent GIF LZW decoder, so the encoder is proven by round trip.
fn lzw_decode(blocks: &[u8], min_code_size: u8) -> Vec<u8> {
    let mut data = Vec::new();
    let mut i = 0;
    while i < blocks.len() && blocks[i] != 0 {
        let len = usize::from(blocks[i]);
        data.extend_from_slice(&blocks[i + 1..i + 1 + len]);
        i += len + 1;
    }
    let clear = 1_usize << min_code_size;
    let fresh = || {
        let mut d: Vec<Vec<u8>> = (0..clear)
            .map(|i| vec![u8::try_from(i).expect("byte")])
            .collect();
        d.extend([Vec::new(), Vec::new()]);
        d
    };
    let mut dict = fresh();
    let mut size = u32::from(min_code_size) + 1;
    let (mut out, mut bit, mut prev): (Vec<u8>, usize, Option<Vec<u8>>) = (Vec::new(), 0, None);
    while (bit >> 3) < data.len() {
        let mut code = 0_usize;
        for i in 0..size {
            let byte = data.get(bit >> 3).copied().unwrap_or(0);
            code |= usize::from((byte >> (bit & 7)) & 1) << i;
            bit += 1;
        }
        if code == clear {
            dict = fresh();
            size = u32::from(min_code_size) + 1;
            prev = None;
            continue;
        }
        if code == clear + 1 {
            break;
        }
        let entry = if dict.get(code).is_some_and(|e| !e.is_empty()) {
            dict[code].clone()
        } else if let Some(p) = &prev {
            let mut e = p.clone();
            e.push(p[0]);
            e
        } else {
            break;
        };
        out.extend_from_slice(&entry);
        if let Some(mut p) = prev {
            p.push(entry[0]);
            dict.push(p);
            if dict.len() == 1 << size && size < 12 {
                size += 1;
            }
        }
        prev = Some(entry);
    }
    out
}

/// Positions of each graphic control extension.
fn controls(gif: &[u8]) -> Vec<usize> {
    (0..gif.len() - 8)
        .filter(|&i| gif[i] == 0x21 && gif[i + 1] == 0xF9)
        .collect()
}

#[test]
fn ts_imaging_emits_the_png_signature_ihdr_idat_and_iend_with_valid_crcs() {
    let png = encode_png(&opaque(4, 3, 10, 20, 30)).expect("png");
    assert_eq!(png[..8], [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
    assert_eq!(&png[12..16], b"IHDR");
    assert!(png.windows(4).any(|w| w == b"IDAT"));
    assert!(png.ends_with(b"IEND\xae\x42\x60\x82"));
    let (mut at, mut chunks) = (8, 0);
    while at < png.len() {
        let len = usize::try_from(be32(&png[at..])).expect("length");
        assert_eq!(crc(&png[at + 4..at + 8 + len]), be32(&png[at + 8 + len..]));
        at += 12 + len;
        chunks += 1;
    }
    assert_eq!(chunks, 3);
}

#[test]
fn ts_imaging_ihdr_carries_the_real_dimensions_and_rgba8_fields() {
    let png = encode_png(&opaque(7, 5, 1, 2, 3)).expect("png");
    assert_eq!((be32(&png[16..]), be32(&png[20..])), (7, 5));
    assert_eq!((png[24], png[25]), (8, 6));
}

#[test]
fn ts_imaging_the_pixels_survive_inflating_idat() {
    let png = encode_png(&solid(2, 2, 200, 100, 50, 128)).expect("png");
    let start = 8 + 12 + 13;
    let len = usize::try_from(be32(&png[start..])).expect("length");
    let mut raw = Vec::new();
    ZlibDecoder::new(&png[start + 8..start + 8 + len])
        .read_to_end(&mut raw)
        .expect("inflate");
    assert_eq!(raw.len(), 2 * (2 * 4 + 1));
    assert_eq!(raw[0], 0);
    assert_eq!(raw[1..5], [200, 100, 50, 128]);
}

#[test]
fn ts_imaging_a_malformed_frame_is_refused() {
    let short = RgbaFrame {
        width: 2,
        height: 2,
        rgba: vec![0; 3],
    };
    assert!(encode_png(&short).expect_err("short").contains("RGBA"));
    let empty = RgbaFrame {
        width: 0,
        height: 2,
        rgba: Vec::new(),
    };
    assert!(encode_png(&empty).expect_err("empty").contains("positive"));
}

#[test]
fn ts_imaging_a_small_palette_survives_exactly() {
    let mut f = opaque(2, 2, 255, 0, 0);
    f.rgba[4..8].copy_from_slice(&[0, 255, 0, 255]);
    let q = quantize(&[f], 256, 128).expect("quantized");
    assert!(q.exact);
    assert_eq!(q.colors, 2);
    assert_eq!(q.indices[0].len(), 4);
    let at = usize::from(q.indices[0][0]) * 3;
    assert_eq!(q.palette[at..at + 3], [255, 0, 0]);
}

#[test]
fn ts_imaging_transparency_gets_its_own_reserved_slot() {
    let mut f = opaque(2, 1, 9, 9, 9);
    f.rgba[4..8].copy_from_slice(&[0, 0, 0, 0]);
    let q = quantize(&[f], 256, 128).expect("quantized");
    assert_eq!(Some(q.indices[0][1]), q.transparent_index);
}

#[test]
fn ts_imaging_more_than_256_colors_folds_deterministically() {
    let rgba = (0..1600_u32)
        .flat_map(|p| {
            let byte = |n: u32| u8::try_from(n).expect("byte");
            [
                byte(p % 251),
                byte((p * 7) % 253),
                byte((p * 13) % 249),
                255,
            ]
        })
        .collect();
    let frames = [RgbaFrame {
        width: 40,
        height: 40,
        rgba,
    }];
    let first = quantize(&frames, 256, 128).expect("first");
    let second = quantize(&frames, 256, 128).expect("second");
    assert!(!first.exact);
    assert!(first.colors <= 256);
    assert_eq!(first, second);
    assert!(
        first.indices[0]
            .iter()
            .all(|&i| usize::from(i) < first.colors)
    );
}

#[test]
fn ts_imaging_frames_share_one_global_palette() {
    let q = quantize(
        &[opaque(2, 2, 255, 0, 0), opaque(2, 2, 0, 0, 255)],
        256,
        128,
    )
    .expect("quantized");
    assert_eq!(q.colors, 2);
    assert_eq!(q.indices.len(), 2);
    assert_ne!(q.indices[0][0], q.indices[1][0]);
}

#[test]
fn ts_imaging_lzw_round_trips() {
    let indices = [0, 0, 1, 1, 2, 2, 2, 0, 1, 2, 3, 3, 3, 3, 1, 0];
    assert_eq!(lzw_decode(&lzw_encode(&indices, 2), 2), indices);
}

#[test]
fn ts_imaging_lzw_round_trips_a_long_run_that_forces_code_size_growth() {
    let indices: Vec<u8> = (0..4096_u32)
        .map(|i| u8::try_from((i * 5) % 16).expect("nibble"))
        .collect();
    assert_eq!(lzw_decode(&lzw_encode(&indices, 4), 4), indices);
}

#[test]
fn ts_imaging_a_two_frame_animation_has_header_loop_frames_and_trailer() {
    let frames = [opaque(4, 4, 255, 0, 0), opaque(4, 4, 0, 0, 255)];
    let gif = encode_gif(
        &frames,
        &GifOptions {
            delay: GifDelay::All(120.0),
            ..GifOptions::default()
        },
    )
    .expect("gif");
    assert!(gif.starts_with(b"GIF89a"));
    assert!(gif.windows(11).any(|w| w == b"NETSCAPE2.0"));
    assert_eq!(gif.last(), Some(&0x3B));
    assert!(gif.split(|&b| b == 0x2C).count() > 2);
    assert_eq!(u16::from_le_bytes([gif[6], gif[7]]), 4);
}

#[test]
fn ts_imaging_the_delay_is_written_in_gif_ticks_per_frame() {
    let frames = [opaque(2, 2, 1, 2, 3), opaque(2, 2, 4, 5, 6)];
    let options = GifOptions {
        delay: GifDelay::PerFrame(vec![250.0, 40.0]),
        ..GifOptions::default()
    };
    let gif = encode_gif(&frames, &options).expect("gif");
    let ticks: Vec<u16> = controls(&gif)
        .into_iter()
        .map(|i| u16::from_le_bytes([gif[i + 4], gif[i + 5]]))
        .collect();
    assert_eq!(ticks, [25, 4]);
}

#[test]
fn ts_imaging_a_transparent_pixel_sets_the_transparency_flag() {
    let mut f = opaque(2, 1, 200, 0, 0);
    f.rgba[4..8].copy_from_slice(&[0, 0, 0, 0]);
    let gif = encode_gif(&[f], &GifOptions::default()).expect("gif");
    assert_eq!(gif[controls(&gif)[0] + 3] & 1, 1);
}

#[test]
fn ts_imaging_mismatched_frame_sizes_and_empty_input_are_refused() {
    let frames = [opaque(2, 2, 0, 0, 0), opaque(3, 2, 0, 0, 0)];
    let options = GifOptions::default();
    assert!(
        encode_gif(&frames, &options)
            .expect_err("sizes")
            .contains("share one size")
    );
    assert!(
        encode_gif(&[], &options)
            .expect_err("empty")
            .contains("at least one frame")
    );
}

#[test]
fn ts_imaging_encoding_is_byte_deterministic() {
    let frames = [opaque(6, 6, 12, 34, 56), opaque(6, 6, 200, 10, 10)];
    let options = GifOptions {
        delay: GifDelay::All(80.0),
        ..GifOptions::default()
    };
    assert_eq!(encode_gif(&frames, &options), encode_gif(&frames, &options));
}

#[test]
fn ts_imaging_layout_packs_near_square_and_honors_a_column_count() {
    let auto = sprite_sheet_layout(9, 32, 32, None).expect("auto");
    assert_eq!(
        (auto.columns, auto.rows, auto.width, auto.height),
        (3, 3, 96, 96)
    );
    let strip = sprite_sheet_layout(8, 16, 24, Some(8.0)).expect("strip");
    assert_eq!(
        (strip.columns, strip.rows, strip.width, strip.height),
        (8, 1, 128, 24)
    );
    let wrapped = sprite_sheet_layout(7, 10, 10, Some(4.0)).expect("wrapped");
    assert_eq!((wrapped.columns, wrapped.rows), (4, 2));
    assert_eq!(
        wrapped.cells[4],
        SheetCell {
            index: 4,
            x: 0,
            y: 10
        }
    );
}

#[test]
fn ts_imaging_frames_land_in_their_cells_and_empty_cells_stay_transparent() {
    let frames = [
        opaque(2, 2, 255, 0, 0),
        opaque(2, 2, 0, 255, 0),
        opaque(2, 2, 0, 0, 255),
    ];
    let (frame, layout) = compose_sprite_sheet(&frames, Some(2.0)).expect("sheet");
    assert_eq!(
        (layout.columns, layout.rows, frame.width, frame.height),
        (2, 2, 4, 4)
    );
    let at = |x: usize, y: usize| &frame.rgba[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
    assert_eq!(at(0, 0), [255, 0, 0, 255]);
    assert_eq!(at(2, 0), [0, 255, 0, 255]);
    assert_eq!(at(0, 2), [0, 0, 255, 255]);
    assert_eq!(at(3, 3), [0, 0, 0, 0]);
}

#[test]
fn ts_imaging_the_css_steps_through_every_cell_and_the_manifest_describes_each_rect() {
    let frames = [opaque(4, 4, 1, 1, 1), opaque(4, 4, 2, 2, 2)];
    let (_, layout) = compose_sprite_sheet(&frames, Some(2.0)).expect("sheet");
    let css = sprite_css("run cycle", &layout, 400.0);
    for part in [
        ".run-cycle {",
        "steps(1) infinite",
        "background-position: -4px -0px",
        "image-rendering: pixelated",
    ] {
        assert!(css.contains(part), "{css}");
    }
    let manifest: Value =
        serde_json::from_str(&sheet_manifest("run", &layout, 400.0)).expect("json");
    assert_eq!(
        manifest,
        json!({"name": "run", "image": "run.png", "frameWidth": 4, "frameHeight": 4, "columns": 2, "rows": 1,
            "count": 2, "frameDurationMs": 200,
            "frames": [{"index": 0, "x": 0, "y": 0, "w": 4, "h": 4}, {"index": 1, "x": 4, "y": 0, "w": 4, "h": 4}]})
    );
}

#[test]
fn ts_imaging_mismatched_sheet_frames_are_refused() {
    let frames = [opaque(2, 2, 0, 0, 0), opaque(2, 3, 0, 0, 0)];
    assert!(
        compose_sprite_sheet(&frames, None)
            .expect_err("sizes")
            .contains("share one size")
    );
}
