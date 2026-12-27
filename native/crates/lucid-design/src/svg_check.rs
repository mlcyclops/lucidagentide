// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Conservative SVG scanner run before any SVG artifact is stored (`svg_check.ts`).
//!
//! This is not a sanitizer and rewrites nothing: it passes a document or refuses it with a reason. It is
//! stricter than SVG needs, because a false refusal costs a re-export while a false pass is stored XSS.
//! Linear scans only: no regex, no DOM, no entity expansion.
//!
//! Refused: `<script>`, `<foreignObject>` and other embedding elements; `on*` attributes;
//! `javascript:`/`vbscript:`/`data:text/html` (also when split by whitespace or control characters); any
//! `data:` URL but base64 PNG/JPEG/GIF/WebP; `href`/`src` that is not a local `#fragment` or such an image;
//! `xmlns` values other than SVG, `XLink` and XML; `<!DOCTYPE>`, `<!ENTITY>`, CDATA and every markup
//! declaration; processing instructions but a leading `<?xml ...?>`; `@import`; `url(` not followed by
//! `#`; CSS escapes and `expression()`/behavior in styles; numeric character references to ASCII; entities
//! but the five XML ones; SMIL `attributeName` targeting `href`; unquoted or valueless attributes;
//! documents over 20 MB.
//!
//! The input is a `&str`: a caller holding bytes decodes them strictly and refuses invalid UTF-8, as the
//! engine's `TextDecoder("utf-8", { fatal: true })` does.

use crate::util::{js_trim_start, utf16_prefix};

/// Largest document looked at, in UTF-8 bytes.
pub const SVG_MAX_BYTES: usize = 20 * 1024 * 1024;

const REFUSED_ELEMENTS: [&str; 20] = [
    "script",
    "foreignobject",
    "iframe",
    "embed",
    "object",
    "applet",
    "frame",
    "frameset",
    "handler",
    "listener",
    "html",
    "body",
    "head",
    "meta",
    "link",
    "base",
    "audio",
    "video",
    "canvas",
    "portal",
];
const ALLOWED_NAMESPACES: [&str; 3] = [
    "http://www.w3.org/2000/svg",
    "http://www.w3.org/1999/xlink",
    "http://www.w3.org/xml/1998/namespace",
];
const IMAGE_DATA_PREFIXES: [&str; 4] = [
    "data:image/png;base64,",
    "data:image/jpeg;base64,",
    "data:image/gif;base64,",
    "data:image/webp;base64,",
];
const XML_ENTITIES: [&str; 5] = ["amp", "lt", "gt", "quot", "apos"];
const SCRIPT_TOKENS: [&str; 9] = [
    "javascript:",
    "vbscript:",
    "livescript:",
    "data:text/html",
    "data:application/",
    "@import",
    "expression(",
    "-moz-binding",
    "behavior:",
];

/// Why an SVG was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Unsafe(String);

fn refuse<T>(why: impl Into<String>) -> Result<T, Unsafe> {
    Err(Unsafe(why.into()))
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r')
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b':' | b'_' | b'.' | b'-')
}

/// The text without U+0000..U+0020, so `java\tscript:` and `url (` cannot slip through.
fn squeeze(s: &str) -> String {
    s.chars().filter(|&c| c > ' ').collect()
}

/// Only the five XML entities and numeric references to non-ASCII.
fn check_references(lower: &str) -> Result<(), Unsafe> {
    for (i, _) in lower.match_indices('&') {
        let rest = &lower[i + 1..];
        // The `;` is at most 40 UTF-16 units after the `&`.
        let mut units = 0;
        let body = rest
            .char_indices()
            .find_map(|(at, c)| {
                units += c.len_utf16();
                (c == ';' || units >= 40).then_some((at, c))
            })
            .filter(|&(_, c)| c == ';' && units <= 40)
            .map(|(at, _)| &rest[..at]);
        let Some(body) = body else {
            return refuse("bare '&' or overlong reference");
        };
        if let Some(number) = body.strip_prefix('#') {
            let (digits, radix) = number
                .strip_prefix('x')
                .map_or((number, 10), |hex| (hex, 16));
            let code = digits.chars().try_fold(0_u32, |code, c| {
                c.to_digit(radix)
                    .map(|d| code.saturating_mul(radix).saturating_add(d))
            });
            match code {
                Some(code) if !digits.is_empty() => {
                    if code < 0x80 {
                        return refuse("numeric character reference to ASCII (obfuscation)");
                    }
                }
                _ => return refuse("malformed character reference"),
            }
        } else if !XML_ENTITIES.contains(&body) {
            return refuse(format!(
                "entity &{}; is not one of the XML predefined entities",
                utf16_prefix(body, 20)
            ));
        }
    }
    Ok(())
}

fn check_squeezed(lower: &str) -> Result<(), Unsafe> {
    let text = squeeze(lower);
    if let Some(token) = SCRIPT_TOKENS.iter().find(|t| text.contains(*t)) {
        return refuse(format!("forbidden token {token}"));
    }
    for (i, _) in text.match_indices("url(") {
        let target = &text[i + 4..];
        let target = target.strip_prefix(['\'', '"']).unwrap_or(target);
        if !target.starts_with('#') {
            return refuse("url( must reference a local #fragment");
        }
    }
    for (i, _) in text.match_indices("data:") {
        if !IMAGE_DATA_PREFIXES.iter().any(|p| text[i..].starts_with(p)) {
            return refuse("data: URL other than a base64 PNG/JPEG/GIF/WebP image");
        }
    }
    Ok(())
}

/// `name` is made of name characters, so it is ASCII; `value` is lowercased.
fn check_attribute(name: &str, value: &str) -> Result<(), Unsafe> {
    let local = name.rsplit(':').next().unwrap_or(name);
    if local.starts_with("on") {
        return refuse(format!(
            "event handler attribute {}",
            utf16_prefix(name, 40)
        ));
    }
    if name == "xml:base" {
        return refuse("xml:base is not allowed");
    }
    let squeezed = squeeze(value);
    let v = squeezed.as_str();
    if name == "xmlns" || name.starts_with("xmlns:") {
        if !ALLOWED_NAMESPACES.contains(&v) {
            return refuse(format!("namespace {} is not allowed", utf16_prefix(v, 60)));
        }
        return Ok(());
    }
    if local == "href" || local == "src" {
        if v.starts_with('#') || IMAGE_DATA_PREFIXES.iter().any(|p| v.starts_with(p)) {
            return Ok(());
        }
        return refuse(format!(
            "{name} must be a local #fragment or a base64 image data URL"
        ));
    }
    if local == "attributename" && v.ends_with("href") {
        return refuse("animation targeting href is not allowed");
    }
    if local == "style" && value.contains('\\') {
        return refuse("CSS escapes are not allowed in style attributes");
    }
    Ok(())
}

/// The first index at or after `from` where `keep` fails.
fn skip(bytes: &[u8], from: usize, keep: fn(u8) -> bool) -> usize {
    bytes[from..]
        .iter()
        .position(|&c| !keep(c))
        .map_or(bytes.len(), |n| from + n)
}

fn find(text: &str, from: usize, what: &str) -> Option<usize> {
    text.get(from..)?.find(what).map(|i| from + i)
}

/// Reads the attributes from `at` to the end of a start tag. Returns where it ends and whether it closed
/// itself. Every index it stops at is an ASCII byte or the start of a character.
fn attributes(lower: &str, mut at: usize) -> Result<(usize, bool), Unsafe> {
    let bytes = lower.as_bytes();
    loop {
        at = skip(bytes, at, is_ws);
        match bytes.get(at) {
            None => return refuse("unterminated tag"),
            Some(b'>') => return Ok((at + 1, false)),
            Some(b'/') => {
                return match bytes.get(at + 1) {
                    Some(b'>') => Ok((at + 2, true)),
                    _ => refuse("malformed tag"),
                };
            }
            Some(_) => {}
        }
        let end = skip(bytes, at, is_name_char);
        let name = &lower[at..end];
        if name.is_empty() {
            return refuse("malformed attribute");
        }
        at = skip(bytes, end, is_ws);
        if bytes.get(at) != Some(&b'=') {
            return refuse(format!("attribute {} has no value", utf16_prefix(name, 40)));
        }
        at = skip(bytes, at + 1, is_ws);
        let quote = match bytes.get(at) {
            Some(b'"') => "\"",
            Some(b'\'') => "'",
            _ => {
                return refuse(format!(
                    "attribute {} must be quoted",
                    utf16_prefix(name, 40)
                ));
            }
        };
        let Some(close) = find(lower, at + 1, quote) else {
            return refuse("unterminated attribute value");
        };
        check_attribute(name, &lower[at + 1..close])?;
        at = close + 1;
    }
}

/// Tag scanner over the ASCII-lowercased text.
fn check_markup(lower: &str) -> Result<(), Unsafe> {
    let bytes = lower.as_bytes();
    let mut at = 0;
    let mut saw_markup = false;
    while let Some(lt) = find(lower, at, "<") {
        let next = bytes.get(lt + 1);
        if lower[lt..].starts_with("<!--") {
            let Some(end) = find(lower, lt + 4, "-->") else {
                return refuse("unterminated comment");
            };
            at = end + 3;
            continue;
        }
        match next {
            Some(b'!') => {
                return refuse("markup declarations (DOCTYPE, ENTITY, CDATA) are not allowed");
            }
            Some(b'?') => {
                let declares = lower[lt..].starts_with("<?xml")
                    && bytes.get(lt + 5).copied().is_some_and(is_ws);
                if saw_markup || !declares {
                    return refuse(
                        "processing instructions other than a leading <?xml?> are not allowed",
                    );
                }
                let Some(end) = find(lower, lt + 5, "?>") else {
                    return refuse("unterminated XML declaration");
                };
                saw_markup = true;
                at = end + 2;
                continue;
            }
            _ => {}
        }
        saw_markup = true;
        if next == Some(&b'/') {
            let Some(end) = find(lower, lt + 2, ">") else {
                return refuse("unterminated end tag");
            };
            at = end + 1;
            continue;
        }
        let end = skip(bytes, lt + 1, is_name_char);
        let tag = &lower[lt + 1..end];
        if tag.is_empty() {
            return refuse("malformed tag");
        }
        let local = tag.rsplit(':').next().unwrap_or(tag);
        if REFUSED_ELEMENTS.contains(&local) {
            return refuse(format!(
                "element <{}> is not allowed",
                utf16_prefix(tag, 40)
            ));
        }
        let (after, self_closing) = attributes(lower, end)?;
        if local == "style" && !self_closing {
            let Some(close) = find(lower, after, "</") else {
                return refuse("unterminated <style>");
            };
            let css = &lower[after..close];
            if css.contains('\\') {
                return refuse("CSS escapes are not allowed in <style>");
            }
            if css.contains('<') {
                return refuse("markup inside <style> is not allowed");
            }
        }
        at = after;
    }
    Ok(())
}

/// Passes or refuses an SVG document before it is stored.
///
/// # Errors
///
/// Anything outside the subset the module docs describe.
pub fn svg_safety_check(text: &str) -> Result<(), Unsafe> {
    if text.len() > SVG_MAX_BYTES {
        return refuse("larger than 20 MB");
    }
    if text.contains('\0') {
        return refuse("NUL character");
    }
    // ASCII-only lowercasing keeps every index aligned with the input.
    let lower = text.to_ascii_lowercase();
    let body = lower.strip_prefix('\u{feff}').unwrap_or(&lower);
    let trimmed = js_trim_start(body);
    if !trimmed.starts_with('<') {
        return refuse("does not start with markup");
    }
    if !trimmed.contains("<svg") {
        return refuse("no <svg> element");
    }
    check_references(body)?;
    check_squeezed(body)?;
    check_markup(trimmed)
}
