// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-VISION.1 (ADR-0136): pasted or dropped image attachments for the composer, pure. A pasted
//! screenshot becomes an [`Attachment`] (a validated image data URL) shown as a thumbnail above the
//! composer, and only on Send travels to omp as an image content block. Port of
//! `desktop/renderer/composer_attachments.ts`; the HTML thumb strip is replaced by [`thumb_tip`] and
//! [`REMOVE_IMAGE_LABEL`] for the egui strip.

use std::fmt;

use crate::areas::chat::images::{base64_bytes, parse_image_data_url};

/// One staged image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Stable id within the composer.
    pub id: String,
    /// The validated image data URL.
    pub data_url: String,
    /// Normalized mime type.
    pub mime_type: String,
    /// The file name, if any (trimmed, never empty).
    pub name: Option<String>,
    /// Approximate decoded size.
    pub bytes: usize,
}

/// The omp/ACP image content block (`{type:"image", data, mimeType}`); `data` is base64 without prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageBlock {
    /// Base64 payload.
    pub data: String,
    /// Normalized mime type.
    pub mime_type: String,
}

/// Images per message.
pub const MAX_ATTACHMENTS: usize = 6;
/// Decoded byte cap per image (12 MB).
pub const MAX_ATTACHMENT_BYTES: usize = 12 * 1024 * 1024;

/// Tooltip and accessible name of a thumb's remove button.
pub const REMOVE_IMAGE_LABEL: &str = "Remove image";

/// Why an image was not attached. `Display` is the user-facing reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum AttachRefusal {
    /// Not a PNG/JPEG/WebP/GIF data URL.
    NotImage,
    /// [`MAX_ATTACHMENTS`] already staged.
    TooMany,
    /// Over [`MAX_ATTACHMENT_BYTES`].
    TooLarge,
}

impl fmt::Display for AttachRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotImage => f.write_str("only PNG, JPEG, WebP or GIF images can be attached"),
            Self::TooMany => write!(f, "up to {MAX_ATTACHMENTS} images per message"),
            Self::TooLarge => write!(
                f,
                "each image must be under {} MB",
                MAX_ATTACHMENT_BYTES / 1024 / 1024
            ),
        }
    }
}

impl std::error::Error for AttachRefusal {}

/// The omp image block for a data URL; `None` for a bad or non-image URL.
#[must_use]
pub fn data_url_to_image_block(data_url: &str) -> Option<ImageBlock> {
    parse_image_data_url(data_url).map(|p| ImageBlock {
        data: p.base64.to_owned(),
        mime_type: p.mime_type.to_owned(),
    })
}

/// Validate a candidate against the type, count and size limits (in that order) and build an
/// [`Attachment`].
///
/// # Errors
/// The first limit the candidate breaks.
pub fn accept_attachment(
    existing: &[Attachment],
    data_url: &str,
    id: &str,
    name: Option<&str>,
) -> Result<Attachment, AttachRefusal> {
    let p = parse_image_data_url(data_url).ok_or(AttachRefusal::NotImage)?;
    if existing.len() >= MAX_ATTACHMENTS {
        return Err(AttachRefusal::TooMany);
    }
    let bytes = base64_bytes(p.base64);
    if bytes > MAX_ATTACHMENT_BYTES {
        return Err(AttachRefusal::TooLarge);
    }
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    // Quirk kept: the stored data_url is the caller's original string, not the re-serialized one.
    Ok(Attachment {
        id: id.to_owned(),
        data_url: data_url.to_owned(),
        mime_type: p.mime_type.to_owned(),
        name,
        bytes,
    })
}

/// The image blocks for the prompt payload, dropping any that fail to parse.
#[must_use]
pub fn prompt_image_blocks(attachments: &[Attachment]) -> Vec<ImageBlock> {
    attachments
        .iter()
        .filter_map(|a| data_url_to_image_block(&a.data_url))
        .collect()
}

/// A thumb's tooltip: its file name, or "pasted image".
#[must_use]
pub fn thumb_tip(a: &Attachment) -> &str {
    a.name
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or("pasted image")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";

    fn att(id: &str, data_url: &str) -> Attachment {
        Attachment {
            id: id.into(),
            data_url: data_url.into(),
            mime_type: "image/png".into(),
            name: None,
            bytes: 12,
        }
    }

    #[test]
    fn image_block_strips_prefix() {
        assert_eq!(
            data_url_to_image_block(PNG),
            Some(ImageBlock {
                data: "iVBORw0KGgoAAAANSUhEUg==".into(),
                mime_type: "image/png".into()
            })
        );
        assert_eq!(data_url_to_image_block("nope"), None);
    }

    #[test]
    fn prompt_blocks_drop_bad() {
        let blocks = prompt_image_blocks(&[att("att_1", PNG), att("att_2", "bad")]);
        assert_eq!(
            blocks,
            vec![ImageBlock {
                data: "iVBORw0KGgoAAAANSUhEUg==".into(),
                mime_type: "image/png".into()
            }]
        );
    }

    #[test]
    fn accepts_valid_image() {
        let a = accept_attachment(&[], PNG, "att_1", Some(" shot.png ")).expect("ok");
        assert_eq!(
            (a.id.as_str(), a.mime_type.as_str(), a.name.as_deref()),
            ("att_1", "image/png", Some("shot.png"))
        );
        assert_eq!(
            accept_attachment(&[], PNG, "x", Some("  ")).map(|a| a.name),
            Ok(None)
        );
    }

    #[test]
    fn rejects_limits() {
        assert_eq!(
            accept_attachment(&[], "data:text/plain;base64,QUJD", "x", None),
            Err(AttachRefusal::NotImage)
        );
        let full: Vec<_> = (0..MAX_ATTACHMENTS)
            .map(|i| att(&format!("att_{i}"), PNG))
            .collect();
        let e = accept_attachment(&full, PNG, "att_extra", None).expect_err("full");
        assert!(e.to_string().contains(&format!("{MAX_ATTACHMENTS} images")));
        let big = format!(
            "data:image/png;base64,{}",
            "A".repeat((MAX_ATTACHMENT_BYTES + 1_000_000) * 4 / 3 + 1)
        );
        let e = accept_attachment(&[], &big, "att_big", None).expect_err("big");
        assert_eq!(e.to_string(), "each image must be under 12 MB");
    }

    #[test]
    fn thumb_tip_names_file() {
        let mut a = att("a", PNG);
        assert_eq!(thumb_tip(&a), "pasted image");
        a.name = Some("a|b.png".into());
        assert_eq!(thumb_tip(&a), "a|b.png");
    }
}
