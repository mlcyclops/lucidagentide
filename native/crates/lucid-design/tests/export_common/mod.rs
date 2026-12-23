// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! A PNG reader independent of the encoders under test: its own CRC and unfilter.
#![expect(clippy::as_conversions, reason = "test sizes are small")]

use std::io::Read as _;

/// One chunk: type and data.
pub(crate) struct Chunk {
    pub(crate) kind: String,
    pub(crate) data: Vec<u8>,
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |c, &b| {
        (0..8).fold(c ^ u32::from(b), |c, _| {
            (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg())
        })
    })
}

pub(crate) fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().expect("four bytes"))
}

/// Walks every chunk after the signature, verifying each CRC and that nothing trails.
pub(crate) fn chunks(png: &[u8]) -> Vec<Chunk> {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "signature");
    let mut out = Vec::new();
    let mut at = 8;
    while at < png.len() {
        let len = be32(png, at) as usize;
        let body = &png[at + 4..at + 8 + len];
        assert_eq!(be32(png, at + 8 + len), crc32(body), "chunk CRC at {at}");
        out.push(Chunk {
            kind: String::from_utf8(body[..4].to_vec()).expect("ascii type"),
            data: body[4..].to_vec(),
        });
        at += 12 + len;
    }
    assert_eq!(at, png.len(), "trailing bytes");
    out
}

pub(crate) fn kinds(chunks: &[Chunk]) -> Vec<&str> {
    chunks.iter().map(|c| c.kind.as_str()).collect()
}

pub(crate) fn inflate(z: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(z)
        .read_to_end(&mut out)
        .expect("zlib stream");
    out
}

/// The inflated data of every IDAT.
pub(crate) fn idat(chunks: &[Chunk]) -> Vec<u8> {
    let z: Vec<u8> = chunks
        .iter()
        .filter(|c| c.kind == "IDAT")
        .flat_map(|c| c.data.iter().copied())
        .collect();
    inflate(&z)
}

/// PNG unfilter for 8-bit RGBA.
#[expect(clippy::many_single_char_names, reason = "the PNG spec names")]
pub(crate) fn unfilter(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let rb = w * 4;
    assert_eq!(data.len(), (rb + 1) * h, "filtered length");
    let mut out = vec![0_u8; rb * h];
    for y in 0..h {
        let ft = data[y * (rb + 1)];
        for i in 0..rb {
            let x = data[y * (rb + 1) + 1 + i];
            let at = |dy: usize, di: usize| {
                if y < dy || i < di {
                    0
                } else {
                    i32::from(out[(y - dy) * rb + i - di])
                }
            };
            let (a, b, c) = (at(0, 4), at(1, 0), at(1, 4));
            let pred = match ft {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) >> 1,
                4 => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                other => panic!("bad filter type {other}"),
            };
            out[y * rb + i] = x.wrapping_add(u8::try_from(pred).expect("predictor byte"));
        }
    }
    out
}

/// Seeded xorshift bytes.
pub(crate) fn noise(len: usize, mut s: u32) -> Vec<u8> {
    (0..len)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s.to_le_bytes()[0]
        })
        .collect()
}
