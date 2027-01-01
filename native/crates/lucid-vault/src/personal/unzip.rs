// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The ZIP reader of `harness/personal/unzip.ts`: enough to take named files out of a chat export, and every file
//! out of a plugin package. STORE and DEFLATE; no zip64, no encryption.

use flate2::{Decompress, FlushDecompress, Status};

/// The longest entry [`read_zip_entry`] and [`read_zip_entries_matching`] give. A longer one cannot become a string
/// in the TypeScript engine either.
const INFLATE_MAX: usize = 0x7FFF_FFFF;
/// `maxEntries` of [`read_all_zip_entries`] when none is given.
const ENTRIES_MAX: u16 = 20_000;

const EOCD_SIG: u32 = 0x0605_4b50;
const CEN_SIG: u32 = 0x0201_4b50;
const LOC_SIG: u32 = 0x0403_4b50;

/// Why an archive cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ZipError {
    /// No end-of-central-directory record.
    NotZip,
    /// An offset leads outside the file.
    Truncated,
    /// A compression method other than STORE and DEFLATE.
    Method(u16),
    /// The compressed data of an entry cannot be inflated.
    Inflate,
    /// What [`read_all_zip_entries`] refuses, with the TypeScript text. It can name an entry of the archive.
    Refused(String),
}

impl std::fmt::Display for ZipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotZip => f.write_str("not a zip file"),
            Self::Truncated => f.write_str("the zip file is cut short"),
            Self::Method(method) => write!(f, "unsupported zip compression method {method}"),
            Self::Inflate => f.write_str("the compressed data is damaged"),
            Self::Refused(what) => f.write_str(what),
        }
    }
}

impl std::error::Error for ZipError {}

/// A name in the archive and its declared uncompressed size.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ZipEntry {
    /// The full name.
    pub name: String,
    /// The declared size.
    pub size: u32,
}

/// An unpacked file.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct Unpacked {
    /// The name: the basename, or the full name from [`read_all_zip_entries`].
    pub name: String,
    /// The bytes.
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Unpacked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The content is never shown.
        write!(f, "Unpacked({} bytes)", self.data.len())
    }
}

fn u16_at(buf: &[u8], at: usize) -> Option<u16> {
    buf.get(at..at.checked_add(2)?)?
        .try_into()
        .ok()
        .map(u16::from_le_bytes)
}

fn u32_at(buf: &[u8], at: usize) -> Option<u32> {
    buf.get(at..at.checked_add(4)?)?
        .try_into()
        .ok()
        .map(u32::from_le_bytes)
}

fn size(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// `buf.subarray(from, to)`: both ends held inside the buffer.
fn clamped(buf: &[u8], from: usize, to: usize) -> &[u8] {
    let to = to.min(buf.len());
    buf.get(from.min(to)..to).unwrap_or_default()
}

/// The end record sits before an optional comment of at most 65535 bytes.
fn find_eocd(buf: &[u8]) -> Option<usize> {
    let last = buf.len().checked_sub(22)?;
    let first = last.saturating_sub(0xFFFF);
    (first..=last)
        .rev()
        .find(|&at| u32_at(buf, at) == Some(EOCD_SIG))
}

/// The offset of the central directory and the number of entries it declares.
fn directory(buf: &[u8]) -> Result<(usize, u16), ZipError> {
    let eocd = find_eocd(buf).ok_or(ZipError::NotZip)?;
    let off = u32_at(buf, eocd + 16).ok_or(ZipError::Truncated)?;
    let count = u16_at(buf, eocd + 10).ok_or(ZipError::Truncated)?;
    Ok((size(off), count))
}

/// One central directory record, whose 46 fixed bytes are inside the buffer.
struct Central {
    flags: u16,
    method: u16,
    compressed: u32,
    uncompressed: u32,
    local: u32,
    name: String,
    /// The offset of the next record.
    next: usize,
}

impl Central {
    fn at(buf: &[u8], off: usize) -> Option<Self> {
        if u32_at(buf, off)? != CEN_SIG {
            return None;
        }
        let name_len = usize::from(u16_at(buf, off + 28)?);
        let extra = usize::from(u16_at(buf, off + 30)?);
        let comment = usize::from(u16_at(buf, off + 32)?);
        let name = clamped(buf, off + 46, off + 46 + name_len);
        Some(Self {
            flags: u16_at(buf, off + 8)?,
            method: u16_at(buf, off + 10)?,
            compressed: u32_at(buf, off + 20)?,
            uncompressed: u32_at(buf, off + 24)?,
            local: u32_at(buf, off + 42)?,
            name: String::from_utf8_lossy(name).into_owned(),
            next: off + 46 + name_len + extra + comment,
        })
    }

    fn basename(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or_default()
    }

    /// The offset of the data, after the local header.
    fn data_start(&self, buf: &[u8]) -> Result<usize, ZipError> {
        let local = size(self.local);
        let name = u16_at(buf, local.saturating_add(26)).ok_or(ZipError::Truncated)?;
        let extra = u16_at(buf, local.saturating_add(28)).ok_or(ZipError::Truncated)?;
        Ok(local + 30 + usize::from(name) + usize::from(extra))
    }

    fn unpack(&self, buf: &[u8]) -> Result<Vec<u8>, ZipError> {
        let start = self.data_start(buf)?;
        let packed = clamped(buf, start, start.saturating_add(size(self.compressed)));
        match self.method {
            0 => Ok(packed.to_vec()),
            8 => inflate(packed, INFLATE_MAX, self.uncompressed),
            method => Err(ZipError::Method(method)),
        }
    }
}

/// The records of a directory walk that stops at the declared count, the end of the file or a foreign record.
fn records(buf: &[u8]) -> Result<impl Iterator<Item = Central> + '_, ZipError> {
    let (mut off, count) = directory(buf)?;
    Ok((0..count).map_while(move |_| {
        let record = Central::at(buf, off).filter(|_| off + 46 <= buf.len())?;
        off = record.next;
        Some(record)
    }))
}

/// `inflateRawSync` with `maxOutputLength`: fails on a stream that does not end or gives more than `max` bytes.
/// Bytes after the end of the stream are ignored. `hint` is the declared size.
fn inflate(packed: &[u8], max: usize, hint: u32) -> Result<Vec<u8>, ZipError> {
    let mut z = Decompress::new(false);
    // A header can declare any size: the first allocation is bounded by what the input can plausibly give.
    let first = size(hint)
        .min(packed.len().saturating_mul(8))
        .min(max)
        .saturating_add(1);
    let mut out = Vec::new();
    out.try_reserve_exact(first)
        .map_err(|_| ZipError::Inflate)?;
    loop {
        if out.len() == out.capacity() {
            let more = out.capacity().max(64 * 1024);
            out.try_reserve(more).map_err(|_| ZipError::Inflate)?;
        }
        let (read, wrote) = (z.total_in(), z.total_out());
        let rest = packed
            .get(usize::try_from(read).unwrap_or(usize::MAX)..)
            .unwrap_or_default();
        let status = z
            .decompress_vec(rest, &mut out, FlushDecompress::None)
            .map_err(|_| ZipError::Inflate)?;
        if out.len() > max {
            return Err(ZipError::Inflate);
        }
        match status {
            Status::StreamEnd => return Ok(out),
            // Nothing read and nothing written with room to write: the stream does not end.
            _ if z.total_in() == read && z.total_out() == wrote => return Err(ZipError::Inflate),
            _ => {}
        }
    }
}

/// `listZipEntries`: the names and declared sizes.
///
/// # Errors
/// [`ZipError::NotZip`] or [`ZipError::Truncated`].
pub fn list_zip_entries(buf: &[u8]) -> Result<Vec<ZipEntry>, ZipError> {
    Ok(records(buf)?
        .map(|r| ZipEntry {
            size: r.uncompressed,
            name: r.name,
        })
        .collect())
}

/// `readZipEntriesMatching`: every entry whose basename satisfies `wanted`, in directory order, under its basename.
///
/// # Errors
/// Any [`ZipError`] but [`ZipError::Refused`].
pub fn read_zip_entries_matching(
    buf: &[u8],
    wanted: impl Fn(&str) -> bool,
) -> Result<Vec<Unpacked>, ZipError> {
    let mut total = 0_usize;
    records(buf)?
        .filter(|r| wanted(r.basename()))
        .map(|r| {
            let data = r.unpack(buf)?;
            // Many entries may not give more than one may.
            total = total.saturating_add(data.len());
            if total > INFLATE_MAX {
                return Err(ZipError::Inflate);
            }
            Ok(Unpacked {
                name: r.basename().to_owned(),
                data,
            })
        })
        .collect()
}

/// `readZipEntry`: the first entry whose basename is `filename`, ignoring case.
///
/// # Errors
/// Any [`ZipError`] but [`ZipError::Refused`].
pub fn read_zip_entry(buf: &[u8], filename: &str) -> Result<Option<Vec<u8>>, ZipError> {
    let wanted = filename.to_lowercase();
    records(buf)?
        .find(|r| r.basename().to_lowercase() == wanted)
        .map(|r| r.unpack(buf))
        .transpose()
}

/// `readAllZipEntries`: every file under its full name, which the caller must check. The declared sizes together fit
/// `max_total` and no entry gives more than it declares.
///
/// # Errors
/// [`ZipError::Refused`] for zip64, encryption, too many entries, a corrupt record, or a size that does not fit; else
/// any [`ZipError`].
pub fn read_all_zip_entries(
    buf: &[u8],
    max_total: u64,
    max_entries: Option<u16>,
) -> Result<Vec<Unpacked>, ZipError> {
    let refused = |what: String| ZipError::Refused(what);
    let (mut off, count) = directory(buf)?;
    if count == 0xFFFF || off == size(0xFFFF_FFFF) {
        return Err(refused("zip64 archives are not supported".into()));
    }
    if count > max_entries.unwrap_or(ENTRIES_MAX) {
        return Err(refused(format!("too many entries ({count})")));
    }
    let mut out = Vec::new();
    let mut total = 0_u64;
    for _ in 0..count {
        let r = Central::at(buf, off)
            .filter(|_| off + 46 <= buf.len())
            .ok_or_else(|| refused("corrupt central directory".into()))?;
        off = r.next;
        if r.flags & 1 != 0 {
            return Err(refused(format!("encrypted entry: {}", r.name)));
        }
        if [r.compressed, r.uncompressed, r.local].contains(&0xFFFF_FFFF) {
            return Err(refused("zip64 entries are not supported".into()));
        }
        if r.name.ends_with('/') {
            continue;
        }
        total += u64::from(r.uncompressed);
        if total > max_total {
            return Err(refused(format!(
                "archive expands past the {max_total}-byte limit"
            )));
        }
        let local = size(r.local);
        if local.saturating_add(30) > buf.len() || u32_at(buf, local) != Some(LOC_SIG) {
            return Err(refused(format!("corrupt local header: {}", r.name)));
        }
        let start = r.data_start(buf)?;
        let end = start.saturating_add(size(r.compressed));
        let Some(packed) = buf.get(start..end) else {
            return Err(refused(format!("truncated entry: {}", r.name)));
        };
        let data = match r.method {
            0 => packed.to_vec(),
            8 if r.uncompressed == 0 => Vec::new(),
            8 => inflate(packed, size(r.uncompressed), r.uncompressed)?,
            method => return Err(ZipError::Method(method)),
        };
        if data.len() != size(r.uncompressed) {
            return Err(refused(format!("size mismatch: {}", r.name)));
        }
        out.push(Unpacked { name: r.name, data });
    }
    Ok(out)
}
