// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `apng.test.ts`, plus the `image` crate as a second reader.
#![expect(clippy::as_conversions, reason = "test sizes are small")]

mod export_common;

use export_common::{Chunk, be32, chunks, idat, inflate, kinds, noise, unfilter};
use image::AnimationDecoder as _;
use lucid_design::export::{Delays, encode_apng, encode_png};
use lucid_design::limits::MAX_FRAMES;
use lucid_design::types::RasterData;

/// A mix of noise and repeats, so every filter type gets used.
fn raster(width: u32, height: u32, seed: u32) -> RasterData {
    let mut rgba = noise((width * height * 4) as usize, seed);
    rgba.iter_mut().step_by(7).for_each(|v| *v = 255);
    RasterData {
        width,
        height,
        rgba,
    }
}

fn of_kind<'a>(cs: &'a [Chunk], kinds: &[&str]) -> Vec<&'a [u8]> {
    cs.iter()
        .filter(|c| kinds.contains(&c.kind.as_str()))
        .map(|c| c.data.as_slice())
        .collect()
}

fn u16_at(d: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([d[at], d[at + 1]])
}

#[test]
fn chunk_order_sequence_numbers_control_fields_and_pixels() {
    let frames = [raster(9, 6, 1), raster(9, 6, 2), raster(9, 6, 3)];
    let png =
        encode_apng(&frames, Delays::PerFrame(&[100.0, 33.0, 70_000.0]), 2.0).expect("encode");
    let cs = chunks(&png);
    assert_eq!(
        kinds(&cs),
        [
            "IHDR", "acTL", "fcTL", "IDAT", "fcTL", "fdAT", "fcTL", "fdAT", "IEND"
        ]
    );
    let ihdr = &cs[0].data;
    assert_eq!(
        (be32(ihdr, 0), be32(ihdr, 4), ihdr[8], ihdr[9], ihdr[12]),
        (9, 6, 8, 6, 0)
    );
    assert_eq!((be32(&cs[1].data, 0), be32(&cs[1].data, 4)), (3, 2));

    let seqs: Vec<u32> = of_kind(&cs, &["fcTL", "fdAT"])
        .iter()
        .map(|d| be32(d, 0))
        .collect();
    assert_eq!(seqs, [0, 1, 2, 3, 4]);

    let fctls = of_kind(&cs, &["fcTL"]);
    for f in &fctls {
        assert_eq!(f.len(), 26);
        let fields = [be32(f, 4), be32(f, 8), be32(f, 12), be32(f, 16)];
        assert_eq!((fields, f[24], f[25]), ([9, 6, 0, 0], 0, 0));
    }
    let delays: Vec<(u16, u16)> = fctls
        .iter()
        .map(|f| (u16_at(f, 20), u16_at(f, 22)))
        .collect();
    // Over 65535 ms falls back to centiseconds.
    assert_eq!(delays, [(100, 1000), (33, 1000), (7000, 100)]);

    assert_eq!(unfilter(&inflate(&cs[3].data), 9, 6), frames[0].rgba);
    assert_eq!(unfilter(&inflate(&cs[5].data[4..]), 9, 6), frames[1].rgba);
    assert_eq!(unfilter(&inflate(&cs[7].data[4..]), 9, 6), frames[2].rgba);

    let decoded = image::codecs::png::PngDecoder::new(std::io::Cursor::new(&png))
        .expect("png")
        .apng()
        .expect("apng")
        .into_frames()
        .collect_frames()
        .expect("frames");
    let pixels: Vec<&[u8]> = decoded
        .iter()
        .map(|f| f.buffer().as_raw().as_slice())
        .collect();
    assert_eq!(
        pixels,
        frames.iter().map(|f| f.rgba.as_slice()).collect::<Vec<_>>()
    );
}

#[test]
fn a_single_frame_is_still_a_valid_apng() {
    let png = encode_apng(&[raster(3, 2, 9)], Delays::All(40.0), 0.0).expect("encode");
    let cs = chunks(&png);
    assert_eq!(kinds(&cs), ["IHDR", "acTL", "fcTL", "IDAT", "IEND"]);
    assert_eq!((be32(&cs[1].data, 0), be32(&cs[1].data, 4)), (1, 0));
}

#[test]
fn refuses_mismatched_sizes_too_many_frames_and_bad_delays() {
    let refused = |frames: &[RasterData], delays, loop_count| {
        encode_apng(frames, delays, loop_count)
            .unwrap_err()
            .to_string()
    };
    let mixed = [raster(2, 2, 1), raster(3, 2, 1)];
    assert!(refused(&mixed, Delays::All(10.0), 0.0).contains("must match"));
    let one = raster(1, 1, 1);
    let many = vec![one.clone(); MAX_FRAMES + 1];
    assert!(refused(&many, Delays::All(10.0), 0.0).contains("frame limit"));
    let single = std::slice::from_ref(&one);
    assert!(refused(single, Delays::All(-1.0), 0.0).contains("delayMs"));
    assert!(refused(single, Delays::All(f64::NAN), 0.0).contains("delayMs"));
    assert!(refused(single, Delays::All(10.0), f64::INFINITY).contains("loop"));
    let two = [one.clone(), one.clone()];
    assert!(refused(&two, Delays::PerFrame(&[10.0]), 0.0).contains("entries"));
    assert!(refused(&[], Delays::All(10.0), 0.0).contains("at least one frame"));
    let short = RasterData {
        rgba: vec![0; 3],
        ..one
    };
    assert!(refused(std::slice::from_ref(&short), Delays::All(10.0), 0.0).contains("got 3"));
    assert!(encode_png(&short).is_err(), "malformed raster");
}

#[test]
fn a_single_png_inflates_back_to_the_pixels() {
    let f = raster(17, 11, 5);
    let cs = chunks(&encode_png(&f).expect("encode"));
    let names = kinds(&cs);
    assert_eq!((names[0], names[names.len() - 1]), ("IHDR", "IEND"));
    assert!(
        names.iter().all(|k| matches!(*k, "IHDR" | "IDAT" | "IEND")),
        "{names:?}"
    );
    assert_eq!(unfilter(&idat(&cs), 17, 11), f.rgba);
}

#[test]
fn a_held_frame_is_borrowed_not_copied() {
    let frame = raster(3, 2, 4);
    let held = encode_apng(&[&frame, &frame], Delays::All(10.0), 0.0).expect("encode");
    let owned = encode_apng(&[frame.clone(), frame], Delays::All(10.0), 0.0).expect("encode");
    assert_eq!(held, owned);
}
