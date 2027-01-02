// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Archives for the tests of the unzip port.

#![allow(
    unreachable_pub,
    clippy::allow_attributes,
    clippy::unwrap_used,
    reason = "a helper module of two test programs"
)]

use std::io::Write as _;

use flate2::Compression;
use flate2::write::DeflateEncoder;

/// A zip of `(name, content, method)`: 8 deflates, every other method keeps the bytes. Readers here ignore CRCs,
/// so they are 0.
pub fn zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
    let (mut locals, mut central) = (Vec::new(), Vec::new());
    for &(name, content, method) in entries {
        let body = if method == 8 {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(content).unwrap();
            encoder.finish().unwrap()
        } else {
            content.to_vec()
        };
        let offset = u32::try_from(locals.len()).unwrap();
        let packed = u32::try_from(body.len()).unwrap().to_le_bytes();
        let size = u32::try_from(content.len()).unwrap().to_le_bytes();
        let name_len = u16::try_from(name.len()).unwrap().to_le_bytes();

        let mut local = [0; 30];
        local[..4].copy_from_slice(&0x0403_4b50_u32.to_le_bytes());
        local[26..28].copy_from_slice(&name_len);
        locals.extend_from_slice(&local);
        locals.extend_from_slice(name.as_bytes());
        locals.extend_from_slice(&body);

        let mut record = [0; 46];
        record[..4].copy_from_slice(&0x0201_4b50_u32.to_le_bytes());
        record[10..12].copy_from_slice(&method.to_le_bytes());
        record[20..24].copy_from_slice(&packed);
        record[24..28].copy_from_slice(&size);
        record[28..30].copy_from_slice(&name_len);
        record[42..46].copy_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(&record);
        central.extend_from_slice(name.as_bytes());
    }
    let count = u16::try_from(entries.len()).unwrap().to_le_bytes();
    let mut end = [0; 22];
    end[..4].copy_from_slice(&0x0605_4b50_u32.to_le_bytes());
    end[8..10].copy_from_slice(&count);
    end[10..12].copy_from_slice(&count);
    end[12..16].copy_from_slice(&u32::try_from(central.len()).unwrap().to_le_bytes());
    end[16..20].copy_from_slice(&u32::try_from(locals.len()).unwrap().to_le_bytes());
    [locals.as_slice(), central.as_slice(), end.as_slice()].concat()
}
