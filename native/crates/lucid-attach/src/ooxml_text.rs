// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The text of a Word, Excel or `PowerPoint` file (`desktop/ooxml_text.ts`).
//!
//! An OOXML file is a ZIP of XML parts. This module reads the central directory itself, inflates only the
//! parts that hold text and turns their markup into plain text. The file is untrusted, so the entry count,
//! each entry's size, the total inflated, the compression ratio and the text produced are all capped, and
//! ZIP64, encryption and unknown methods are refused. Anything malformed is an error: a file that could not
//! be read never comes back as "no text".

use crate::js;
use flate2::{Decompress, FlushDecompress, Status};
use std::borrow::Cow;
use std::collections::HashMap;

/// Which Office format the bytes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum OoxmlFormat {
    /// Word.
    Docx,
    /// Excel.
    Xlsx,
    /// `PowerPoint`.
    Pptx,
}

/// The caps on one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OoxmlLimits {
    /// Entries in the central directory.
    pub max_entries: usize,
    /// Uncompressed bytes of one entry that is read.
    pub max_entry_bytes: u64,
    /// Uncompressed bytes across every entry read for one file.
    pub max_total_bytes: u64,
    /// Uncompressed over compressed, for entries of at least `ratio_floor_bytes`.
    pub max_ratio: u64,
    /// Entries smaller than this are not ratio-checked (tiny XML compresses well and is harmless).
    pub ratio_floor_bytes: u64,
    /// UTF-16 units of text produced; past it the file is refused.
    pub max_chars: usize,
}

/// The limits the engine uses.
pub const OOXML_LIMITS: OoxmlLimits = OoxmlLimits {
    max_entries: 10_000,
    max_entry_bytes: 96 * 1024 * 1024,
    max_total_bytes: 256 * 1024 * 1024,
    max_ratio: 400,
    ratio_floor_bytes: 1024 * 1024,
    max_chars: 4_000_000,
};

/// The text read from a file.
#[derive(Clone, PartialEq, Eq)]
pub struct OoxmlText {
    /// The plain text.
    pub text: String,
    /// Sheets (xlsx) or slides (pptx) read; 0 for docx.
    pub parts: usize,
}

impl std::fmt::Debug for OoxmlText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OoxmlText")
            .field(
                "text",
                &format_args!("<{} bytes redacted>", self.text.len()),
            )
            .field("parts", &self.parts)
            .finish()
    }
}

/// Why a file was refused. The message may name a part of the (untrusted) archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OoxmlError(String);

impl std::fmt::Display for OoxmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OoxmlError {}

type Result<T> = std::result::Result<T, OoxmlError>;

/// An error is cut where `attachments.ts` cuts it: a part name may be 64 KB, a target longer still.
const MESSAGE_MAX: usize = 400;
/// How much of a cell an error quotes.
const QUOTE_MAX: usize = 40;

fn refuse(message: impl Into<String>) -> OoxmlError {
    let mut message = message.into();
    let kept = js::clip(&message, MESSAGE_MAX).len();
    if kept < message.len() {
        message.truncate(kept);
        message.shrink_to_fit();
    }
    OoxmlError(message)
}

// ── ZIP ──────────────────────────────────────────────────────────────────────

const EOCD_SIG: u32 = 0x0605_4b50;
const CEN_SIG: u32 = 0x0201_4b50;
const LOC_SIG: u32 = 0x0403_4b50;
const EOCD_LEN: usize = 22;

fn bytes_at<const N: usize>(buf: &[u8], at: usize) -> Option<[u8; N]> {
    buf.get(at..)?.first_chunk().copied()
}

fn u16_at(buf: &[u8], at: usize) -> Option<u16> {
    bytes_at(buf, at).map(u16::from_le_bytes)
}

fn u32_at(buf: &[u8], at: usize) -> Option<u32> {
    bytes_at(buf, at).map(u32::from_le_bytes)
}

fn to_usize(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

#[derive(Debug)]
struct CentralEntry {
    name: String,
    method: u16,
    flags: u16,
    comp_size: u32,
    size: u32,
    local_offset: u32,
}

/// A read-only view over a ZIP's directory that inflates named entries under the limits.
pub struct BoundedZip<'a> {
    buf: &'a [u8],
    entries: Vec<CentralEntry>,
    index: HashMap<String, usize>,
    limits: OoxmlLimits,
    inflated: u64,
}

impl std::fmt::Debug for BoundedZip<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoundedZip")
            .field("bytes", &self.buf.len())
            .field("entries", &self.entries.len())
            .field("inflated", &self.inflated)
            .finish_non_exhaustive()
    }
}

impl<'a> BoundedZip<'a> {
    /// Read the central directory of `buf`.
    ///
    /// # Errors
    /// Not a ZIP, a directory that is corrupt, split, ZIP64 or over the entry cap, or two entries with one
    /// name.
    pub fn new(buf: &'a [u8], limits: OoxmlLimits) -> Result<Self> {
        let last = buf
            .len()
            .checked_sub(EOCD_LEN)
            .ok_or_else(|| refuse("not a ZIP file (too short)"))?;
        let eocd = (last.saturating_sub(0xffff)..=last)
            .rev()
            .find(|&i| u32_at(buf, i) == Some(EOCD_SIG))
            .ok_or_else(|| refuse("not a ZIP file (no end of central directory)"))?;
        // The end record is 22 bytes from `eocd`, so these reads are in bounds.
        let short = || refuse("not a ZIP file (too short)");
        let disk = u16_at(buf, eocd + 4).ok_or_else(short)?;
        let cd_disk = u16_at(buf, eocd + 6).ok_or_else(short)?;
        let count = u16_at(buf, eocd + 10).ok_or_else(short)?;
        let cd_size = u32_at(buf, eocd + 12).ok_or_else(short)?;
        let cd_offset = u32_at(buf, eocd + 16).ok_or_else(short)?;
        if disk != 0 || cd_disk != 0 {
            return Err(refuse("multi-part ZIP files are not supported"));
        }
        if count == u16::MAX || cd_size == u32::MAX || cd_offset == u32::MAX {
            return Err(refuse("ZIP64 files are not supported"));
        }
        if usize::from(count) > limits.max_entries {
            return Err(refuse(format!(
                "the file has {count} parts, more than the {} allowed",
                limits.max_entries
            )));
        }
        if u64::from(cd_offset) + u64::from(cd_size) > u64::try_from(eocd).unwrap_or(u64::MAX) {
            return Err(refuse("the ZIP directory is out of bounds"));
        }
        let mut zip = Self {
            buf,
            entries: Vec::with_capacity(usize::from(count)),
            index: HashMap::with_capacity(usize::from(count)),
            limits,
            inflated: 0,
        };
        // The directory ends before the end record, so nothing below may reach past it.
        let dir = buf.get(..eocd).ok_or_else(short)?;
        let corrupt = || refuse("the ZIP directory is corrupt");
        let mut off = to_usize(cd_offset);
        for _ in 0..count {
            let head: &[u8; 46] = dir
                .get(off..)
                .and_then(<[u8]>::first_chunk)
                .ok_or_else(corrupt)?;
            let half = |at| u16_at(head, at).ok_or_else(corrupt);
            let word = |at| u32_at(head, at).ok_or_else(corrupt);
            if word(0)? != CEN_SIG {
                return Err(corrupt());
            }
            let flags = half(8)?;
            let method = half(10)?;
            let comp_size = word(20)?;
            let size = word(24)?;
            let name_len = usize::from(half(28)?);
            let extra_len = usize::from(half(30)?);
            let comment_len = usize::from(half(32)?);
            let local_offset = word(42)?;
            let name = dir.get(off + 46..off + 46 + name_len).ok_or_else(corrupt)?;
            let name = String::from_utf8_lossy(name).into_owned();
            if comp_size == u32::MAX || size == u32::MAX || local_offset == u32::MAX {
                return Err(refuse("ZIP64 files are not supported"));
            }
            if zip.has(&name) {
                return Err(refuse(format!("the ZIP has two parts named {name}")));
            }
            zip.index.insert(name.clone(), zip.entries.len());
            zip.entries.push(CentralEntry {
                name,
                method,
                flags,
                comp_size,
                size,
                local_offset,
            });
            off += 46 + name_len + extra_len + comment_len;
        }
        Ok(zip)
    }

    /// Entry names in directory order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.name.as_str())
    }

    /// Whether an entry of this name exists.
    pub fn has(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// The bytes of one entry, inflated and checked against every limit.
    ///
    /// # Errors
    /// The entry is absent, encrypted, of an unknown method, over a limit, corrupt, or does not inflate to
    /// exactly its declared size.
    pub fn read(&mut self, name: &str) -> Result<Cow<'a, [u8]>> {
        self.read_at(self.find(name)?)
    }

    fn find(&self, name: &str) -> Result<usize> {
        self.index
            .get(name)
            .copied()
            .ok_or_else(|| refuse(format!("the file has no {name}")))
    }

    /// [`BoundedZip::read`] of the entry at `at` in directory order.
    fn read_at(&mut self, at: usize) -> Result<Cow<'a, [u8]>> {
        let e = self
            .entries
            .get(at)
            .ok_or_else(|| refuse("the file has no such part"))?;
        let name = &e.name;
        let l = &self.limits;
        let size = u64::from(e.size);
        if e.flags & 0x1 != 0 {
            return Err(refuse("encrypted files cannot be read"));
        }
        if e.method != 0 && e.method != 8 {
            return Err(refuse(format!(
                "{name} uses an unsupported compression method ({})",
                e.method
            )));
        }
        if size > l.max_entry_bytes {
            return Err(refuse(format!(
                "{name} is larger than {} bytes uncompressed",
                l.max_entry_bytes
            )));
        }
        // The budget counts what a read consumes too: a stream of empty blocks writes nothing and may be
        // listed again and again. A compressed size past the file is reported below, as what it is.
        let held = u64::try_from(self.buf.len()).unwrap_or(u64::MAX);
        let cost = size.max(u64::from(e.comp_size).min(held));
        if self.inflated.saturating_add(cost) > l.max_total_bytes {
            return Err(refuse(format!(
                "the file inflates past {} bytes",
                l.max_total_bytes
            )));
        }
        if size >= l.ratio_floor_bytes
            && size > u64::from(e.comp_size.max(1)).saturating_mul(l.max_ratio)
        {
            return Err(refuse(format!(
                "{name} is compressed more than {} to 1 (a ZIP bomb)",
                l.max_ratio
            )));
        }
        let lo = to_usize(e.local_offset);
        let header: &[u8; 30] = self
            .buf
            .get(lo..)
            .and_then(<[u8]>::first_chunk)
            .filter(|h| u32_at(*h, 0) == Some(LOC_SIG))
            .ok_or_else(|| refuse(format!("the local header of {name} is corrupt")))?;
        let skip = |at| usize::from(u16_at(header, at).unwrap_or(0));
        let start = lo + 30 + skip(26) + skip(28);
        let raw = start
            .checked_add(to_usize(e.comp_size))
            .and_then(|end| self.buf.get(start..end))
            .ok_or_else(|| refuse(format!("{name} runs past the end of the file")))?;
        let out = if e.method == 0 {
            if e.comp_size != e.size {
                return Err(refuse(format!("{name} has inconsistent sizes")));
            }
            Cow::Borrowed(raw)
        } else {
            Cow::Owned(
                inflate(raw, to_usize(e.size).max(1))
                    .map_err(|why| refuse(format!("{name} could not be inflated: {why}")))?,
            )
        };
        let got = u64::try_from(out.len()).unwrap_or(u64::MAX);
        if got != size {
            return Err(refuse(format!(
                "{name} inflated to {got} bytes, not the declared {size}"
            )));
        }
        self.inflated = self.inflated.saturating_add(cost);
        Ok(out)
    }

    /// An entry decoded as strict UTF-8 XML text, without a leading byte order mark.
    ///
    /// # Errors
    /// As [`BoundedZip::read`], or the bytes are not UTF-8.
    pub fn read_xml(&mut self, name: &str) -> Result<String> {
        self.read_xml_at(self.find(name)?)
    }

    fn read_xml_at(&mut self, at: usize) -> Result<String> {
        let bytes = self.read_at(at)?.into_owned();
        let mut text = String::from_utf8(bytes).map_err(|_| {
            let name = self.entries.get(at).map_or("", |e| e.name.as_str());
            refuse(format!("{name} is not UTF-8"))
        })?;
        if text.starts_with('\u{feff}') {
            text.remove(0);
        }
        Ok(text)
    }
}

/// Raw DEFLATE into at most `limit` bytes. The stream must reach its end marker inside them, so a lying
/// size header and a truncated stream both fail instead of yielding a prefix.
fn inflate(raw: &[u8], limit: usize) -> std::result::Result<Vec<u8>, String> {
    let mut out = vec![0; limit];
    let mut z = Decompress::new(false);
    match z.decompress(raw, &mut out, FlushDecompress::Finish) {
        Ok(Status::StreamEnd) => {
            out.truncate(usize::try_from(z.total_out()).unwrap_or(limit));
            Ok(out)
        }
        Ok(_) => Err("the data is cut short or larger than declared".to_owned()),
        Err(e) => Err(e.to_string()),
    }
}

// ── XML ──────────────────────────────────────────────────────────────────────

/// XML character and entity references decoded.
///
/// # Errors
/// A bare `&`, an unknown entity, or a reference to an invalid code point.
pub fn decode_xml_entities(s: &str) -> Result<Cow<'_, str>> {
    let Some((head, mut rest)) = s.split_once('&') else {
        return Ok(Cow::Borrowed(s));
    };
    let mut out = String::with_capacity(s.len());
    out.push_str(head);
    loop {
        let (ent, after) = rest
            .split_once(';')
            // The TS counts `&` to `;` in UTF-16 units and allows 12.
            .filter(|(ent, _)| js::len(ent) < 12)
            .ok_or_else(|| refuse("a bare & in XML text"))?;
        out.push(entity(ent)?);
        let Some((text, more)) = after.split_once('&') else {
            out.push_str(after);
            return Ok(Cow::Owned(out));
        };
        out.push_str(text);
        rest = more;
    }
}

fn entity(ent: &str) -> Result<char> {
    let Some(number) = ent.strip_prefix('#') else {
        return match ent {
            "lt" => Ok('<'),
            "gt" => Ok('>'),
            "amp" => Ok('&'),
            "quot" => Ok('"'),
            "apos" => Ok('\''),
            _ => Err(refuse(format!("unknown XML entity &{ent};"))),
        };
    };
    let (digits, radix) = match number.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (number, 10),
    };
    // `from_str_radix` would take a leading `+`.
    Some(digits)
        .filter(|d| d.chars().all(|c| c.is_digit(radix)))
        .and_then(|d| u32::from_str_radix(d, radix).ok())
        .and_then(char::from_u32)
        .filter(|&c| c != '\0')
        .ok_or_else(|| refuse(format!("invalid character reference &{ent};")))
}

enum Xml<'a> {
    Open {
        name: &'a str,
        attrs: &'a str,
        self_closing: bool,
    },
    Close(&'a str),
    Text(&'a str),
}

/// Walk a document's tags and text in order. Comments and processing instructions are skipped and CDATA is
/// text. A DOCTYPE (entity definitions) or an unterminated construct is an error.
fn walk_xml(xml: &str, mut h: impl FnMut(Xml<'_>) -> Result<()>) -> Result<()> {
    let mut rest = xml;
    while !rest.is_empty() {
        let Some((text, markup)) = rest.split_once('<') else {
            return h(Xml::Text(&decode_xml_entities(rest)?));
        };
        if !text.is_empty() {
            h(Xml::Text(&decode_xml_entities(text)?))?;
        }
        rest = if let Some(comment) = markup.strip_prefix("!--") {
            past(comment, "-->", "unterminated XML comment")?.1
        } else if let Some(cdata) = markup.strip_prefix("![CDATA[") {
            let (data, after) = past(cdata, "]]>", "unterminated CDATA section")?;
            h(Xml::Text(data))?;
            after
        } else if let Some(declaration) = markup.strip_prefix('?') {
            past(declaration, "?>", "unterminated XML declaration")?.1
        } else if markup.starts_with('!') {
            // Office parts never carry a DOCTYPE; one here can only be trying to define entities.
            return Err(refuse(
                "a DOCTYPE or markup declaration in an Office part is refused",
            ));
        } else {
            let (body, after) = tag(markup)?;
            if let Some(name) = body.strip_prefix('/') {
                h(Xml::Close(js::trim(name)))?;
            } else {
                let inner = body.strip_suffix('/');
                let self_closing = inner.is_some();
                let inner = inner.unwrap_or(body);
                let end = inner
                    .find(|c| js::is_space(c) || c == '/' || c == '>')
                    .unwrap_or(inner.len());
                let (name, attrs) = inner.split_at(end);
                if name.is_empty() {
                    return Err(refuse("malformed XML tag"));
                }
                h(Xml::Open {
                    name,
                    attrs,
                    self_closing,
                })?;
            }
            after
        };
    }
    Ok(())
}

fn past<'a>(s: &'a str, end: &str, unterminated: &str) -> Result<(&'a str, &'a str)> {
    s.split_once(end).ok_or_else(|| refuse(unterminated))
}

/// Split a tag at the first `>` outside a quoted attribute value (a value may hold `>`).
fn tag(markup: &str) -> Result<(&str, &str)> {
    let mut quote = None;
    for (i, c) in markup.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => {
                let (body, end) = markup.split_at(i);
                return Ok((body, end.strip_prefix('>').unwrap_or(end)));
            }
            _ => {}
        }
    }
    Err(refuse("unterminated XML tag"))
}

/// The attributes of one tag, values entity-decoded; a repeated name keeps its last value.
///
/// # Errors
/// As [`decode_xml_entities`] on a value.
pub fn xml_attrs(attrs: &str) -> Result<HashMap<&str, Cow<'_, str>>> {
    let not_name = |c| js::is_space(c) || c == '=';
    let mut out = HashMap::new();
    let mut rest = attrs.trim_start_matches(not_name);
    while !rest.is_empty() {
        let end = rest.find(not_name).unwrap_or(rest.len());
        let (name, after) = rest.split_at(end);
        let value = after
            .trim_start_matches(js::is_space)
            .strip_prefix('=')
            .map(|v| v.trim_start_matches(js::is_space))
            .and_then(|v| {
                v.strip_prefix('"')
                    .and_then(|v| v.split_once('"'))
                    .or_else(|| v.strip_prefix('\'').and_then(|v| v.split_once('\'')))
            });
        rest = match value {
            Some((value, more)) => {
                out.insert(name, decode_xml_entities(value)?);
                more
            }
            None => after,
        }
        .trim_start_matches(not_name);
    }
    Ok(out)
}

/// Collects text up to a budget of UTF-16 units.
struct TextBudget {
    text: String,
    units: usize,
    /// UTF-16 units of cell values copied into rows, kept or not.
    copied: usize,
    max: usize,
}

impl TextBudget {
    fn new(max: usize) -> Self {
        Self {
            text: String::new(),
            units: 0,
            copied: 0,
            max,
        }
    }

    fn push(&mut self, s: &str) -> Result<()> {
        self.units = self.units.saturating_add(js::len(s));
        if self.units > self.max {
            return Err(too_much_text(self.max));
        }
        self.text.push_str(s);
        Ok(())
    }

    /// Charged before a value is copied into a row. Every value of a closed row reaches the text, so this
    /// refuses no more than the text budget does; it also bounds the copies of rows that are never closed.
    fn copy(&mut self, s: &str) -> Result<()> {
        self.copied = self.copied.saturating_add(js::len(s));
        if self.copied > self.max {
            return Err(too_much_text(self.max));
        }
        Ok(())
    }
}

fn too_much_text(max: usize) -> OoxmlError {
    refuse(format!("the file holds more than {max} characters of text"))
}

// ── Relationships: the order Word, Excel and PowerPoint use ──────────────────

/// A part path resolved against the folder of the part that names it (`../x` and `/x` handled).
///
/// # Errors
/// The target climbs out of the package.
pub fn resolve_part_path(base_dir: &str, target: &str) -> Result<String> {
    let base = if target.starts_with('/') {
        ""
    } else {
        base_dir
    };
    let mut segs: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for s in target.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                if segs.pop().is_none() {
                    return Err(refuse(format!(
                        "relationship target {target} leaves the package"
                    )));
                }
            }
            _ => segs.push(s),
        }
    }
    Ok(segs.join("/"))
}

/// Relationship id to the entry it names, from a `_rels/*.rels` part. An absent part is an empty map, and a
/// target that is not in the package is left out.
fn read_rels(
    zip: &mut BoundedZip<'_>,
    rels_path: &str,
    base_dir: &str,
) -> Result<HashMap<String, usize>> {
    let mut out = HashMap::new();
    if !zip.has(rels_path) {
        return Ok(out);
    }
    let xml = zip.read_xml(rels_path)?;
    walk_xml(&xml, |x| {
        let Xml::Open {
            name: "Relationship",
            attrs,
            ..
        } = x
        else {
            return Ok(());
        };
        let a = xml_attrs(attrs)?;
        let get = |k| a.get(k).map_or("", |v| v.as_ref());
        let (id, target) = (get("Id"), get("Target"));
        if !id.is_empty() && !target.is_empty() && get("TargetMode") != "External" {
            let path = resolve_part_path(base_dir, target)?;
            // The last relationship of an id wins, also when it names nothing.
            match zip.index.get(&path).filter(|_| !path.is_empty()) {
                Some(&at) => out.insert(id.to_owned(), at),
                None => out.remove(id),
            };
        }
        Ok(())
    })?;
    Ok(out)
}

/// Where one format lists its sheets or slides.
struct Order {
    doc_part: &'static str,
    rels_part: &'static str,
    base_dir: &'static str,
    item_tag: &'static str,
    /// `<prefix><number>.xml` names the parts when the document lists none.
    fallback_prefix: &'static str,
}

/// One sheet or slide. It holds the entry's index, not its name: a name may be 64 KB and listed millions
/// of times.
struct Part {
    entry: usize,
    label: String,
}

/// Parts listed in the document's own order, else every fallback part in numeric order. Only parts present
/// in the package are returned.
fn ordered_parts(zip: &mut BoundedZip<'_>, order: &Order) -> Result<Vec<Part>> {
    let mut listed = Vec::new();
    if zip.has(order.doc_part) {
        let rels = read_rels(zip, order.rels_part, order.base_dir)?;
        let doc = zip.read_xml(order.doc_part)?;
        walk_xml(&doc, |x| {
            let Xml::Open { name, attrs, .. } = x else {
                return Ok(());
            };
            if name != order.item_tag {
                return Ok(());
            }
            let a = xml_attrs(attrs)?;
            if let Some(&entry) = rels.get(a.get("r:id").map_or("", |v| v.as_ref())) {
                listed.push(Part {
                    entry,
                    label: a.get("name").map_or_else(String::new, ToString::to_string),
                });
            }
            Ok(())
        })?;
    }
    if !listed.is_empty() {
        return Ok(listed);
    }
    let mut numbered: Vec<(f64, usize)> = zip
        .names()
        .enumerate()
        .filter_map(|(entry, p)| {
            let digits = p
                .strip_prefix(order.fallback_prefix)?
                .strip_suffix(".xml")?;
            let all_digits = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
            Some((digits.parse().ok().filter(|_| all_digits)?, entry))
        })
        .collect();
    numbered.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(numbered
        .into_iter()
        .map(|(_, entry)| Part {
            entry,
            label: String::new(),
        })
        .collect())
}

// ── Formats ──────────────────────────────────────────────────────────────────

fn docx_text(zip: &mut BoundedZip<'_>, max: usize) -> Result<OoxmlText> {
    let mut out = TextBudget::new(max);
    let mut in_text = 0usize;
    // `<w:tabs><w:tab .../></w:tabs>` in paragraph properties defines stops, not characters.
    let mut in_tab_stops = 0usize;
    walk_xml(&zip.read_xml("word/document.xml")?, |x| {
        match x {
            Xml::Open {
                name, self_closing, ..
            } => match name {
                "w:t" if !self_closing => in_text += 1,
                "w:tabs" if !self_closing => in_tab_stops += 1,
                "w:tab" if in_tab_stops == 0 => out.push("\t")?,
                "w:br" | "w:cr" => out.push("\n")?,
                _ => {}
            },
            Xml::Close(name) => match name {
                "w:t" => in_text = in_text.saturating_sub(1),
                "w:tabs" => in_tab_stops = in_tab_stops.saturating_sub(1),
                "w:p" => out.push("\n")?,
                _ => {}
            },
            Xml::Text(s) => {
                if in_text > 0 {
                    out.push(s)?;
                }
            }
        }
        Ok(())
    })?;
    let mut text = out.text;
    text.truncate(text.trim_end_matches('\n').len());
    Ok(OoxmlText { text, parts: 0 })
}

/// A cell reference's zero-based column (`A1` is 0, `AB7` is 27). `None` when it has no letters.
pub fn column_index(reference: &str) -> Option<u32> {
    let upper = reference.to_uppercase();
    let letters = upper.trim_end_matches(|c: char| c.is_ascii_digit());
    if !(1..=3).contains(&letters.len()) || !letters.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let n = letters
        .bytes()
        .fold(0, |n, b| n * 26 + u32::from(b - b'A' + 1));
    Some(n - 1)
}

/// Excel's own limit (XFD).
const XLSX_MAX_COLUMNS: usize = 16_384;

fn xlsx_shared_strings(zip: &mut BoundedZip<'_>, max: usize) -> Result<Vec<String>> {
    const PART: &str = "xl/sharedStrings.xml";
    let mut out = Vec::new();
    if !zip.has(PART) {
        return Ok(out);
    }
    let mut cur: Option<String> = None;
    let mut in_t = 0usize;
    let mut in_phonetic = 0usize;
    let mut units = 0usize;
    walk_xml(&zip.read_xml(PART)?, |x| {
        match x {
            Xml::Open {
                name, self_closing, ..
            } => match name {
                "si" if self_closing => out.push(String::new()),
                _ if self_closing => {}
                "si" => cur = Some(String::new()),
                "rPh" => in_phonetic += 1,
                "t" => in_t += 1,
                _ => {}
            },
            Xml::Close(name) => match name {
                "si" => {
                    let si = cur.take().unwrap_or_default();
                    out.push(match one_line(&si) {
                        Cow::Borrowed(_) => si,
                        Cow::Owned(flat) => flat,
                    });
                }
                "rPh" => in_phonetic = in_phonetic.saturating_sub(1),
                "t" => in_t = in_t.saturating_sub(1),
                _ => {}
            },
            Xml::Text(s) => {
                if let Some(cur) = cur.as_mut().filter(|_| in_t > 0 && in_phonetic == 0) {
                    units = units.saturating_add(js::len(s));
                    if units > max {
                        return Err(too_much_text(max));
                    }
                    cur.push_str(s);
                }
            }
        }
        Ok(())
    })?;
    Ok(out)
}

struct Cell {
    col: usize,
    kind: String,
    value: String,
    in_v: usize,
    in_t: usize,
}

/// Each run of tabs and line breaks as one space, as a cell is printed.
fn one_line(s: &str) -> Cow<'_, str> {
    let is_break = |c| matches!(c, '\t' | '\r' | '\n');
    if !s.contains(is_break) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut spaced = false;
    for c in s.chars() {
        if !is_break(c) {
            out.push(c);
        } else if !spaced {
            out.push(' ');
        }
        spaced = is_break(c);
    }
    // The capacity was for the input, which may be nearly all breaks.
    out.shrink_to_fit();
    Cow::Owned(out)
}

/// One row as it will be printed: cell values joined by tabs, without trailing tabs.
#[derive(Default)]
struct Row {
    line: String,
    /// The next free column.
    columns: usize,
    /// Tabs written so far. A tab is written only ahead of a value, so empty cells cost nothing.
    tabs: usize,
}

impl Row {
    /// Add a finished value, one with no tab or line break in it.
    fn push(&mut self, col: usize, value: &str, out: &mut TextBudget) -> Result<()> {
        // Checked before the copy: many cells may name one huge shared string.
        out.copy(value)?;
        self.columns = col + 1;
        if value.is_empty() {
            return Ok(());
        }
        self.line
            .extend(std::iter::repeat_n('\t', col.saturating_sub(self.tabs)));
        self.tabs = col;
        self.line.push_str(value);
        Ok(())
    }
}

/// A cell's finished value: a shared string looked up, a boolean spelled out, on one line.
fn cell_value<'a>(cell: &'a Cell, shared: &'a [String]) -> Result<Cow<'a, str>> {
    let raw = js::trim(&cell.value);
    match cell.kind.as_str() {
        "s" => shared_index(raw)
            .and_then(|i| shared.get(i))
            .map(|s| Cow::Borrowed(s.as_str()))
            .ok_or_else(|| {
                let raw = js::clip(raw, QUOTE_MAX);
                refuse(format!(
                    "a cell names shared string {raw}, which does not exist"
                ))
            }),
        "b" if raw == "1" => Ok("TRUE".into()),
        "b" if raw == "0" => Ok("FALSE".into()),
        _ => Ok(one_line(&cell.value)),
    }
}

/// JS `Number(raw)` when it is a non-negative integer: empty is 0, `0x1`, `1e2` and `3.0` count.
fn shared_index(raw: &str) -> Option<usize> {
    if raw.is_empty() {
        return Some(0);
    }
    for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
        let digits = raw
            .strip_prefix(prefix)
            .or_else(|| raw.strip_prefix(&prefix.to_ascii_uppercase()));
        if let Some(d) = digits {
            return Some(d)
                .filter(|d| d.chars().all(|c| c.is_digit(radix)))
                .and_then(|d| usize::from_str_radix(d, radix).ok());
        }
    }
    let n: f64 = raw.parse().ok()?;
    // No list is longer than u32, and a float that is one converts without loss through its decimal form.
    (n.fract() == 0.0 && n >= 0.0 && n <= f64::from(u32::MAX))
        .then(|| format!("{}", n.abs()).parse().ok())
        .flatten()
}

fn xlsx_text(zip: &mut BoundedZip<'_>, max: usize) -> Result<OoxmlText> {
    let shared = xlsx_shared_strings(zip, max)?;
    let sheets = ordered_parts(
        zip,
        &Order {
            doc_part: "xl/workbook.xml",
            rels_part: "xl/_rels/workbook.xml.rels",
            base_dir: "xl",
            item_tag: "sheet",
            fallback_prefix: "xl/worksheets/sheet",
        },
    )?;
    let mut out = TextBudget::new(max);
    for (si, sheet) in sheets.iter().enumerate() {
        if si > 0 {
            out.push("\n\n")?;
        }
        if sheet.label.is_empty() {
            out.push(&format!("Sheet: Sheet {}\n", si + 1))?;
        } else {
            out.push("Sheet: ")?;
            out.push(&sheet.label)?;
            out.push("\n")?;
        }
        sheet_text(&zip.read_xml_at(sheet.entry)?, &shared, &mut out)?;
    }
    Ok(OoxmlText {
        text: out.text,
        parts: sheets.len(),
    })
}

fn sheet_text(xml: &str, shared: &[String], out: &mut TextBudget) -> Result<()> {
    let mut row: Option<Row> = None;
    let mut cell: Option<Cell> = None;
    let mut lines = 0usize;
    let mut new_line = |out: &mut TextBudget| {
        lines += 1;
        if lines > 1 { out.push("\n") } else { Ok(()) }
    };
    walk_xml(xml, |x| {
        match x {
            Xml::Open {
                name: "row",
                self_closing,
                ..
            } => {
                if self_closing {
                    new_line(out)?;
                } else {
                    row = Some(Row::default());
                }
            }
            Xml::Open {
                name,
                attrs,
                self_closing,
            } => {
                if let Some(row) = row.as_ref().filter(|_| name == "c") {
                    let a = xml_attrs(attrs)?;
                    let at = a.get("r").map_or("", |v| v.as_ref());
                    let col = if at.is_empty() {
                        Some(row.columns)
                    } else {
                        column_index(at.trim_end_matches(|c: char| c.is_ascii_digit()))
                            .and_then(|c| usize::try_from(c).ok())
                    };
                    let col = col.filter(|&c| c < XLSX_MAX_COLUMNS).ok_or_else(|| {
                        let at = js::clip(at, QUOTE_MAX);
                        refuse(format!("a cell reference is out of range ({at})"))
                    })?;
                    if !self_closing {
                        cell = Some(Cell {
                            col: col.max(row.columns),
                            kind: a
                                .get("t")
                                .map_or_else(|| "n".to_owned(), ToString::to_string),
                            value: String::new(),
                            in_v: 0,
                            in_t: 0,
                        });
                    }
                } else if let Some(cell) = cell.as_mut().filter(|_| !self_closing) {
                    match name {
                        "v" => cell.in_v += 1,
                        "t" => cell.in_t += 1,
                        _ => {}
                    }
                }
            }
            Xml::Close("v") => {
                if let Some(cell) = cell.as_mut() {
                    cell.in_v = cell.in_v.saturating_sub(1);
                }
            }
            Xml::Close("t") => {
                if let Some(cell) = cell.as_mut() {
                    cell.in_t = cell.in_t.saturating_sub(1);
                }
            }
            Xml::Close("c") => {
                if let (Some(row), Some(c)) = (row.as_mut(), cell.as_ref()) {
                    row.push(c.col, &cell_value(c, shared)?, out)?;
                    cell = None;
                }
            }
            Xml::Close("row") => {
                if let Some(row) = row.take() {
                    new_line(out)?;
                    out.push(&row.line)?;
                }
            }
            Xml::Close(_) => {}
            Xml::Text(s) => {
                if let Some(cell) = cell.as_mut() {
                    let inside = if cell.kind == "inlineStr" {
                        cell.in_t
                    } else {
                        cell.in_v
                    };
                    if inside > 0 {
                        cell.value.push_str(s);
                    }
                }
            }
        }
        Ok(())
    })
}

fn pptx_text(zip: &mut BoundedZip<'_>, max: usize) -> Result<OoxmlText> {
    let slides = ordered_parts(
        zip,
        &Order {
            doc_part: "ppt/presentation.xml",
            rels_part: "ppt/_rels/presentation.xml.rels",
            base_dir: "ppt",
            item_tag: "p:sldId",
            fallback_prefix: "ppt/slides/slide",
        },
    )?;
    let mut out = TextBudget::new(max);
    for (si, slide) in slides.iter().enumerate() {
        if si > 0 {
            out.push("\n\n")?;
        }
        out.push(&format!("Slide {}\n", si + 1))?;
        let mut in_t = 0usize;
        let mut wrote = false; // this paragraph produced text
        let mut break_due = false; // a finished paragraph's break, written before the next text
        walk_xml(&zip.read_xml_at(slide.entry)?, |x| {
            match x {
                Xml::Open {
                    name, self_closing, ..
                } => match name {
                    "a:t" if !self_closing => in_t += 1,
                    "a:br" => out.push("\n")?,
                    _ => {}
                },
                Xml::Close("a:t") => in_t = in_t.saturating_sub(1),
                Xml::Close("a:p") if wrote => {
                    break_due = true;
                    wrote = false;
                }
                Xml::Close(_) => {}
                Xml::Text(s) => {
                    if in_t > 0 && !s.is_empty() {
                        if break_due {
                            out.push("\n")?;
                            break_due = false;
                        }
                        out.push(s)?;
                        wrote = true;
                    }
                }
            }
            Ok(())
        })?;
    }
    let mut text = out.text;
    text.truncate(text.trim_end_matches('\n').len());
    Ok(OoxmlText {
        text,
        parts: slides.len(),
    })
}

/// The text of an Office Open XML file.
///
/// # Errors
/// Anything malformed or out of bounds (fail-closed).
pub fn extract_ooxml_text(
    format: OoxmlFormat,
    data: &[u8],
    limits: &OoxmlLimits,
) -> Result<OoxmlText> {
    let mut zip = BoundedZip::new(data, *limits)?;
    match format {
        OoxmlFormat::Docx => docx_text(&mut zip, limits.max_chars),
        OoxmlFormat::Xlsx => xlsx_text(&mut zip, limits.max_chars),
        OoxmlFormat::Pptx => pptx_text(&mut zip, limits.max_chars),
    }
}

#[cfg(test)]
#[path = "../tests/support/zip.rs"]
#[expect(dead_code, reason = "the unit test below uses only `pkg`")]
mod zip_support;

#[cfg(test)]
mod tests {
    use super::{BoundedZip, OOXML_LIMITS, xlsx_shared_strings, zip_support};

    /// A row is scanned each time it names a string, so the runs are collapsed once, at load: what is
    /// scanned is then what is charged.
    #[test]
    fn shared_strings_are_collapsed_when_loaded() {
        let data = zip_support::pkg(&[(
            "xl/sharedStrings.xml",
            "<sst><si><t>a\t\r\n\nb</t></si><si><t>\n</t><t>\r</t></si></sst>",
        )]);
        let mut zip = BoundedZip::new(&data, OOXML_LIMITS).expect("directory");
        let shared = xlsx_shared_strings(&mut zip, OOXML_LIMITS.max_chars).expect("strings");
        assert_eq!(shared, ["a b", " "]);
    }
}
