// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Shared guards (`util.ts`): ids, untrusted text and file-keyed objects are the places a design file or a
//! model reply can reach code it should not, so the rules live once. Also the byte sink of the encoders.

use serde_json::{Map, Value};

use crate::limits::MAX_LABEL;

/// Keys that re-prototype a JavaScript object when copied blindly. Refused everywhere, ids included, so
/// that a document accepted here is safe to hand back to the Electron renderer.
const FORBIDDEN_KEYS: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// 1 to 64 of `[A-Za-z0-9_-]` and not a prototype key.
pub fn is_valid_id(v: &str) -> bool {
    (1..=64).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !FORBIDDEN_KEYS.contains(&v)
}

/// Strips control, bidi-override and zero-width characters and caps the result to `max` UTF-16 units
/// without splitting a surrogate pair. Used for every untrusted string (labels, names, file text).
pub fn clean_text(v: &str, max: usize) -> String {
    let mut out = String::new();
    let mut units = 0;
    for c in v.chars() {
        if matches!(c,
            '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}' | '\u{feff}')
        {
            continue;
        }
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    out
}

/// [`clean_text`] with the label cap.
pub fn clean_label(v: &str) -> String {
    clean_text(v, MAX_LABEL)
}

/// A JSON object whose own keys contain no prototype-poisoning names.
pub fn is_plain_record(v: &Value) -> Option<&Map<String, Value>> {
    v.as_object()
        .filter(|o| !FORBIDDEN_KEYS.iter().any(|k| o.contains_key(*k)))
}

/// `len` default values, or `None` when there is no memory for them. For buffers whose size a request
/// chooses: `vec!` would end the process.
pub(crate) fn try_filled<T: Clone + Default>(len: usize) -> Option<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).ok()?;
    out.resize(len, T::default());
    Some(out)
}

/// A buffer offset from arithmetic whose operands were already clipped to the buffer.
pub(crate) fn index(v: i64) -> usize {
    usize::try_from(v).expect("clipped to the buffer")
}

/// The longest prefix of at most `max` UTF-16 units (`slice(0, max)`), never splitting a character.
pub(crate) fn utf16_prefix(s: &str, max: usize) -> &str {
    let mut units = 0;
    let end = s.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > max
    });
    end.map_or(s, |(i, _)| &s[..i])
}

/// `String.prototype.trim`: unlike [`str::trim`] it strips U+FEFF and keeps U+0085.
pub(crate) fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/// `String.prototype.trimStart`.
pub(crate) fn js_trim_start(s: &str) -> &str {
    s.trim_start_matches(is_js_space)
}

fn is_js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

/// Growable byte sink for the encoders.
#[derive(Debug, Clone, Default)]
pub struct ByteWriter {
    buf: Vec<u8>,
}

impl ByteWriter {
    /// An empty writer with room for `capacity` bytes.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::with_capacity(capacity),
        }
    }

    /// Bytes written so far.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Nothing written yet.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// One byte.
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    /// Big-endian `u16`.
    pub fn u16be(&mut self, v: u16) {
        self.bytes(&v.to_be_bytes());
    }

    /// Little-endian `u16`.
    pub fn u16le(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }

    /// Big-endian `i16`.
    pub fn i16be(&mut self, v: i16) {
        self.bytes(&v.to_be_bytes());
    }

    /// Big-endian `u32`.
    pub fn u32be(&mut self, v: u32) {
        self.bytes(&v.to_be_bytes());
    }

    /// Big-endian `i32`.
    pub fn i32be(&mut self, v: i32) {
        self.bytes(&v.to_be_bytes());
    }

    /// Big-endian `u64`.
    pub fn u64be(&mut self, v: u64) {
        self.bytes(&v.to_be_bytes());
    }

    /// Raw bytes.
    pub fn bytes(&mut self, b: &[u8]) {
        self.buf.extend_from_slice(b);
    }

    /// The low byte of every UTF-16 unit of `s`, as the TypeScript writes it.
    pub fn ascii(&mut self, s: &str) {
        self.buf
            .extend(s.encode_utf16().map(|u| u.to_le_bytes()[0]));
    }

    /// Overwrites a big-endian `u32` at an earlier offset (length back-patching).
    ///
    /// # Panics
    ///
    /// When `at + 4` is past the bytes written.
    pub fn patch_u32be(&mut self, at: usize, v: u32) {
        self.buf[at..at + 4].copy_from_slice(&v.to_be_bytes());
    }

    /// Overwrites a big-endian `u64` at an earlier offset.
    ///
    /// # Panics
    ///
    /// When `at + 8` is past the bytes written.
    pub fn patch_u64be(&mut self, at: usize, v: u64) {
        self.buf[at..at + 8].copy_from_slice(&v.to_be_bytes());
    }

    /// The bytes written.
    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    /// Takes the bytes.
    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}
