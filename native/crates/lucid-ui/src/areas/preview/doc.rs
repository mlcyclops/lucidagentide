// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a typed target is, and what the engine's `/api/preview/file` answer turns into on screen.

use std::fmt::Write as _;

use base64::Engine as _;
use egui::ColorImage;
use egui::epaint::textures::TextureOptions;
use lucid_api::workspace::PreviewFile;
use lucid_ui_kit::markdown;
use lucid_webview::views::Source;
use serde_json::Value;

/// `MAX_DOC_TEXT` (`preview_inline.ts`), in the UTF-16 units `String.length` counts.
const MAX_DOC_TEXT: usize = 1024 * 1024;

/// The sampling of a preview picture.
pub(super) const PICTURE_SAMPLING: TextureOptions = TextureOptions::LINEAR;

/// Not a local file and not a web address (`resolvePreview`).
pub(super) const BLOCKED: &str = "Can't preview that - not a local file or http(s) URL.";
/// A web address: only a web view can show it.
pub(super) const REMOTE: &str = "Remote pages need the web view, which is not in this build yet.";

/// What a typed target is.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// A local path or `file://` URL, to ask the engine for.
    Local,
    /// An `http(s)` URL.
    Remote,
    /// Anything else.
    Blocked,
}

/// `isLocalFileTarget` (`egress_policy.ts`): only `file://` or a clearly absolute path.
pub(super) fn classify(t: &str) -> Target {
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("file://") {
        return Target::Local;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Target::Remote;
    }
    let b = t.as_bytes();
    let drive =
        b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    if drive
        || t.starts_with('/')
        || t.starts_with("\\\\")
        || t.starts_with("~/")
        || t.starts_with("~\\")
    {
        Target::Local
    } else {
        Target::Blocked
    }
}

/// The header name of a local target (`resolvePreview`'s `label`).
pub(super) fn label(t: &str) -> &str {
    let path = if t.len() >= 7 && t.as_bytes()[..7].eq_ignore_ascii_case(b"file://") {
        &t[7..]
    } else {
        t
    };
    path.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(t)
}

/// A loaded preview, before its texture exists.
#[derive(Debug)]
pub(super) enum Loaded {
    Markdown(markdown::Doc),
    /// Source text in pieces of whole lines, so only the pieces on screen are laid out.
    Text(Vec<String>),
    Image(ColorImage),
    /// For the web view.
    Page(Source),
    /// Nothing to render; says why.
    Message(String),
}

/// The engine's answer for a PDF.
pub(super) fn pdf(body: &str) -> Loaded {
    let file = match file(body) {
        Ok(file) => file,
        Err(why) => return why,
    };
    let bytes = file.bytes.unwrap_or_default();
    match base64::engine::general_purpose::STANDARD.decode(bytes) {
        Ok(body) if !body.is_empty() => Loaded::Page(Source::Document {
            mime: "application/pdf",
            body,
            sandbox: None,
        }),
        _ => failed("the PDF data is damaged"),
    }
}

/// A local target as the path the system knows: `file://` addresses are decoded.
pub(super) fn file_path(target: &str) -> String {
    url::Url::parse(target)
        .ok()
        .filter(|u| u.scheme() == "file")
        .and_then(|u| u.to_file_path().ok())
        .map_or_else(|| target.to_owned(), |p| p.to_string_lossy().into_owned())
}

fn failed(reason: &str) -> Loaded {
    Loaded::Message(format!("Can't preview this file - {reason}."))
}

/// The file in the engine's reply body, or why there is none.
fn file(body: &str) -> Result<PreviewFile, Loaded> {
    let unreadable = || failed("the engine answered with something unreadable");
    let mut reply = serde_json::from_str::<Value>(body).map_err(|_| unreadable())?;
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        let why = reply.get("error").and_then(Value::as_str);
        return Err(failed(why.unwrap_or("the engine refused it")));
    }
    let data = reply.get_mut("data").map(Value::take).unwrap_or_default();
    serde_json::from_value(data).map_err(|_| unreadable())
}

/// The engine's reply body. `max_side` is the largest texture the GPU takes.
pub(super) fn load(body: &str, max_side: usize) -> Loaded {
    let file = match file(body) {
        Ok(file) => file,
        Err(why) => return why,
    };
    let web = |what: &str| {
        Loaded::Message(format!(
            "{} is {what}. It needs the web view, which is not in this build yet.",
            file.label
        ))
    };
    match file.kind.as_str() {
        "markdown" => Loaded::Markdown(markdown::parse_document(&truncated(file.html))),
        "text" => Loaded::Text(pieces(&truncated(file.html))),
        "image" => image(file.bytes.as_deref().unwrap_or_default(), max_side),
        "html" => web("a web page"),
        "svg" => web("a vector drawing"),
        "pdf" => web("a PDF"),
        _ => failed("this kind of file is not supported here"),
    }
}

/// Lines in one piece of source text.
const PIECE_LINES: usize = 100;

/// Splits `text` after every [`PIECE_LINES`]th newline, dropping that newline.
// ponytail: a single enormous line stays one piece; split inside lines if one ever stalls a frame.
fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    for (end, _) in text
        .match_indices('\n')
        .skip(PIECE_LINES - 1)
        .step_by(PIECE_LINES)
    {
        out.push(text[start..end].to_owned());
        start = end + 1;
    }
    if start < text.len() || out.is_empty() {
        out.push(text[start..].to_owned());
    }
    out
}

/// Cuts text over [`MAX_DOC_TEXT`] and says so (`previewTextDocument`).
fn truncated(mut text: String) -> String {
    // A UTF-16 length never exceeds the UTF-8 length.
    if text.len() <= MAX_DOC_TEXT {
        return text;
    }
    let mut units = 0;
    let mut cut = None;
    for (i, c) in text.char_indices() {
        if cut.is_none() && units + c.len_utf16() > MAX_DOC_TEXT {
            cut = Some(i);
        }
        units += c.len_utf16();
    }
    if let Some(cut) = cut {
        text.truncate(cut);
        let kb = |n: usize| (n + 512) / 1024;
        // Writing to a `String` cannot fail.
        _ = write!(
            text,
            "\n\n[truncated at {} KB of {} KB]",
            kb(MAX_DOC_TEXT),
            kb(units)
        );
    }
    text
}

/// Decodes a picture (the first frame of an animation), shrunk to fit a texture.
fn image(base64: &str, max_side: usize) -> Loaded {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(base64) else {
        return failed("the image data is damaged");
    };
    // `load_from_memory` keeps the decoder's default allocation limit.
    let Ok(mut picture) = image::load_from_memory(&bytes) else {
        return failed("this image can't be decoded here");
    };
    let side = u32::try_from(max_side).unwrap_or(u32::MAX);
    if picture.width() > side || picture.height() > side {
        picture = picture.thumbnail(side, side);
    }
    let rgba = picture.into_rgba8();
    let (w, h) = rgba.dimensions();
    let dims = [w, h].map(|n| usize::try_from(n).unwrap_or_default());
    Loaded::Image(ColorImage::from_rgba_unmultiplied(dims, rgba.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_classified_like_the_original() {
        for t in [
            "/a/b.md",
            "C:\\a.md",
            "c:/a.md",
            "\\\\srv\\a.md",
            "~/a.md",
            "FILE:///a.md",
        ] {
            assert_eq!(classify(t), Target::Local, "{t}");
        }
        assert_eq!(classify("https://example.com"), Target::Remote);
        for t in [
            "a.md",
            "example.com",
            "ftp://x/a.md",
            "javascript:alert(1)",
            "é:/x",
        ] {
            assert_eq!(classify(t), Target::Blocked, "{t}");
        }
        assert_eq!(label("file:///home/n/My Docs/a.md"), "a.md");
        assert_eq!(label("C:\\x\\b.log"), "b.log");
    }

    #[test]
    fn text_pieces_join_back_to_the_text() {
        for text in ["", "a", "x\n".repeat(250).as_str(), &"y\n".repeat(100)] {
            let joined = pieces(text).join("\n");
            assert_eq!(
                joined,
                text.strip_suffix('\n')
                    .filter(|_| text.lines().count() % PIECE_LINES == 0)
                    .unwrap_or(text)
            );
        }
        assert_eq!(pieces(&"x\n".repeat(250)).len(), 3);
    }

    #[test]
    fn long_text_is_cut_at_a_megabyte_with_a_note() {
        let exact = "a".repeat(MAX_DOC_TEXT);
        assert_eq!(truncated(exact.clone()), exact);
        // Two bytes each, one UTF-16 unit each: under the limit although over it in bytes.
        let wide = "é".repeat(MAX_DOC_TEXT);
        assert_eq!(truncated(wide.clone()), wide);
        let cut = truncated("a".repeat(3 * MAX_DOC_TEXT));
        assert!(cut.ends_with("\n\n[truncated at 1024 KB of 3072 KB]"));
        assert_eq!(cut.find('\n'), Some(MAX_DOC_TEXT));
    }
}
