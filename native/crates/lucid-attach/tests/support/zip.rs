// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `zipEntries` writer of `harness/kb/zip.ts`, for building packages in tests.

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use std::io::Write as _;

fn le16(out: &mut Vec<u8>, v: usize) {
    out.extend(u16::try_from(v).expect("u16").to_le_bytes());
}

fn le32(out: &mut Vec<u8>, v: usize) {
    out.extend(u32::try_from(v).expect("u32").to_le_bytes());
}

/// A ZIP of flat entries, each deflated unless that grows it, then stored.
pub(crate) fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let mut crc = Crc::new();
        crc.update(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).expect("deflate");
        let deflated = enc.finish().expect("deflate");
        let store = deflated.len() >= data.len();
        let method = if store { 0 } else { 8 };
        let body: &[u8] = if store { data } else { &deflated };
        // version, flags, method, time, date, crc, sizes, name length: shared by both headers
        let mut common = Vec::new();
        for v in [20, 0, method, 0, 0x21] {
            le16(&mut common, v);
        }
        common.extend(crc.sum().to_le_bytes());
        le32(&mut common, body.len());
        le32(&mut common, data.len());
        le16(&mut common, name.len());
        let offset = out.len();
        le32(&mut out, 0x0403_4b50);
        out.extend(&common);
        le16(&mut out, 0);
        out.extend(name.as_bytes());
        out.extend(body);
        le32(&mut central, 0x0201_4b50);
        le16(&mut central, 20);
        central.extend(&common);
        // extra len, comment len, disk, internal attrs
        central.extend([0; 8]);
        le32(&mut central, 0); // external attrs
        le32(&mut central, offset);
        central.extend(name.as_bytes());
    }
    let offset = out.len();
    let size = central.len();
    out.extend(central);
    le32(&mut out, 0x0605_4b50);
    le32(&mut out, 0);
    le16(&mut out, entries.len());
    le16(&mut out, entries.len());
    le32(&mut out, size);
    le32(&mut out, offset);
    le16(&mut out, 0);
    out
}

/// [`zip`] for text parts.
pub(crate) fn pkg(files: &[(&str, &str)]) -> Vec<u8> {
    let entries: Vec<(&str, &[u8])> = files.iter().map(|&(n, v)| (n, v.as_bytes())).collect();
    zip(&entries)
}

/// Offset of the first central directory header.
pub(crate) fn first_central(zip: &[u8]) -> usize {
    zip.windows(4)
        .position(|w| w == [0x50, 0x4b, 0x01, 0x02])
        .expect("central header")
}
