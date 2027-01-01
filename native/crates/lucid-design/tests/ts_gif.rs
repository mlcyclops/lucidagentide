// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `gif.test.ts`: the encoder proven by an independent decoder in this file, and by the `image` crate.

#![expect(clippy::as_conversions, reason = "test sizes are small")]

use image::AnimationDecoder as _;
use lucid_design::export::{
    Delays, GifDither, GifOptions, GifPaletteMode, encode_animated_gif, quantize_rgba,
};
use lucid_design::limits::MAX_GIF_FRAMES;
use lucid_design::types::RasterData;

fn raster(width: u32, height: u32, px: impl Fn(u32, u32) -> [u32; 4]) -> RasterData {
    let rgba = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| px(x, y).map(|v| v.to_le_bytes()[0]))
        .collect();
    RasterData {
        width,
        height,
        rgba,
    }
}

// Independent GIF89a decoder

fn lzw_decode(data: &[u8], min_code: u8, expected: usize) -> Vec<u8> {
    let clear = 1_usize << min_code;
    let eoi = clear + 1;
    let literals = |n: usize| (n < clear).then(|| vec![u8::try_from(n).expect("literal")]);
    let fresh: Vec<Option<Vec<u8>>> = (0..=eoi).map(literals).collect();
    let mut table = fresh.clone();
    let mut size = usize::from(min_code) + 1;
    let mut previous: Option<usize> = None;
    let mut out = Vec::new();
    let mut bit = 0;
    loop {
        assert!(
            bit + size <= data.len() * 8,
            "LZW: missing end of information"
        );
        let code = (0..size).fold(0, |c, i| {
            c | usize::from((data[(bit + i) / 8] >> ((bit + i) % 8)) & 1) << i
        });
        bit += size;
        if code == clear {
            table.clone_from(&fresh);
            size = usize::from(min_code) + 1;
            previous = None;
            continue;
        }
        if code == eoi {
            break;
        }
        let mut entry = match table.get(code) {
            Some(Some(e)) => e.clone(),
            None if code == table.len() => {
                let p = table[previous.expect("a previous code")].clone();
                let mut p = p.expect("previous entry");
                p.push(p[0]);
                p
            }
            _ => panic!("LZW: code {code} beyond table {}", table.len()),
        };
        if let Some(p) = previous
            && table.len() < 4096
        {
            let mut added = table[p].clone().expect("previous entry");
            added.push(entry[0]);
            table.push(Some(added));
            if table.len() == 1 << size && size < 12 {
                size += 1;
            }
        }
        out.append(&mut entry);
        assert!(out.len() <= expected, "LZW overrun");
        previous = Some(code);
    }
    assert_eq!(out.len(), expected, "LZW pixel count");
    out
}

struct Frame {
    canvas: Vec<u8>,
    delay_cs: u16,
    disposal: u8,
    rect: [usize; 4],
    local: bool,
    transparent: Option<u8>,
}

struct Gif {
    width: usize,
    height: usize,
    global: Option<Vec<u8>>,
    loop_count: Option<u16>,
    frames: Vec<Frame>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let out = &self.b[self.at..self.at + n];
        self.at += n;
        out
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.u8(), self.u8()])
    }

    fn sub_blocks(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let n = usize::from(self.u8());
            if n == 0 {
                return out;
            }
            out.extend_from_slice(self.take(n));
        }
    }

    fn table(&mut self, packed: u8) -> Option<Vec<u8>> {
        (packed & 0x80 != 0).then(|| self.take(3 * (2 << (packed & 7))).to_vec())
    }
}

#[expect(clippy::many_single_char_names, reason = "x, y, w, h of a frame")]
fn decode_gif(b: &[u8]) -> Gif {
    let mut r = Reader { b, at: 0 };
    assert_eq!(r.take(6), b"GIF89a", "signature");
    let (width, height) = (usize::from(r.u16()), usize::from(r.u16()));
    let packed = r.u8();
    r.take(2);
    let global = r.table(packed);
    let mut canvas = vec![0_u8; width * height * 4];
    let mut frames: Vec<Frame> = Vec::new();
    let mut loop_count = None;
    let mut control: (u8, u16, Option<u8>) = (0, 0, None);
    loop {
        match r.u8() {
            0x3b => break,
            0x21 => match r.u8() {
                0xf9 => {
                    let d = r.sub_blocks();
                    let transparent = (d[0] & 1 != 0).then_some(d[3]);
                    control = (
                        (d[0] >> 2) & 7,
                        u16::from_le_bytes([d[1], d[2]]),
                        transparent,
                    );
                }
                0xff => {
                    let n = usize::from(r.u8());
                    assert_eq!(r.take(n), b"NETSCAPE2.0", "application extension");
                    let d = r.sub_blocks();
                    loop_count = Some(u16::from_le_bytes([d[1], d[2]]));
                }
                other => panic!("unexpected extension {other:#x}"),
            },
            0x2c => {
                let [x, y, w, h] = [(); 4].map(|()| usize::from(r.u16()));
                let packed = r.u8();
                let local = r.table(packed);
                let table = local
                    .as_deref()
                    .or(global.as_deref())
                    .expect("a color table");
                let min_code = r.u8();
                let indices = lzw_decode(&r.sub_blocks(), min_code, w * h);
                if let Some(last) = frames.last()
                    && last.disposal == 2
                {
                    let [lx, ly, lw, lh] = last.rect;
                    for yy in ly..ly + lh {
                        canvas[(yy * width + lx) * 4..(yy * width + lx + lw) * 4].fill(0);
                    }
                }
                assert!(
                    x + w <= width && y + h <= height,
                    "frame outside the screen"
                );
                let (disposal, delay_cs, transparent) = control;
                for (i, &index) in indices.iter().enumerate() {
                    if Some(index) == transparent {
                        continue;
                    }
                    let color = &table[usize::from(index) * 3..][..3];
                    let at = ((y + i / w) * width + x + i % w) * 4;
                    canvas[at..at + 3].copy_from_slice(color);
                    canvas[at + 3] = 255;
                }
                frames.push(Frame {
                    canvas: canvas.clone(),
                    delay_cs,
                    disposal,
                    rect: [x, y, w, h],
                    local: local.is_some(),
                    transparent,
                });
                control = (0, 0, None);
            }
            other => panic!("unexpected block {other:#x}"),
        }
    }
    assert_eq!(r.at, b.len(), "bytes after the trailer");
    Gif {
        width,
        height,
        global,
        loop_count,
        frames,
    }
}

/// Transparent where the source alpha is below 128, the exact opaque color elsewhere.
fn assert_matches(decoded: &[u8], src: &RasterData) {
    let bad = decoded
        .as_chunks::<4>()
        .0
        .iter()
        .zip(src.rgba.as_chunks::<4>().0)
        .filter(|&(d, s)| {
            if s[3] < 128 {
                d[3] != 0
            } else {
                *d != [s[0], s[1], s[2], 255]
            }
        })
        .count();
    assert_eq!(bad, 0, "pixels differ from the source");
}

// Fixtures

fn options(delays: Delays<'_>, palette: GifPaletteMode) -> GifOptions<'_> {
    GifOptions {
        delays,
        loop_count: 0.0,
        dither: GifDither::None,
        palette,
        transparent_below: None,
    }
}

fn encode(frames: &[RasterData], opts: GifOptions<'_>) -> Gif {
    decode_gif(&encode_animated_gif(frames, opts).expect("encode"))
}

/// A static 32x32 background of 4 colors with a black 4x4 square at (sx, sy).
fn square_frame(sx: u32, sy: u32) -> RasterData {
    const PALETTE: [[u32; 4]; 4] = [
        [200, 30, 30, 255],
        [30, 200, 30, 255],
        [30, 30, 200, 255],
        [240, 240, 240, 255],
    ];
    raster(32, 32, |x, y| {
        if (sx..sx + 4).contains(&x) && (sy..sy + 4).contains(&y) {
            [0, 0, 0, 255]
        } else {
            PALETTE[(((x >> 3) + (y >> 3)) & 3) as usize]
        }
    })
}

/// A 64x64 gradient with far more than 256 colors.
fn gradient(shift: u32) -> RasterData {
    raster(64, 64, |x, y| {
        [(x * 4 + shift) & 255, y * 4, (x + y) * 2, 255]
    })
}

fn delays_cs(gif: &Gif) -> Vec<u16> {
    gif.frames.iter().map(|f| f.delay_cs).collect()
}

#[test]
fn few_colors_decode_back_exactly_with_loop_count_and_per_frame_delays() {
    let frames = [0, 1, 2].map(|k| {
        raster(10, 7, |x, y| {
            [(x * 20 + k * 7) & 255, y * 30, (x * y + k) & 255, 255]
        })
    });
    let delays = Delays::PerFrame(&[100.0, 250.0, 40.0]);
    let bytes = encode_animated_gif(
        &frames,
        GifOptions {
            loop_count: 3.0,
            ..options(delays, GifPaletteMode::Global)
        },
    )
    .expect("encode");
    let d = decode_gif(&bytes);
    assert_eq!((d.width, d.height, d.loop_count), (10, 7, Some(3)));
    assert_eq!(delays_cs(&d), [10, 25, 4]);
    for (decoded, src) in d.frames.iter().zip(&frames) {
        assert_matches(&decoded.canvas, src);
    }
    let third = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(&bytes))
        .expect("gif")
        .into_frames()
        .collect_frames()
        .expect("frames");
    assert_eq!(third.len(), 3);
    for (decoded, src) in third.iter().zip(&frames) {
        assert_matches(decoded.buffer().as_raw(), src);
    }
}

#[test]
fn loop_zero_is_forever_clamps_above_65535_and_short_delays_become_2_cs() {
    let f = [
        raster(2, 2, |_, _| [1, 2, 3, 255]),
        raster(2, 2, |_, _| [4, 5, 6, 255]),
    ];
    let forever = encode(&f, options(Delays::All(0.0), GifPaletteMode::Global));
    assert_eq!(forever.loop_count, Some(0));
    let d = encode(
        &f,
        GifOptions {
            loop_count: 1e9,
            ..options(Delays::PerFrame(&[5.0, 19.0]), GifPaletteMode::Global)
        },
    );
    assert_eq!(d.loop_count, Some(65_535));
    assert_eq!(delays_cs(&d), [2, 2]);
}

#[test]
fn frame_diffing_writes_sub_rects_for_a_moving_square() {
    let frames = [square_frame(2, 2), square_frame(4, 2), square_frame(6, 3)];
    let d = encode(&frames, options(Delays::All(50.0), GifPaletteMode::Global));
    assert_eq!(d.frames.len(), 3);
    assert_eq!(d.frames[0].rect, [0, 0, 32, 32]);
    // The square moved from x 2..6 to 4..8 on rows 2..6.
    assert_eq!(d.frames[1].rect, [2, 2, 6, 4]);
    let [_, _, w, h] = d.frames[2].rect;
    assert!(w * h < 32 * 32);
    for (decoded, src) in d.frames.iter().zip(&frames) {
        assert_matches(&decoded.canvas, src);
    }
}

#[test]
fn identical_consecutive_frames_merge_with_the_summed_delay() {
    let (a, b) = (square_frame(0, 0), square_frame(8, 8));
    let delays = Delays::PerFrame(&[100.0, 150.0, 70.0]);
    let d = encode(
        &[a.clone(), a, b.clone()],
        options(delays, GifPaletteMode::Global),
    );
    assert_eq!(delays_cs(&d), [25, 7]);
    assert_matches(&d.frames[1].canvas, &b);
}

#[test]
fn per_frame_palettes_decode_exactly_when_the_union_exceeds_256_colors() {
    // 200 distinct colors per frame, 400 across both: one global table could not be lossless.
    let a = raster(20, 10, |x, y| [(y * 20 + x) & 255, 10, 20, 255]);
    let b = raster(20, 10, |x, y| [5, (y * 20 + x) & 255, 250, 255]);
    let frames = [a, b];
    let d = encode(
        &frames,
        options(Delays::All(80.0), GifPaletteMode::PerFrame),
    );
    assert!(d.global.is_none());
    for (decoded, src) in d.frames.iter().zip(&frames) {
        assert!(decoded.local);
        assert_matches(&decoded.canvas, src);
    }
}

#[test]
fn pixels_that_are_or_turn_transparent_decode_as_transparent() {
    let frames = [
        raster(12, 8, |_, _| [220, 10, 10, 255]),
        raster(
            12,
            8,
            |x, _| if x < 6 { [0; 4] } else { [10, 220, 10, 255] },
        ),
        raster(
            12,
            8,
            |_, y| if y < 4 { [10, 10, 220, 255] } else { [0; 4] },
        ),
    ];
    for palette in [GifPaletteMode::Global, GifPaletteMode::PerFrame] {
        let d = encode(&frames, options(Delays::All(60.0), palette));
        assert_eq!(d.frames.len(), 3);
        for (decoded, src) in d.frames.iter().zip(&frames) {
            assert_matches(&decoded.canvas, src);
        }
        assert!(d.frames[1].transparent.is_some());
    }
}

#[test]
fn transparent_below_sets_the_alpha_threshold() {
    // Alpha 0, 60, 120, 180.
    let f = raster(4, 1, |x, _| [100, 100, 100, x * 60]);
    let d = encode(
        &[f],
        GifOptions {
            transparent_below: Some(100.0),
            ..options(Delays::All(10.0), GifPaletteMode::Global)
        },
    );
    let alphas: Vec<u8> = d.frames[0]
        .canvas
        .iter()
        .skip(3)
        .step_by(4)
        .copied()
        .collect();
    assert_eq!(alphas, [0, 0, 255, 255]);
}

#[test]
fn dithered_output_stays_within_the_palette_and_tracks_the_source() {
    for dither in [GifDither::Bayer4, GifDither::FloydSteinberg] {
        let frames = [gradient(0), gradient(16)];
        let d = encode(
            &frames,
            GifOptions {
                dither,
                ..options(Delays::All(100.0), GifPaletteMode::Global)
            },
        );
        assert_eq!(d.frames.len(), 2);
        let table = d.global.as_deref().expect("global table");
        let palette = table.as_chunks::<3>().0;
        for (decoded, src) in d.frames.iter().zip(&frames) {
            let mut error = 0_u32;
            for (c, s) in decoded
                .canvas
                .as_chunks::<4>()
                .0
                .iter()
                .zip(src.rgba.as_chunks::<4>().0)
            {
                assert!(
                    c[3] == 255 && palette.contains(&[c[0], c[1], c[2]]),
                    "{c:?}"
                );
                error += (0..3).map(|i| u32::from(c[i].abs_diff(s[i]))).sum::<u32>();
            }
            // Mean absolute error per channel below 24.
            assert!(error < 24 * 3 * 64 * 64, "{dither:?}: {error}");
        }
    }
}

#[test]
fn refuses_mismatched_sizes_too_many_frames_no_frames_and_bad_options() {
    let black = |_, _| [0, 0, 0, 255];
    let base = options(Delays::All(10.0), GifPaletteMode::Global);
    let refused =
        |frames: &[RasterData], opts| encode_animated_gif(frames, opts).unwrap_err().to_string();
    assert!(refused(&[raster(4, 4, black), raster(4, 5, black)], base).contains("must match"));
    let one = raster(1, 1, black);
    assert!(refused(&vec![one.clone(); MAX_GIF_FRAMES + 1], base).contains("frame limit"));
    assert!(refused(&[], base).contains("at least one"));
    let two = [one.clone(), one];
    let short = options(Delays::PerFrame(&[10.0]), GifPaletteMode::Global);
    assert!(refused(&two, short).contains("entries"));
    let endless = GifOptions {
        loop_count: f64::NAN,
        ..base
    };
    assert!(refused(&two, endless).contains("loop"));
    let threshold = GifOptions {
        transparent_below: Some(f64::INFINITY),
        ..base
    };
    assert!(refused(&two, threshold).contains("transparentBelow"));
}

#[test]
fn quantize_keeps_exact_colors_and_reserves_the_last_slot_for_transparency() {
    let px = [1, 2, 3, 255, 4, 5, 6, 255, 1, 2, 3, 255, 9, 9, 9, 0];
    let q = quantize_rgba(&[&px], 8, 128.0).expect("quantize");
    assert!(q.exact);
    assert_eq!((q.colors, q.transparent_index), (3, Some(2)));
    assert_eq!(q.palette, [1, 2, 3, 4, 5, 6, 0, 0, 0]);
    assert!(quantize_rgba(&[&px], 1, 128.0).is_err());
    assert!(quantize_rgba(&[&px], 257, 128.0).is_err());
    assert!(quantize_rgba(&[&px], 8, f64::NAN).is_err());
}

#[test]
fn quantize_over_budget_lands_two_tight_clusters_on_their_means() {
    let n = 200_u32;
    let px: Vec<u8> = (0..n)
        .flat_map(|i| {
            let base = if i < n / 2 { 20 } else { 230 };
            let d = i % 7;
            [base + d, base + d, base - d, 255].map(|v| v.to_le_bytes()[0])
        })
        .collect();
    let q = quantize_rgba(&[&px], 2, 128.0).expect("quantize");
    assert!(!q.exact);
    assert_eq!((q.colors, q.transparent_index), (2, None));
    let mut ends = [q.palette[0], q.palette[3]];
    ends.sort_unstable();
    assert!(
        ends[0].abs_diff(23) <= 1 && ends[1].abs_diff(233) <= 1,
        "{ends:?}"
    );
}

#[test]
fn quantize_never_exceeds_max_colors_and_is_deterministic() {
    let g = gradient(3).rgba;
    let a = quantize_rgba(&[&g], 16, 128.0).expect("quantize");
    assert!(a.colors <= 16);
    assert_eq!(a, quantize_rgba(&[&g], 16, 128.0).expect("quantize"));
}

#[test]
fn a_held_frame_is_borrowed_not_copied() {
    let frame = raster(3, 2, |x, y| [x, y, 9, 255]);
    let opts = options(Delays::All(10.0), GifPaletteMode::Global);
    let held = encode_animated_gif(&[&frame, &frame], opts).expect("encode");
    let owned = encode_animated_gif(&[frame.clone(), frame], opts).expect("encode");
    assert_eq!(held, owned);
}
