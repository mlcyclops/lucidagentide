// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/sniff.test.ts`.
#![expect(
    clippy::unwrap_used,
    clippy::decimal_bitwise_operands,
    reason = "fixtures written as the TypeScript test writes them"
)]

use lucid_design::limits::{MAX_GIF_FRAMES, MAX_RASTER_PIXELS};
use lucid_design::sniff::{Sniff, SniffFormat, check_decode_budget, sniff_image};

fn le16(v: u16) -> [u8; 2] {
    v.to_le_bytes()
}
fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
fn be16(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}
fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The sniffer reads no CRC, so it is left zero.
fn chunk(kind: &str, data: &[u8]) -> Vec<u8> {
    let len = u32::try_from(data.len()).unwrap();
    [&be32(len)[..], kind.as_bytes(), data, &[0; 4]].concat()
}

fn ihdr(w: u32, h: u32) -> Vec<u8> {
    chunk("IHDR", &[&be32(w)[..], &be32(h), &[8, 6, 0, 0, 0]].concat())
}

fn png(w: u32, h: u32, frames: Option<u32>) -> Vec<u8> {
    let mut out = [SIGNATURE, &ihdr(w, h)].concat();
    if let Some(frames) = frames {
        out.extend(chunk("acTL", &[be32(frames), be32(0)].concat()));
    }
    out.extend(chunk("IDAT", &[0x78, 0x9C, 3, 0, 0, 0, 0, 1]));
    out.extend(chunk("IEND", &[]));
    out
}

fn jpeg() -> Vec<u8> {
    [
        &[0xFF, 0xD8, 0xFF, 0xE0][..],
        &be16(16),
        b"JFIF",
        &[0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0xFF, 0xFF, 0xC0],
        &be16(17),
        &[8],
        &be16(300),
        &be16(400),
        &[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9],
    ]
    .concat()
}

fn gif(w: u16, h: u16, frames: usize) -> Vec<u8> {
    let mut out = [
        &b"GIF89a"[..],
        &le16(w),
        &le16(h),
        &[0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x21, 0xFF, 11],
        b"NETSCAPE2.0",
        &[3, 1, 0, 0, 0],
    ]
    .concat();
    for _ in 0..frames {
        out.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0, 0x2C, 0, 0, 0, 0]);
        out.extend(le16(w.min(2)));
        out.extend(le16(h.min(2)));
        out.extend([0, 2, 2, 0x44, 0x01, 0]);
    }
    out.push(0x3B);
    out
}

fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body = chunks.concat();
    let len = u32::try_from(body.len()).unwrap();
    [&b"RIFF"[..], &le32(4 + len), b"WEBP", &body].concat()
}

fn webp_chunk(fourcc: &str, data: &[u8]) -> Vec<u8> {
    let len = u32::try_from(data.len()).unwrap();
    let pad: &[u8] = if data.len() % 2 == 1 { &[0] } else { &[] };
    [fourcc.as_bytes(), &le32(len), data, pad].concat()
}

fn vp8() -> Vec<u8> {
    let data = [
        &[0x30, 0x01, 0x00, 0x9D, 0x01, 0x2A][..],
        &le16(640 | 0x4000),
        &le16(480 | 0x8000),
        &[0, 0],
    ]
    .concat();
    riff(&[webp_chunk("VP8 ", &data)])
}

fn vp8l() -> Vec<u8> {
    let data = [&[0x2F][..], &le32(999 | (1999 << 14)), &[0, 0]].concat();
    riff(&[webp_chunk("VP8L", &data)])
}

fn vp8x() -> Vec<u8> {
    riff(&[
        webp_chunk("VP8X", &[0x02, 0, 0, 0, 0x7F, 0x07, 0, 0x37, 0x04, 0]),
        webp_chunk("ANIM", &[0; 6]),
        webp_chunk("ANMF", &[0; 16]),
        webp_chunk("ANMF", &[0; 17]),
    ])
}

fn bmp(width: i32, height: i32) -> Vec<u8> {
    [
        &b"BM"[..],
        &le32(1000),
        &le32(0),
        &le32(54),
        &le32(40),
        &width.to_le_bytes(),
        &height.to_le_bytes(),
        &le16(1),
        &le16(32),
    ]
    .concat()
}

fn psd(version: u16) -> Vec<u8> {
    [
        &b"8BPS"[..],
        &be16(version),
        &[0; 6],
        &be16(3),
        &be32(600),
        &be32(800),
        &be16(8),
        &be16(3),
    ]
    .concat()
}

fn found(format: SniffFormat, width: i64, height: i64, frames: Option<u32>) -> Sniff {
    Sniff {
        format,
        width: Some(width),
        height: Some(height),
        frames,
    }
}

#[test]
fn reads_dims_and_frames_from_minimal_headers_of_every_format() {
    use SniffFormat::{Bmp, Gif, Jpeg, Png, Psd, Webp};
    for (bytes, want) in [
        (png(320, 240, None), found(Png, 320, 240, None)),
        (png(32, 16, Some(12)), found(Png, 32, 16, Some(12))),
        (jpeg(), found(Jpeg, 400, 300, None)),
        (gif(7, 5, 3), found(Gif, 7, 5, Some(3))),
        (vp8(), found(Webp, 640, 480, None)),
        (vp8l(), found(Webp, 1000, 2000, None)),
        (vp8x(), found(Webp, 1920, 1080, Some(2))),
        (bmp(123, -45), found(Bmp, 123, 45, None)),
        (psd(1), found(Psd, 800, 600, None)),
    ] {
        assert_eq!(sniff_image(&bytes), want);
    }
}

#[test]
fn an_actl_after_the_first_idat_is_not_an_animation() {
    let p = [
        SIGNATURE,
        &ihdr(4, 4),
        &chunk("IDAT", &[0; 4]),
        &chunk("acTL", &[be32(99), be32(0)].concat()),
    ]
    .concat();
    assert_eq!(sniff_image(&p).frames, None);
}

#[test]
fn svg_after_bom_whitespace_prolog_or_comment() {
    let format = |s: &str| sniff_image(s.as_bytes()).format;
    for s in [
        "\u{FEFF} \n<?xml version=\"1.0\"?>\n<SVG xmlns=\"http://www.w3.org/2000/svg\"/>",
        "<!-- c --><svg width=\"10\"></svg>",
        "<svg/>",
    ] {
        assert_eq!(format(s), SniffFormat::Svg, "{s}");
    }
    let far = format!("<?xml version=\"1.0\"?>{}<svg/>", " ".repeat(5000));
    for s in ["<?xml version=\"1.0\"?><html></html>", &far, "hello <svg/>"] {
        assert_eq!(format(s), SniffFormat::Unknown);
    }
}

#[test]
fn an_unknown_psd_version_and_random_bytes_are_unknown() {
    for bytes in [psd(3), (1..10).collect(), Vec::new()] {
        assert_eq!(sniff_image(&bytes).format, SniffFormat::Unknown);
    }
}

#[test]
fn every_truncated_prefix_keeps_dims_exact_or_absent() {
    for s in [
        png(320, 240, Some(4)),
        jpeg(),
        gif(7, 5, 3),
        vp8(),
        vp8l(),
        vp8x(),
        bmp(123, -45),
        psd(1),
    ] {
        let full = sniff_image(&s);
        for n in 0..=s.len() {
            let r = sniff_image(&s[..n]);
            assert!(r.width.is_none() || r.width == full.width, "{n}");
            assert!(r.height.is_none() || r.height == full.height, "{n}");
            assert!(r.frames <= full.frames, "{n}");
            assert!(r.format == SniffFormat::Unknown || r.format == full.format);
        }
    }
}

#[test]
fn a_gif_frame_count_stops_one_past_the_limit() {
    let r = sniff_image(&gif(2, 2, MAX_GIF_FRAMES + 5));
    assert_eq!(r.frames, u32::try_from(MAX_GIF_FRAMES + 1).ok());
}

const BUDGET: u64 = 50_000_000;

fn verdict(bytes: &[u8], budget: u64) -> String {
    check_decode_budget(&sniff_image(bytes), budget)
        .map_or_else(|e| e.to_string(), |()| "ok".into())
}

#[test]
fn accepts_in_budget_rasters_and_svg_without_dims() {
    for bytes in [png(320, 240, None), gif(7, 5, 3), b"<svg/>".to_vec()] {
        assert_eq!(verdict(&bytes, BUDGET), "ok");
    }
}

#[test]
fn refuses_a_bomb_header_over_side_and_over_pixel_dims() {
    let side = verdict(&png(100_000, 100_000, None), MAX_RASTER_PIXELS);
    assert!(side.contains("side limit"), "{side}");
    let pixels = verdict(&png(60_000, 60_000, None), MAX_RASTER_PIXELS);
    assert!(pixels.contains("budget"), "{pixels}");
}

#[test]
fn multiplies_by_frames() {
    assert_eq!(verdict(&gif(5000, 5000, 1), BUDGET), "ok");
    let three = verdict(&gif(5000, 5000, 3), BUDGET);
    assert!(three.contains("3 frames"), "{three}");
}

#[test]
fn refuses_unknown_formats_missing_dims_and_non_positive_dims() {
    let has = |bytes: &[u8], want: &str| {
        let got = verdict(bytes, BUDGET);
        assert!(got.contains(want), "{got}");
    };
    has(&[0, 1, 2], "unrecognized");
    has(&jpeg()[..10], "dimensions unavailable");
    has(&bmp(-5, 5), "invalid");
    has(&png(0, 10, None), "invalid");
}

/// The largest frame count a header can declare does not overflow the pixel count.
#[test]
fn huge_frame_counts_are_over_budget() {
    let got = verdict(&png(65_535, 65_535, Some(u32::MAX)), u64::MAX - 1);
    assert_eq!(got, "ok");
    let got = verdict(&png(65_535, 65_535, Some(u32::MAX)), BUDGET);
    assert!(got.contains("over the"), "{got}");
}
