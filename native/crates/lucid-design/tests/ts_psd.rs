// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! `psd.test.ts`: the writer parsed back by an independent reader in this file, plus the refusals.
#![expect(clippy::as_conversions, reason = "test sizes are small")]

use std::collections::BTreeMap;

use lucid_design::doc::create_doc;
use lucid_design::export::{PsdOptions, pack_bits, write_psd};
use lucid_design::types::{BlendMode, Doc, Layer, LayerData, RasterData};

// Fixtures

fn raster(width: u32, height: u32, seed: u32) -> RasterData {
    let len = width * height * 4;
    let rgba = (0..len)
        .map(|i| {
            let v = match i % 4 {
                3 if i < len / 2 => 255,
                3 => i * seed,
                _ => (i * 31 + seed * 17) >> 2,
            };
            v.to_le_bytes()[0]
        })
        .collect();
    RasterData {
        width,
        height,
        rgba,
    }
}

fn layer(id: &str, name: &str, data: LayerData) -> Layer {
    Layer {
        id: id.to_owned(),
        name: name.to_owned(),
        visible: true,
        locked: false,
        opacity: 1.0,
        blend: BlendMode::Normal,
        x: 0.0,
        y: 0.0,
        scale: 1.0,
        rotation: 0.0,
        anchor_x: 0.0,
        anchor_y: 0.0,
        mask_id: None,
        parent_id: None,
        meta: None,
        data,
    }
}

fn pixels(width: u32, height: u32) -> LayerData {
    LayerData::Raster { width, height }
}

fn make_doc(width: u32, height: u32) -> Doc {
    let mut doc = create_doc("Doc", 1, 1, None).expect("doc");
    doc.width = width;
    doc.height = height;
    let group = LayerData::Group {
        children: vec!["inner".to_owned()],
    };
    let layers = [
        layer("bg", "Background", pixels(width, height)),
        Layer {
            visible: false,
            opacity: 0.5,
            ..layer("grp", "Group", group)
        },
        Layer {
            x: 1.0,
            y: 1.0,
            parent_id: Some("grp".to_owned()),
            ..layer("inner", "Inner", pixels(2, 2))
        },
        Layer {
            x: 3.0,
            y: -2.0,
            blend: BlendMode::Multiply,
            opacity: 0.5,
            visible: false,
            ..layer("cat", "Caf\u{e9} \u{732b}", pixels(4, 3))
        },
        layer("vec", "Vector", LayerData::Vector { shapes: Vec::new() }),
    ];
    doc.layers = layers.into_iter().map(|l| (l.id.clone(), l)).collect();
    doc.order = ["bg", "grp", "cat", "vec"].map(str::to_owned).to_vec();
    doc
}

// Independent reader

fn unpack_bits(src: &[u8], expected: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let header = usize::from(src[i]);
        i += 1;
        if header < 128 {
            out.extend_from_slice(&src[i..=i + header]);
            i += header + 1;
        } else if header > 128 {
            out.extend(std::iter::repeat_n(src[i], 257 - header));
            i += 1;
        }
    }
    assert_eq!(out.len(), expected, "PackBits row length");
    out
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    psb: bool,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let out = &self.b[self.at..self.at + n];
        self.at += n;
        out
    }

    fn uint(&mut self, n: usize) -> u64 {
        self.take(n).iter().fold(0, |v, &b| v << 8 | u64::from(b))
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u16(&mut self) -> u16 {
        u16::try_from(self.uint(2)).expect("two bytes")
    }

    fn u32(&mut self) -> usize {
        usize::try_from(self.uint(4)).expect("four bytes")
    }

    fn i32(&mut self) -> i32 {
        i32::from_be_bytes(self.take(4).try_into().expect("four bytes"))
    }

    fn len(&mut self) -> usize {
        let n = if self.psb { 8 } else { 4 };
        usize::try_from(self.uint(n)).expect("length")
    }

    fn row_count(&mut self) -> usize {
        if self.psb {
            self.u32()
        } else {
            usize::from(self.u16())
        }
    }

    fn rows(&mut self, width: usize, counts: &[usize]) -> Vec<u8> {
        counts
            .iter()
            .flat_map(|&n| unpack_bits(self.take(n), width))
            .collect()
    }
}

struct Channel {
    id: i16,
    len: usize,
    plane: Vec<u8>,
}

struct Parsed {
    rect: [i32; 4],
    channels: Vec<Channel>,
    blend: Vec<u8>,
    opacity: u8,
    clipping: u8,
    flags: u8,
    pascal: Vec<u8>,
    luni: Option<String>,
}

struct Psd {
    version: u16,
    header: (u16, usize, usize, u16, u16),
    layer_count: i16,
    layers: Vec<Parsed>,
    merged: Vec<Vec<u8>>,
}

fn parse_layer(r: &mut Reader<'_>) -> Parsed {
    let rect = [(); 4].map(|()| r.i32());
    let channels = (0..r.u16())
        .map(|_| Channel {
            id: r.u16().cast_signed(),
            len: r.len(),
            plane: Vec::new(),
        })
        .collect();
    assert_eq!(r.take(4), b"8BIM", "record signature");
    let blend = r.take(4).to_vec();
    let (opacity, clipping, flags, _) = (r.u8(), r.u8(), r.u8(), r.u8());
    let extra = r.u32();
    let end = r.at + extra;
    let mask = r.u32();
    r.take(mask);
    let ranges = r.u32();
    r.take(ranges);
    let n = usize::from(r.u8());
    let pascal = r.take(n).to_vec();
    r.take((n + 1).next_multiple_of(4) - (n + 1));
    let mut luni = None;
    while r.at < end {
        assert_eq!(r.take(4), b"8BIM", "block signature");
        let key = r.take(4);
        let len = r.u32();
        let block = r.take(len);
        if key == b"luni" {
            let mut inner = Reader {
                b: block,
                at: 0,
                psb: false,
            };
            let units: Vec<u16> = (0..inner.u32()).map(|_| inner.u16()).collect();
            luni = Some(String::from_utf16(&units).expect("utf16"));
        }
    }
    assert_eq!(r.at, end, "extra data length");
    Parsed {
        rect,
        channels,
        blend,
        opacity,
        clipping,
        flags,
        pascal,
        luni,
    }
}

fn parse_psd(b: &[u8]) -> Psd {
    let mut r = Reader {
        b,
        at: 0,
        psb: false,
    };
    assert_eq!(r.take(4), b"8BPS", "file signature");
    let version = r.u16();
    r.psb = version == 2;
    assert_eq!(r.take(6), [0; 6], "reserved");
    let header = (r.u16(), r.u32(), r.u32(), r.u16(), r.u16());
    assert_eq!(r.u32(), 0, "color mode data");
    assert_eq!(r.u32(), 0, "image resources");
    let section = r.len();
    let section_end = r.at + section;
    let info = r.len();
    let info_end = r.at + info;
    let mut layer_count = 0;
    let mut layers = Vec::new();
    if info > 0 {
        layer_count = r.u16().cast_signed();
        layers = (0..layer_count.unsigned_abs())
            .map(|_| parse_layer(&mut r))
            .collect();
        for layer in &mut layers {
            let [top, left, bottom, right] = layer.rect;
            let width = usize::try_from(right - left).expect("width");
            let height = usize::try_from(bottom - top).expect("height");
            for channel in &mut layer.channels {
                let start = r.at;
                assert_eq!(r.u16(), 1, "RLE");
                let counts: Vec<usize> = (0..height).map(|_| r.row_count()).collect();
                channel.plane = r.rows(width, &counts);
                assert_eq!(r.at - start, channel.len, "channel length");
            }
        }
        assert!(
            r.at <= info_end && info.is_multiple_of(2),
            "layer info length"
        );
        r.at = info_end;
    }
    let global_mask = r.u32();
    r.take(global_mask);
    assert_eq!(r.at, section_end, "layer and mask length");
    assert_eq!(r.u16(), 1, "RLE");
    let (channels, height, width, ..) = header;
    let counts: Vec<usize> = (0..usize::from(channels) * height)
        .map(|_| r.row_count())
        .collect();
    let merged = counts.chunks(height).map(|c| r.rows(width, c)).collect();
    assert_eq!(r.at, b.len(), "trailing bytes");
    Psd {
        version,
        header,
        layer_count,
        layers,
        merged,
    }
}

fn plane_of(r: &RasterData, channel: usize) -> Vec<u8> {
    r.rgba.iter().skip(channel).step_by(4).copied().collect()
}

// Tests

const W: u32 = 10;
const H: u32 = 8;

fn rasters() -> BTreeMap<&'static str, RasterData> {
    BTreeMap::from([
        ("bg", raster(W, H, 1)),
        ("inner", raster(2, 2, 2)),
        ("cat", raster(4, 3, 3)),
    ])
}

#[expect(clippy::fn_params_excessive_bools, reason = "one bool")]
fn write(doc: &Doc, psb: bool, composite: &RasterData) -> Vec<u8> {
    let rasters = rasters();
    write_psd(doc, |id| rasters.get(id), PsdOptions { psb, composite }).expect("psd")
}

#[test]
fn header_records_names_channels_and_composite_parse_back() {
    let composite = raster(W, H, 9);
    let sources = rasters();
    for psb in [false, true] {
        let p = parse_psd(&write(&make_doc(W, H), psb, &composite));
        assert_eq!(p.version, if psb { 2 } else { 1 });
        assert_eq!(p.header, (4, H as usize, W as usize, 8, 3));
        // bg, the flattened group child, cat; the vector layer has no raster.
        assert_eq!(p.layer_count, -3);
        let [bg, inner, cat] = p.layers.as_slice() else {
            panic!("three layers");
        };
        assert_eq!(bg.rect, [0, 0, 8, 10]);
        assert_eq!(inner.rect, [1, 1, 3, 3]);
        assert_eq!(cat.rect, [-2, 3, 1, 7]);
        assert_eq!(
            (bg.blend.as_slice(), cat.blend.as_slice()),
            (&b"norm"[..], &b"mul "[..])
        );
        assert_eq!([bg.opacity, inner.opacity, cat.opacity], [255, 128, 128]);
        // A hidden group hides its child.
        assert_eq!([bg.flags & 2, inner.flags & 2, cat.flags & 2], [0, 2, 2]);
        assert_eq!(cat.clipping, 0);
        assert_eq!(bg.pascal, b"Background");
        assert_eq!(cat.pascal, b"Caf? ?");
        assert_eq!(cat.luni.as_deref(), Some("Caf\u{e9} \u{732b}"));
        assert_eq!(inner.luni.as_deref(), Some("Inner"));
        let ids: Vec<i16> = cat.channels.iter().map(|c| c.id).collect();
        assert_eq!(ids, [-1, 0, 1, 2]);
        for (channel, source) in cat.channels.iter().zip([3, 0, 1, 2]) {
            assert_eq!(channel.plane, plane_of(&sources["cat"], source));
        }
        assert_eq!(bg.channels[1].plane, plane_of(&sources["bg"], 0));
        for (c, plane) in p.merged.iter().enumerate() {
            assert_eq!(*plane, plane_of(&composite, c), "merged channel {c}");
        }
    }
}

#[test]
fn psb_uses_8_byte_section_and_channel_lengths() {
    let composite = raster(W, H, 9);
    let psd = write(&make_doc(W, H), false, &composite);
    let psb = write(&make_doc(W, H), true, &composite);
    // 4 more bytes for each of the two section lengths and the 12 channel lengths, and 2 per row count:
    // layer rows (8 + 2 + 3) x 4 and merged 4 x 8.
    let extra_row_counts = 2 * ((H + 2 + 3) * 4 + 4 * H) as usize;
    assert_eq!(psb.len() - psd.len(), 4 + 4 + 4 * 12 + extra_row_counts);
    // The high word of the u64 layer-and-mask length.
    assert_eq!(psb[34..38], [0; 4]);
}

#[test]
fn switches_to_psb_above_30000_px_even_when_not_asked() {
    let composite = raster(30_001, 1, 4);
    let bytes = write_psd(
        &make_doc(30_001, 1),
        |_| None::<RasterData>,
        PsdOptions {
            psb: false,
            composite: &composite,
        },
    )
    .expect("psb");
    let p = parse_psd(&bytes);
    assert_eq!((p.version, p.layer_count, p.header.2), (2, 0, 30_001));
}

#[test]
fn refuses_oversize_documents_and_a_composite_that_does_not_match() {
    let refused = |doc: &Doc, composite: &RasterData| {
        let opts = PsdOptions {
            psb: false,
            composite,
        };
        let none = |_: &str| None::<RasterData>;
        write_psd(doc, none, opts).unwrap_err().to_string()
    };
    assert!(refused(&make_doc(300_001, 1), &raster(300_001, 1, 1)).contains("300000"));
    assert!(refused(&make_doc(W, H), &raster(W + 1, H, 1)).contains("composite is 11x8"));
    assert!(refused(&make_doc(0, H), &raster(W, H, 1)).contains("positive"));
    assert!(refused(&make_doc(20_000, 20_000), &raster(1, 1, 1)).contains("composite"));
}

#[test]
fn refuses_a_layer_raster_that_is_malformed_oversize_or_out_of_range() {
    let composite = raster(W, H, 9);
    let run = |doc: &Doc, layer_raster: RasterData| {
        let opts = PsdOptions {
            psb: false,
            composite: &composite,
        };
        let get = |id: &str| (id == "bg").then(|| layer_raster.clone());
        write_psd(doc, get, opts).map_err(|e| e.to_string())
    };
    let short = RasterData {
        width: 2,
        height: 2,
        rgba: vec![0; 4],
    };
    let err = run(&make_doc(W, H), short).unwrap_err();
    assert!(err.contains("layer bg"), "{err}");
    let err = run(&make_doc(W, H), raster(30_001, 1, 1)).unwrap_err();
    assert!(err.contains("format limits"), "{err}");
    let mut far = make_doc(W, H);
    far.layers.get_mut("bg").expect("bg").x = 1e300;
    let err = run(&far, raster(1, 1, 1)).unwrap_err();
    assert!(err.contains("out of range"), "{err}");
    // A position that is not a number is the origin, as in TypeScript.
    far.layers.get_mut("bg").expect("bg").x = f64::NAN;
    let p = parse_psd(&run(&far, raster(1, 1, 1)).expect("psd"));
    assert_eq!(p.layers[0].rect, [0, 0, 1, 1]);
}

#[test]
fn a_group_cycle_is_walked_once() {
    let composite = raster(W, H, 9);
    let mut doc = make_doc(W, H);
    let LayerData::Group { children } = &mut doc.layers.get_mut("grp").expect("grp").data else {
        panic!("group");
    };
    children.push("grp".to_owned());
    assert_eq!(parse_psd(&write(&doc, false, &composite)).layer_count, -3);
}

#[test]
fn pack_bits_literal_and_repeat_runs() {
    let round_trip = |row: &[u8]| {
        let packed = pack_bits(row);
        assert_eq!(unpack_bits(&packed, row.len()), row);
        packed
    };
    assert_eq!(round_trip(&[]), [0_u8; 0]);
    assert_eq!(round_trip(&[7]), [0, 7]);
    assert_eq!(round_trip(&[1, 2, 3, 3, 3, 4]), [1, 1, 2, 254, 3, 0, 4]);
    assert_eq!(round_trip(&[5, 5]), [255, 5]);
    // 128-byte packet boundaries.
    assert_eq!(round_trip(&[9; 128]), [129, 9]);
    assert_eq!(round_trip(&[9; 129]), [129, 9, 0, 9]);
    assert_eq!(round_trip(&[9; 130]), [129, 9, 255, 9]);
    let distinct: Vec<u8> = (0..=128).collect();
    let p128 = round_trip(&distinct[..128]);
    assert_eq!((p128.len(), p128[0]), (129, 127));
    let p129 = round_trip(&distinct);
    assert_eq!([p129[0], p129[129], p129[130]], [127, 0, 128]);
    // Mixed rows: runs and literals of a small alphabet.
    let mut s = 12_345_u32;
    for t in 0..50 {
        let mut row = vec![0_u8; 1 + (t * 37) % 700];
        for i in 0..row.len() {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            row[i] = if (s >> 16).is_multiple_of(3) {
                i.checked_sub(1).map_or(0, |p| row[p])
            } else {
                s.to_be_bytes()[0] & 7
            };
        }
        round_trip(&row);
    }
}
