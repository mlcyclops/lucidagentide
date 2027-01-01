// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The strict image data URL primitives (port of `desktop/renderer/image_data_url.ts`), shared
//! by pasted attachments and chat images.
//!
//! Only `image/(png|jpeg|jpg|webp|gif)`, base64 and the base64 alphabet are accepted, so an
//! attacker-controlled string cannot carry quotes or markup. SVG is excluded (script).

use std::fmt;

use crate::jsnode::js_trim;

/// The mime types accepted, normalized.
pub const ALLOWED_IMAGE_MIME: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// Whether `mime` is in [`ALLOWED_IMAGE_MIME`], ignoring case.
pub fn is_allowed_image_mime(mime: &str) -> bool {
    ALLOWED_IMAGE_MIME
        .iter()
        .any(|allowed| mime.eq_ignore_ascii_case(allowed))
}

/// A validated image data URL, borrowing its payload.
#[derive(Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain record mirrored from the TS return type"
)]
pub struct ImageDataUrl<'a> {
    /// The normalized mime type (`image/jpg` reads as `image/jpeg`).
    pub mime_type: &'static str,
    /// The payload, without the `data:...;base64,` prefix.
    pub base64: &'a str,
}

/// The payload is user content: only its length is printed.
impl fmt::Debug for ImageDataUrl<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageDataUrl")
            .field("mime_type", &self.mime_type)
            .field("base64_len", &self.base64.len())
            .finish()
    }
}

/// `s` without `prefix`, matched ignoring ASCII case.
fn strip_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.split_at_checked(prefix.len())
        .filter(|(head, _)| head.eq_ignore_ascii_case(prefix))
        .map(|(_, rest)| rest)
}

/// Parses and validates an image data URL; `None` for a non-image or malformed one.
pub fn parse_image_data_url(data_url: &str) -> Option<ImageDataUrl<'_>> {
    let (mime, rest) = strip_ci(js_trim(data_url), "data:")?.split_once(';')?;
    let base64 = strip_ci(rest, "base64,")?;
    let mime_type = if mime.eq_ignore_ascii_case("image/jpg") {
        "image/jpeg"
    } else {
        ALLOWED_IMAGE_MIME
            .into_iter()
            .find(|allowed| mime.eq_ignore_ascii_case(allowed))?
    };
    let alphabet = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    (!base64.is_empty() && base64.bytes().all(alphabet))
        .then_some(ImageDataUrl { mime_type, base64 })
}

/// The approximate decoded size of a base64 payload (4 chars to 3 bytes, minus padding).
pub fn base64_bytes(b64: &str) -> usize {
    let units = if b64.is_ascii() {
        b64.len()
    } else {
        b64.encode_utf16().count()
    };
    let pad = if b64.ends_with("==") {
        2
    } else {
        usize::from(b64.ends_with('='))
    };
    (units.saturating_mul(3) / 4).saturating_sub(pad)
}
