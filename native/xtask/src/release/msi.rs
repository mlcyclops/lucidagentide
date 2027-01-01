// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What `release-check` reads out of an MSI: a value of its `Property` table, and its signature. An MSI is a
//! compound file: streams in sectors that a table chains, the short ones in small sectors inside a stream of
//! their own. A signature is a few kilobytes, so it may lie in either.

/// A sector number from here on ends a chain.
const END: u32 = 0xffff_fffa;
/// The size of a small sector.
const SMALL: usize = 64;

pub(super) struct Msi<'a> {
    file: &'a [u8],
    sector: usize,
    table: Vec<u32>,
    small_table: Vec<u32>,
    small: Vec<u8>,
    /// A stream shorter than this lies in `small`.
    cutoff: usize,
    /// The name in the directory, the first sector, the size.
    streams: Vec<(Vec<u16>, u32, usize)>,
}

fn word(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn long(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn longs(bytes: &[u8]) -> impl Iterator<Item = u32> {
    let (fours, _) = bytes.as_chunks::<4>();
    fours.iter().map(|four| u32::from_le_bytes(*four))
}

/// The pieces of one chain of `table`, joined.
fn chain<'a>(
    table: &[u32],
    mut at: u32,
    piece: impl Fn(usize) -> Option<&'a [u8]>,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for _ in 0..=table.len() {
        if at >= END {
            return Some(out);
        }
        let index = usize::try_from(at).ok()?;
        out.extend_from_slice(piece(index)?);
        at = *table.get(index)?;
    }
    None // a ring
}

/// The name a table has in the directory: two of 64 characters in one unit.
fn table_name(name: &str) -> Vec<u16> {
    let value = |c: u8| match c {
        b'0'..=b'9' => u16::from(c - b'0'),
        b'A'..=b'Z' => u16::from(c - b'A') + 10,
        b'a'..=b'z' => u16::from(c - b'a') + 36,
        b'.' => 62,
        _ => 63,
    };
    let pairs = name.as_bytes().chunks(2).map(|two| match *two {
        [a, b] => 0x3800 + value(a) + 64 * value(b),
        _ => 0x4800 + value(two[0]),
    });
    std::iter::once(0x4840).chain(pairs).collect()
}

impl<'a> Msi<'a> {
    pub(super) fn open(file: &'a [u8]) -> Option<Self> {
        if !file.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
            return None;
        }
        let sector = match word(file, 30)? {
            9 => 512,
            12 => 4096,
            _ => return None,
        };
        let piece = |n: usize| file.get((n + 1).checked_mul(sector)?..(n + 2).checked_mul(sector)?);
        // Where the table itself lies: 109 sectors are named in the header, more in a chain.
        let mut named: Vec<u32> = longs(file.get(76..512)?).collect();
        let mut next = long(file, 68)?;
        for _ in 0..usize::try_from(long(file, 72)?)
            .ok()?
            .min(file.len() / sector)
        {
            let mut more: Vec<u32> = longs(piece(usize::try_from(next).ok()?)?).collect();
            next = more.pop()?;
            named.append(&mut more);
        }
        let mut table = Vec::new();
        for &n in named.get(..usize::try_from(long(file, 44)?).ok()?)? {
            table.extend(longs(piece(usize::try_from(n).ok()?)?));
        }
        let directory = chain(&table, long(file, 48)?, piece)?;
        let (entries, _) = directory.as_chunks::<128>();
        let streams: Vec<_> = entries
            .iter()
            .filter_map(|entry| {
                let name = entry.get(..usize::from(word(entry, 64)?).checked_sub(2)?)?;
                let (units, _) = name.as_chunks::<2>();
                Some((
                    units.iter().map(|two| u16::from_le_bytes(*two)).collect(),
                    long(entry, 116)?,
                    usize::try_from(long(entry, 120)?).ok()?,
                ))
            })
            .collect();
        // The first entry is the root: its sectors are the small ones.
        let small = chain(&table, streams.first()?.1, piece)?;
        let small_table = longs(&chain(&table, long(file, 60)?, piece)?).collect();
        Some(Self {
            file,
            sector,
            table,
            small_table,
            small,
            cutoff: usize::try_from(long(file, 56)?).ok()?,
            streams,
        })
    }

    fn stream(&self, name: &[u16]) -> Option<Vec<u8>> {
        let &(_, first, size) = self.streams.iter().find(|(n, _, _)| n == name)?;
        let mut out = if size < self.cutoff {
            chain(&self.small_table, first, |n| {
                self.small.get(n * SMALL..(n + 1) * SMALL)
            })?
        } else {
            chain(&self.table, first, |n| {
                self.file.get((n + 1) * self.sector..(n + 2) * self.sector)
            })?
        };
        (out.len() >= size).then(|| {
            out.truncate(size);
            out
        })
    }

    /// The value of `key` in the `Property` table.
    pub(super) fn property(&self, key: &str) -> Option<String> {
        let pool = self.stream(&table_name("_StringPool"))?;
        let data = self.stream(&table_name("_StringData"))?;
        let table = self.stream(&table_name("Property"))?;
        // The top bit of the pool's head says that a string is named by three bytes, not two.
        let width = if pool.get(3)? & 0x80 == 0 { 2 } else { 3 };
        // String 0 is the empty one.
        let mut strings = vec![&data[..0]];
        let mut entries = pool.get(4..)?.as_chunks::<4>().0.iter();
        let mut at = 0;
        while let Some(entry) = entries.next() {
            let mut length = usize::from(word(entry, 0)?);
            if length == 0 && word(entry, 2)? != 0 {
                // A long string: its length is in the next entry.
                length = usize::try_from(long(entries.next()?, 0)?).ok()?;
            }
            strings.push(data.get(at..at + length)?);
            at += length;
        }
        let string = |cell: usize| {
            let mut four = [0; 4];
            four[..width].copy_from_slice(table.get(cell * width..(cell + 1) * width)?);
            strings.get(usize::try_from(u32::from_le_bytes(four)).ok()?)
        };
        // The columns lie one after the other: every key, then every value.
        let rows = table.len() / (2 * width);
        let row = (0..rows).find(|&row| string(row).is_some_and(|s| *s == key.as_bytes()))?;
        Some(String::from_utf8_lossy(string(rows + row)?).into_owned())
    }

    /// The Authenticode signature: a `PKCS#7` block with the certificates.
    pub(super) fn signature(&self) -> Option<Vec<u8>> {
        self.stream(&"\u{5}DigitalSignature".encode_utf16().collect::<Vec<_>>())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Appends `data` in whole pieces of `unit` bytes to `to`, chains them in `table`, and says where they begin.
    fn put(to: &mut Vec<u8>, table: &mut Vec<u32>, data: &[u8], unit: usize) -> u32 {
        let first = u32::try_from(table.len()).expect("small");
        let count = u32::try_from(data.len().div_ceil(unit)).expect("small");
        table.extend((1..count).map(|i| first + i));
        table.push(u32::MAX - 1);
        to.extend(data);
        to.resize(table.len() * unit, 0);
        first
    }

    /// An MSI as far as `release-check` reads it: a `Property` table with the version, and a signature if
    /// `signature` is not empty.
    pub(in crate::release) fn msi(version: &str, signature: &[u8]) -> Vec<u8> {
        let texts = ["ProductName", "", "ProductVersion", version];
        let mut pool = vec![0; 4];
        for (i, text) in texts.iter().enumerate() {
            let length = u16::try_from(text.len()).expect("short");
            // The first is written the way a long one is.
            if i == 0 {
                pool.extend([0, 0, 1, 0]);
                pool.extend(u32::from(length).to_le_bytes());
            } else {
                pool.extend(length.to_le_bytes());
                pool.extend(u16::from(length != 0).to_le_bytes());
            }
        }
        // Two rows, by columns: the keys 1 and 3, then the values 1 and 4.
        let property: Vec<u8> = [1_u16, 3, 1, 4]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        let mut streams = vec![
            (table_name("_StringPool"), pool),
            (table_name("_StringData"), texts.concat().into_bytes()),
            (table_name("Property"), property),
        ];
        if !signature.is_empty() {
            let name = "\u{5}DigitalSignature".encode_utf16().collect();
            streams.push((name, signature.to_vec()));
        }

        // Sector 0 is the table itself.
        let (mut body, mut table) = (vec![0; 512], vec![u32::MAX - 2]);
        let (mut small, mut small_table) = (Vec::new(), Vec::new());
        let mut entries = vec![("Root Entry".encode_utf16().collect::<Vec<_>>(), 0, 0)];
        for (name, data) in streams {
            let first = if data.len() < 4096 {
                put(&mut small, &mut small_table, &data, SMALL)
            } else {
                put(&mut body, &mut table, &data, 512)
            };
            entries.push((name, first, u32::try_from(data.len()).expect("small")));
        }
        entries[0].1 = put(&mut body, &mut table, &small, 512);
        entries[0].2 = u32::try_from(small.len()).expect("small");
        let small_table: Vec<u8> = small_table.iter().flat_map(|n| n.to_le_bytes()).collect();
        let small_table_at = put(&mut body, &mut table, &small_table, 512);
        let mut directory = Vec::new();
        for (name, first, size) in entries {
            let mut entry = [0; 128];
            let name: Vec<u8> = name.iter().flat_map(|unit| unit.to_le_bytes()).collect();
            entry[..name.len()].copy_from_slice(&name);
            let length = u16::try_from(name.len() + 2).expect("short");
            entry[64..66].copy_from_slice(&length.to_le_bytes());
            entry[116..120].copy_from_slice(&first.to_le_bytes());
            entry[120..124].copy_from_slice(&size.to_le_bytes());
            directory.extend(entry);
        }
        let directory_at = put(&mut body, &mut table, &directory, 512);

        table.resize(128, u32::MAX);
        let table: Vec<u8> = table.iter().flat_map(|n| n.to_le_bytes()).collect();
        body[..512].copy_from_slice(&table);
        let mut file = vec![0; 512];
        file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        file[30] = 9;
        for (at, value) in [
            (44, 1),
            (48, directory_at),
            (56, 4096),
            (60, small_table_at),
            (68, END),
        ] {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        file[80..].fill(0xff); // no further sector of the table
        file.extend(body);
        file
    }

    #[test]
    fn a_signature_is_read_out_of_small_sectors_and_out_of_whole_ones() {
        for size in [1413, 9000] {
            let signature: Vec<u8> = (0..=250).cycle().take(size).collect();
            let file = msi("2.9.0", &signature);
            let msi = Msi::open(&file).expect("open");
            assert_eq!(msi.signature(), Some(signature));
            assert_eq!(msi.property("ProductVersion").as_deref(), Some("2.9.0"));
            assert_eq!(msi.property("Manufacturer"), None);
        }
        let file = msi("2.9.0", b"");
        assert_eq!(Msi::open(&file).expect("open").signature(), None);
        assert!(Msi::open(&file[..1000]).is_none());
    }

    #[test]
    fn the_name_of_a_table_is_the_one_a_real_msi_has() {
        assert_eq!(
            table_name("Property"),
            [0x4840, 0x4559, 0x44f2, 0x4568, 0x4737]
        );
    }
}
