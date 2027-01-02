// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/preview/serve`: the document the preview frame loads, as `desktop/preview_serve.ts` answers it with
//! `preview_inline.ts` and `preview_bridge.ts`. The frame has no network, so a page's own files are folded into it and
//! what points elsewhere is named in a banner. The scripts it carries are copies of the TypeScript ones
//! (`bun tools/gen_preview_frame.ts`). A markdown file goes on to the TypeScript engine, which renders it with `marked`.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hyper::body::Bytes;
use hyper::{StatusCode, header};
use lucid_features::image_edit::inside_dir;
use lucid_session::util::js_trim;
use lucid_workspace::fsread::read_bytes;
use regex::{Captures, Regex};

use super::{Kind, UNREADABLE, kind_of, mime_of, previewable};
use crate::local::Outcome;

const SHIM: &str = include_str!("shim.js");
const BRIDGE: &str = include_str!("bridge.js");
const ZOOM: &str = include_str!("zoom.js");

const CSP: &str = "default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' blob:; style-src 'unsafe-inline'; img-src data: blob:; media-src data: blob:; font-src data:; worker-src blob:; connect-src 'none'; form-action 'none'; base-uri 'none'";
const HTML: &str = "text/html; charset=utf-8";

/// One asset folded into a page, and all of them together.
const MAX_ASSET: u64 = 2 * 1024 * 1024;
const MAX_ASSETS: u64 = 12 * 1024 * 1024;
const MAX_IFRAME_DEPTH: u8 = 2;
/// How much of a text file a wrapped preview shows, in UTF-16 units as the TypeScript engine counts.
const MAX_DOC_TEXT: usize = 1024 * 1024;

const ASK_MENU: &str = "<script>addEventListener('contextmenu',function(e){e.preventDefault();try{parent.postMessage({__lucid:'preview-image-menu',x:e.clientX,y:e.clientY},'*')}catch(_){}},true)</script>";

const PRE_CSS: &str = "body{margin:0;background:#0b0b10;color:#d8dbe4}pre{margin:0;padding:16px 20px;white-space:pre-wrap;overflow-wrap:anywhere;font:13px/1.6 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}";

macro_rules! regex {
    ($pattern:expr) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).expect("a pattern"));
        &*RE
    }};
}

/// The document of `target`, the trimmed `path` of the request. `ask_images` is where Ask Lucid's edited images are.
pub(super) fn serve(target: &str, ask_images: &Path) -> Outcome {
    let (kind, path) = match previewable(target) {
        Ok(found) => found,
        Err(why) => return refused(why),
    };
    if kind == Kind::Markdown {
        return Outcome::Pass;
    }
    let bytes = match read_bytes(&path, kind.cap()) {
        Ok(bytes) => Bytes::from(bytes),
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => return refused(&kind.too_large()),
        Err(_) => return refused(UNREADABLE),
    };
    let shown = path.to_string_lossy();
    match kind {
        Kind::Pdf => file(mime_of(&shown), bytes),
        Kind::Image => {
            let menu = if inside_dir(ask_images, &path) {
                ASK_MENU
            } else {
                ""
            };
            let page = format!(
                "<!doctype html><html><head><meta charset=\"utf-8\"><title>Preview image</title><style>html,body{{margin:0;min-height:100%;background:#fff}}img{{display:block;max-width:100%;height:auto}}</style></head><body><img alt=\"Preview image\" src=\"data:{};base64,{}\">{menu}</body></html>",
                mime_of(&shown),
                STANDARD.encode(bytes),
            );
            file(HTML, zoom(&page).into())
        }
        Kind::Svg => file(
            mime_of(&shown),
            zoom_svg(&String::from_utf8_lossy(&bytes)).into(),
        ),
        Kind::Html => {
            let text = String::from_utf8_lossy(&bytes);
            let folder = path.parent().unwrap_or(&path);
            let body = inlined(&text, folder, &mut { MAX_ASSETS }, 0);
            let body = banner(&bridge(&shim(&body)));
            file(HTML, zoom(&body).into())
        }
        Kind::Text | Kind::Markdown => {
            let name = shown
                .rsplit(['/', '\\'])
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or(&shown);
            let body = text_document(&String::from_utf8_lossy(&bytes), name);
            file(HTML, zoom(&body).into())
        }
    }
}

fn file(content_type: &str, body: Bytes) -> Outcome {
    Outcome::File {
        status: StatusCode::OK,
        headers: vec![
            (header::CONTENT_TYPE, content_type.to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::CONTENT_SECURITY_POLICY, CSP.to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        body,
    }
}

/// A failed preview is a page that says so, with 200: a frame shows the browser's own page for anything else.
fn refused(why: &str) -> Outcome {
    let safe = why
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    file(
        HTML,
        format!("<!doctype html><meta charset=\"utf-8\"><body style=\"margin:0;font:14px system-ui;color:#9aa;background:#0b0b10;padding:1.25rem\">Can't preview this file - {safe}.</body>").into(),
    )
}

/// `htmlEscape`.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The first `units` UTF-16 units of `text`, as a string cut there reaches the window: half a character that the cut
/// leaves arrives as U+FFFD. The second part is that mark, or nothing.
fn first_units(text: &str, units: usize) -> (&str, &'static str) {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        seen += c.len_utf16();
        if seen > units {
            let half = if seen - c.len_utf16() < units {
                "\u{fffd}"
            } else {
                ""
            };
            return (&text[..at], half);
        }
    }
    (text, "")
}

fn text_document(text: &str, label: &str) -> String {
    let (shown, half) = first_units(text, MAX_DOC_TEXT);
    let cut = if shown.len() < text.len() {
        let kb = |units: usize| (units + 512) / 1024;
        format!(
            "\n\n[truncated at {} KB of {} KB]",
            kb(MAX_DOC_TEXT),
            kb(text.encode_utf16().count())
        )
    } else {
        String::new()
    };
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{PRE_CSS}</style></head><body><pre>{}{half}{cut}</pre></body></html>",
        escaped(label),
        escaped(shown),
    )
}

/// `text` with `insert` put in at the byte `at`.
fn put(text: &str, at: usize, insert: &str) -> String {
    let (before, after) = text.split_at(at);
    [before, insert, after].concat()
}

/// The early script, first in the document.
fn shim(html: &str) -> String {
    let found = regex!("(?i-u:<head)[^>]*>")
        .find(html)
        .or_else(|| regex!("(?i-u:<html)[^>]*>").find(html));
    put(
        html,
        found.map_or(0, |m| m.end()),
        &format!("<script>{SHIM}</script>"),
    )
}

/// `text` with `tag` before the last `close`, or at its end.
fn before_last(text: &str, close: &str, tag: &str) -> String {
    let at = text.to_ascii_lowercase().rfind(close).unwrap_or(text.len());
    put(text, at, tag)
}

fn bridge(html: &str) -> String {
    before_last(html, "</body>", &format!("<script>{BRIDGE}</script>"))
}

fn zoom(html: &str) -> String {
    before_last(html, "</body>", &format!("<script>{ZOOM}</script>"))
}

/// An SVG stays an SVG document.
fn zoom_svg(svg: &str) -> String {
    before_last(
        svg,
        "</svg>",
        &format!("<script xmlns=\"http://www.w3.org/2000/svg\"><![CDATA[{ZOOM}]]></script>"),
    )
}

/// `resolveLocalRef`: where a reference of the page's own points, or `None` for one that is left as it is.
fn local_ref(folder: &Path, reference: &str) -> Option<PathBuf> {
    let raw = js_trim(
        js_trim(reference)
            .split(['?', '#'])
            .next()
            .unwrap_or_default(),
    );
    if raw.is_empty()
        || raw.starts_with(['/', '#', '\\'])
        || regex!("^(?i-u:[a-z][a-z0-9+.-]*):").is_match(raw)
    {
        return None;
    }
    // Joined as text: a part such as `C:x` must not replace the folder, as pushing it would on Windows.
    let mut path = folder.as_os_str().to_os_string();
    for part in raw.strip_prefix("./").unwrap_or(raw).split(['\\', '/']) {
        match part {
            ".." => return None,
            "" | "." => {}
            part => {
                path.push("/");
                path.push(part);
            }
        }
    }
    Some(path.into())
}

fn asset_mime(path: &Path) -> &'static str {
    let name = path.to_string_lossy();
    let extension = name.rsplit('.').next().unwrap_or_default();
    match extension.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "webm" => "video/webm",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
}

/// An asset within what one may take and what is left for all of them.
fn asset(path: &Path, left: &mut u64) -> Option<Vec<u8>> {
    let bytes = read_bytes(path, MAX_ASSET.min(*left)).ok()?;
    *left = left.checked_sub(u64::try_from(bytes.len()).ok()?)?;
    Some(bytes)
}

/// As [`asset`], read as text: the count is that of the text.
fn asset_text(path: &Path, left: &mut u64) -> Option<String> {
    let bytes = read_bytes(path, MAX_ASSET.min(*left)).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let len = u64::try_from(text.len()).ok()?;
    if len > MAX_ASSET {
        return None;
    }
    *left = left.checked_sub(len)?;
    Some(text)
}

fn data_uri(folder: &Path, reference: &str, left: &mut u64) -> Option<String> {
    let path = local_ref(folder, reference)?;
    let bytes = asset(&path, left)?;
    Some(format!(
        "data:{};base64,{}",
        asset_mime(&path),
        STANDARD.encode(bytes)
    ))
}

fn css_urls_inlined(css: &str, folder: &Path, left: &mut u64) -> String {
    regex!(r#"(?i-u:url)\(\s*(?:'([^'")]+)'|"([^'")]+)"|([^'")]+))\s*\)"#)
        .replace_all(css, |m: &Captures<'_>| {
            let reference = m.iter().skip(1).flatten().next().map_or("", |r| r.as_str());
            data_uri(folder, reference, left)
                .map_or_else(|| m[0].to_owned(), |data| format!("url({data})"))
        })
        .into_owned()
}

/// `inlinePreviewAssets`: the page with its own relative styles, scripts, images, fonts and frames folded in.
fn inlined(html: &str, folder: &Path, left: &mut u64, depth: u8) -> String {
    let out = regex!(r"(?i-u:<link)(?-u:\b)[^>]*>").replace_all(html, |m: &Captures<'_>| {
        let tag = &m[0];
        let sheet =
            regex!(r#"(?-u:\b)(?i-u:rel)\s*=\s*["']?[^"'>]*(?-u:\b)(?i-u:stylesheet)(?-u:\b)"#);
        let href = regex!(r#"(?-u:\b)(?i-u:href)\s*=\s*["']([^"']+)["']"#);
        sheet
            .is_match(tag)
            .then(|| href.captures(tag))
            .flatten()
            .and_then(|href| local_ref(folder, &href[1]))
            .and_then(|path| asset_text(&path, left))
            .map_or_else(
                || tag.to_owned(),
                |css| {
                    format!(
                        "<style>\n{}\n</style>",
                        css_urls_inlined(&css, folder, left)
                    )
                },
            )
    });
    let script = regex!(
        r#"(?i-u:<script)(?-u:\b)([^>]*?)(?-u:\b)(?i-u:src)\s*=\s*["']([^"']+)["']([^>]*)>\s*(?i-u:</script>)"#
    );
    let out = script.replace_all(&out, |m: &Captures<'_>| {
        let Some(code) = local_ref(folder, &m[2]).and_then(|path| asset_text(&path, left)) else {
            return m[0].to_owned();
        };
        let attributes = format!("{} {}", &m[1], &m[3]);
        let attributes = regex!(r"\s+").replace_all(&attributes, " ");
        let attributes = js_trim(&attributes);
        let gap = if attributes.is_empty() { "" } else { " " };
        // A closing tag inside the file would end the block early.
        let safe = regex!("(?i-u:</script)").replace_all(&code, r"<\/script");
        format!("<script{gap}{attributes}>\n{safe}\n</script>")
    });
    let image = regex!(r#"((?i-u:<img)(?-u:\b)[^>]*?(?-u:\b)(?i-u:src)\s*=\s*["'])([^"']+)(["'])"#);
    let out = image.replace_all(&out, |m: &Captures<'_>| {
        data_uri(folder, &m[2], left).map_or_else(
            || m[0].to_owned(),
            |data| format!("{}{data}{}", &m[1], &m[3]),
        )
    });
    let style = regex!(r"((?i-u:<style)(?-u:\b)[^>]*>)((?s:.)*?)((?i-u:</style>))");
    let out = style.replace_all(&out, |m: &Captures<'_>| {
        format!(
            "{}{}{}",
            &m[1],
            css_urls_inlined(&m[2], folder, left),
            &m[3]
        )
    });
    if depth >= MAX_IFRAME_DEPTH {
        return out.into_owned();
    }
    let frame = regex!(
        r#"((?i-u:<iframe)(?-u:\b)[^>]*?)(?-u:\b)(?i-u:src)\s*=\s*["']([^"']+)["']([^>]*>)"#
    );
    frame
        .replace_all(&out, |m: &Captures<'_>| {
            let child = local_ref(folder, &m[2])
                .filter(|path| kind_of(&path.to_string_lossy()) == Some(Kind::Html))
                .and_then(|path| Some((asset_text(&path, left)?, path)));
            let Some((child, path)) = child else {
                return m[0].to_owned();
            };
            let inner = inlined(&child, path.parent().unwrap_or(folder), left, depth + 1);
            let inner = inner.replace('&', "&amp;").replace('"', "&quot;");
            format!("{} srcdoc=\"{inner}\"{}", &m[1], &m[3])
        })
        .into_owned()
}

/// The kinds of reference the frame refuses, in the order they are reported.
const NOUNS: [(&str, &str); 6] = [
    ("remote script", "remote scripts"),
    ("remote stylesheet", "remote stylesheets"),
    ("remote image", "remote images"),
    ("remote font", "remote fonts"),
    ("remote iframe", "remote iframes"),
    ("network call", "network calls"),
];
const SCRIPT: usize = 0;
const STYLE: usize = 1;
const IMAGE: usize = 2;
const FONT: usize = 3;
const FRAME: usize = 4;
const FETCH: usize = 5;
const MAX_BLOCKED: usize = 20;

/// The references the frame will refuse, by kind.
#[derive(Default)]
struct Blocked([Vec<String>; 6]);

impl Blocked {
    fn add(&mut self, kind: usize, reference: &str) {
        let (start, half) = first_units(js_trim(reference), 300);
        let url = [start, half].concat();
        let remote = regex!("^(?i-u:(?:https?:)?//)").is_match(js_trim(&url));
        let bucket = &mut self.0[kind];
        if remote && bucket.len() < MAX_BLOCKED && !bucket.contains(&url) {
            bucket.push(url);
        }
    }

    /// One sentence naming what was blocked and the fix, or nothing.
    fn message(&self) -> Option<String> {
        let mut left = MAX_BLOCKED;
        let mut first = None;
        let mut parts = Vec::new();
        for (bucket, (one, many)) in self.0.iter().zip(NOUNS) {
            let n = bucket.len().min(left);
            left -= n;
            if n > 0 {
                first = first.or_else(|| bucket.first());
                parts.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
        }
        let first = first?;
        let last = parts.pop()?;
        let what = if parts.is_empty() {
            last
        } else {
            format!("{} and {last}", parts.join(", "))
        };
        Some(format!(
            "The preview frame has no network access, so it blocked {what} (first: {first}): inline that script or CSS directly into the file, or save the asset next to the file and reference it with a relative path."
        ))
    }
}

/// The value of an attribute among those of one tag, quoted or bare.
fn attribute<'a>(attributes: &'a str, pattern: &Regex) -> Option<&'a str> {
    let found = pattern.captures(attributes)?;
    found.iter().skip(1).flatten().next().map(|m| m.as_str())
}

macro_rules! attribute_pattern {
    ($name:literal) => {
        regex!(concat!(
            r"(?-u:\b)(?i-u:",
            $name,
            r#")\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#
        ))
    };
}

fn css_urls(css: &str, kind: usize, into: &mut Blocked) {
    let url = regex!(r#"(?i-u:url)\(\s*(?:'([^'")]+)'|"([^'")]+)"|([^'")]+))\s*\)"#);
    for found in url.captures_iter(css) {
        into.add(
            kind,
            found
                .iter()
                .skip(1)
                .flatten()
                .next()
                .map_or("", |r| r.as_str()),
        );
    }
}

fn blocked(html: &str) -> Blocked {
    let mut found = Blocked::default();
    let source = attribute_pattern!("src");
    let tags = regex!(r"<((?i-u:script|link|img|source|video|audio|iframe))(?-u:\b)([^>]*)>");
    for tag in tags.captures_iter(html) {
        let attributes = tag.get(2).map_or("", |m| m.as_str());
        match tag[1].to_ascii_lowercase().as_str() {
            "script" => found.add(SCRIPT, attribute(attributes, source).unwrap_or_default()),
            "iframe" => found.add(FRAME, attribute(attributes, source).unwrap_or_default()),
            "link" => {
                let rel = attribute(attributes, attribute_pattern!("rel"));
                let rel = rel.unwrap_or_default().to_lowercase();
                let href = attribute(attributes, attribute_pattern!("href")).unwrap_or_default();
                if regex!(r"(?-u:\b)stylesheet(?-u:\b)").is_match(&rel) {
                    found.add(STYLE, href);
                } else if regex!(r"(?-u:\b)modulepreload(?-u:\b)").is_match(&rel) {
                    found.add(SCRIPT, href);
                } else if regex!(r"(?-u:\b)(?:preload|prefetch)(?-u:\b)").is_match(&rel) {
                    let what = attribute(attributes, attribute_pattern!("as"));
                    match what.unwrap_or_default().to_lowercase().as_str() {
                        "font" => found.add(FONT, href),
                        "style" => found.add(STYLE, href),
                        "script" => found.add(SCRIPT, href),
                        "image" => found.add(IMAGE, href),
                        _ => {}
                    }
                }
            }
            _ => found.add(IMAGE, attribute(attributes, source).unwrap_or_default()),
        }
    }
    let styles = regex!(r"(?i-u:<style)(?-u:\b)[^>]*>((?s:.)*?)(?i-u:</style>)");
    for style in styles.captures_iter(html) {
        let face = regex!(r"(?i-u:@font-face)\s*\{[^}]*\}");
        let rest = face.replace_all(&style[1], |block: &Captures<'_>| {
            css_urls(&block[0], FONT, &mut found);
            " "
        });
        css_urls(&rest, IMAGE, &mut found);
    }
    let scripts = regex!(r"(?i-u:<script)(?-u:\b)([^>]*)>((?s:.)*?)(?i-u:</script>)");
    for script in scripts.captures_iter(html) {
        if attribute(script.get(1).map_or("", |m| m.as_str()), source)
            .is_some_and(|s| !s.is_empty())
        {
            continue;
        }
        let code = script.get(2).map_or("", |m| m.as_str());
        let fetch = regex!(
            r#"(?-u:\b)(?i-u:fetch)\s*\(\s*(?:'((?i-u:(?:https?:)?//)[^'"`]+)'|"((?i-u:(?:https?:)?//)[^'"`]+)"|`((?i-u:(?:https?:)?//)[^'"`]+)`)"#
        );
        let open = regex!(
            r#"\.(?i-u:open)\s*\(\s*(?:'(?i-u:[a-z]+)'|"(?i-u:[a-z]+)"|`(?i-u:[a-z]+)`)\s*,\s*(?:'((?i-u:(?:https?:)?//)[^'"`]+)'|"((?i-u:(?:https?:)?//)[^'"`]+)"|`((?i-u:(?:https?:)?//)[^'"`]+)`)"#
        );
        for call in fetch.captures_iter(code).chain(open.captures_iter(code)) {
            found.add(
                FETCH,
                call.iter()
                    .skip(1)
                    .flatten()
                    .next()
                    .map_or("", |u| u.as_str()),
            );
        }
    }
    found
}

/// The page, with a notice at the top of its body when something in it will be refused.
fn banner(html: &str) -> String {
    let Some(message) = blocked(html).message() else {
        return html.to_owned();
    };
    let notice = format!(
        "<div id=\"lucid-blocked-refs\" role=\"status\" style=\"position:relative;z-index:2147483647;margin:0;padding:11px 40px 11px 34px;background:#2b1f08;color:#ffd79a;border-bottom:1px solid #6b4b12;font:13px/1.55 system-ui,-apple-system,Segoe UI,sans-serif;text-align:left\"><span aria-hidden=\"true\" style=\"position:absolute;left:13px;top:11px;line-height:1.55;font-weight:700\">&#9888;</span><p style=\"margin:0\">{}</p><button type=\"button\" aria-label=\"Dismiss this notice\" onclick=\"this.parentNode.remove()\" style=\"position:absolute;right:7px;top:7px;width:22px;height:22px;padding:0;border:0;border-radius:5px;background:transparent;color:inherit;font:15px/1 system-ui,sans-serif;cursor:pointer\">&#215;</button></div>",
        escaped(&message)
    );
    let anchors = [
        regex!(r"(?i-u:<body)(?-u:\b)[^>]*>"),
        regex!(r"(?i-u:</head)\s*>"),
        regex!(r"(?i-u:<html)(?-u:\b)[^>]*>"),
        regex!("(?i-u:<!doctype)[^>]*>"),
    ];
    let at = anchors.iter().find_map(|anchor| anchor.find(html));
    put(html, at.map_or(0, |m| m.end()), &notice)
}

#[cfg(test)]
mod differential;
