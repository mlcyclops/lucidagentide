// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-IMG.1 (ADR-0208): strict image data URL primitives (port of `desktop/renderer/image_data_url.ts`) and
//! the pure image core of `chat_images.ts`: lifting validated images out of an untrusted tool result, safe
//! download names, and the self-contained preview wrapper. Every image passes one gate,
//! [`parse_image_data_url`]: only `image/(png|jpeg|jpg|webp|gif)`, base64, and the base64 alphabet. SVG is
//! excluded (script).

use serde_json::Value as Json;

/// The image mime types an attachment or tool image may carry.
pub const ALLOWED_IMAGE_MIME: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// Decoded byte cap per tool-result image (24 MB).
pub const MAX_TOOL_IMAGE_BYTES: usize = 24 * 1024 * 1024;
/// Image cap per tool result.
pub const MAX_TOOL_IMAGES: usize = 8;

/// Is `mime` on the allowlist (ASCII case-insensitive)?
#[must_use]
pub fn is_allowed_image_mime(mime: &str) -> bool {
    ALLOWED_IMAGE_MIME
        .iter()
        .any(|m| m.eq_ignore_ascii_case(mime))
}

/// A validated image data URL, split into parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedDataUrl<'a> {
    /// Lowercased mime, `image/jpg` normalized to `image/jpeg`.
    pub mime_type: &'static str,
    /// The base64 payload (no prefix).
    pub base64: &'a str,
}

/// JS `String.prototype.trim`: Unicode whitespace plus the BOM.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// Strip an ASCII prefix case-insensitively.
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// Parse and validate an image data URL (`/^data:(image\/(?:png|jpe?g|webp|gif));base64,([A-Za-z0-9+/=]+)$/i`
/// after trimming). `None` for a non-image or malformed URL.
#[must_use]
pub fn parse_image_data_url(data_url: &str) -> Option<ParsedDataUrl<'_>> {
    let rest = strip_prefix_ci(js_trim(data_url), "data:")?;
    let (mime, rest) = rest.split_once(';')?;
    let mime_type = match mime.to_ascii_lowercase().as_str() {
        "image/png" => "image/png",
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/webp" => "image/webp",
        "image/gif" => "image/gif",
        _ => return None,
    };
    let base64 = strip_prefix_ci(rest, "base64,")?;
    let alphabet = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
    (!base64.is_empty() && base64.bytes().all(alphabet))
        .then_some(ParsedDataUrl { mime_type, base64 })
}

/// Approximate decoded byte size of a base64 payload (4 chars to 3 bytes, minus padding).
#[must_use]
pub fn base64_bytes(b64: &str) -> usize {
    let pad = if b64.ends_with("==") {
        2
    } else {
        usize::from(b64.ends_with('='))
    };
    (b64.len() * 3 / 4).saturating_sub(pad)
}

/// A validated, renderable image lifted from a tool result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatImage {
    /// Re-serialized data URL, safe to display.
    pub data_url: String,
    /// Normalized mime type.
    pub mime_type: &'static str,
    /// Approximate decoded size.
    pub bytes: usize,
}

/// The fields of an image content block that matter; `None` stands for a missing or non-string field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImageBlockRef<'a> {
    /// Raw base64 or a pre-formed data URL.
    pub data: Option<&'a str>,
    /// Declared mime type.
    pub mime_type: Option<&'a str>,
    /// A URI that may hold a data URL.
    pub uri: Option<&'a str>,
}

impl<'a> ImageBlockRef<'a> {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "wired when the chat view renders tool images; drop this then"
        )
    )]
    fn from_json(block: &'a Json) -> Self {
        let field = |k: &str| block.get(k).and_then(Json::as_str);
        Self {
            data: field("data"),
            mime_type: field("mimeType"),
            uri: field("uri"),
        }
    }
}

/// Normalize an image block's `data`/`uri` into a strict, validated image data URL, or `None`.
/// A data URL in `data` wins, then one in `uri`, else one composed from `mimeType` plus raw base64.
#[must_use]
pub fn image_block_to_data_url(block: ImageBlockRef<'_>) -> Option<String> {
    let mime = block.mime_type.map(str::to_lowercase).unwrap_or_default();
    let data = block.data.map(js_trim).unwrap_or_default();
    let uri = block.uri.map(js_trim).unwrap_or_default();
    let candidate = if data.starts_with("data:") {
        data.to_owned()
    } else if uri.starts_with("data:") {
        uri.to_owned()
    } else if !mime.is_empty() && !data.is_empty() {
        format!("data:{mime};base64,{data}")
    } else {
        return None;
    };
    let p = parse_image_data_url(&candidate)?;
    Some(format!("data:{};base64,{}", p.mime_type, p.base64))
}

/// The inner image block of a content item, bare (`{type:"image"}`) or ACP-wrapped
/// (`{type:"content", content:{type:"image"}}`).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "wired when the chat view renders tool images; drop this then"
    )
)]
fn as_image_block(item: &Json) -> Option<&Json> {
    let kind = item.get("type").and_then(Json::as_str)?;
    if kind == "image" {
        return Some(item);
    }
    let inner = item.get("content").filter(|_| kind == "content")?;
    (inner.get("type").and_then(Json::as_str) == Some("image")).then_some(inner)
}

/// Every valid image in a tool result content array (ACP `ToolCallContent[]` or omp `content[]`).
/// Non-image parts, malformed blocks and disallowed mimes are dropped; count and size are capped.
/// A non-array yields nothing.
#[must_use]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "wired when the chat view renders tool images; drop this then"
    )
)]
pub(crate) fn extract_tool_images(content: &Json) -> Vec<ChatImage> {
    let mut out = Vec::new();
    for item in content.as_array().map_or(&[][..], Vec::as_slice) {
        if out.len() >= MAX_TOOL_IMAGES {
            break;
        }
        let Some(block) = as_image_block(item) else {
            continue;
        };
        let Some(data_url) = image_block_to_data_url(ImageBlockRef::from_json(block)) else {
            continue;
        };
        let Some(p) = parse_image_data_url(&data_url) else {
            continue;
        };
        let bytes = base64_bytes(p.base64);
        if bytes == 0 || bytes > MAX_TOOL_IMAGE_BYTES {
            continue;
        }
        let mime_type = p.mime_type;
        out.push(ChatImage {
            data_url,
            mime_type,
            bytes,
        });
    }
    out
}

/// A safe download filename: `<stem>-<idx+1>.<ext>`, extension from the mime (unknown: `png`), stem
/// reduced to `[a-z0-9._-]` runs with leading/trailing `-`/`.` stripped (empty: `lucid-image`).
#[must_use]
pub fn image_file_name(mime_type: &str, idx: i64, stem: &str) -> String {
    const DEFAULT_STEM: &str = "lucid-image";
    let ext = match mime_type.to_lowercase().as_str() {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "png",
    };
    let stem = if stem.is_empty() { DEFAULT_STEM } else { stem };
    let mut safe = String::with_capacity(stem.len());
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            safe.push(c);
        } else if !safe.ends_with('\u{0}') {
            // Marker for "inside a replaced run", swapped for '-' below.
            safe.push('\u{0}');
        }
    }
    let safe = safe.replace('\u{0}', "-");
    let safe = safe.trim_matches(|c| c == '-' || c == '.');
    let safe = if safe.is_empty() { DEFAULT_STEM } else { safe };
    format!("{safe}-{}.{ext}", idx.max(0) + 1)
}

/// A self-contained preview-panel page showing the image on a checkerboard, embedded as a `data:` URI
/// re-serialized from validated parts. Empty for a URL that fails the image gate.
#[must_use]
pub fn preview_image_html(data_url: &str) -> String {
    let Some(p) = parse_image_data_url(data_url) else {
        return String::new();
    };
    let safe = format!("data:{};base64,{}", p.mime_type, p.base64);
    format!(
        r#"<!doctype html><html><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  html,body{{margin:0;height:100%;background:#111 repeating-conic-gradient(#1b1b1b 0% 25%, #141414 0% 50%) 0/24px 24px}}
  .wrap{{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;padding:12px;box-sizing:border-box}}
  img{{max-width:100%;max-height:100%;object-fit:contain;image-rendering:auto;box-shadow:0 2px 24px rgba(0,0,0,.5);border-radius:6px}}
</style></head>
<body><div class="wrap"><img src="{safe}" alt="generated image"></div></body></html>"#
    )
}

#[cfg(test)]
mod tests {

    use super::*;

    const PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

    fn png_url() -> String {
        format!("data:image/png;base64,{PNG_B64}")
    }

    fn blk<'a>(
        data: Option<&'a str>,
        mime: Option<&'a str>,
        uri: Option<&'a str>,
    ) -> Option<String> {
        image_block_to_data_url(ImageBlockRef {
            data,
            mime_type: mime,
            uri,
        })
    }

    fn json(s: &str) -> Json {
        serde_json::from_str(s).expect("fixture json")
    }

    // image_data_url (exercised by composer_attachments.test.ts)
    #[test]
    fn parse_accepts_and_normalizes() {
        let p =
            parse_image_data_url("data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==").expect("png");
        assert_eq!(
            (p.mime_type, p.base64),
            ("image/png", "iVBORw0KGgoAAAANSUhEUg==")
        );
        assert_eq!(
            parse_image_data_url("data:image/jpg;base64,QUJD").map(|p| p.mime_type),
            Some("image/jpeg")
        );
        assert_eq!(
            parse_image_data_url("data:image/webp;base64,QUJD").map(|p| p.mime_type),
            Some("image/webp")
        );
        assert_eq!(
            parse_image_data_url("  DATA:IMAGE/GIF;BASE64,QUJD\n").map(|p| p.mime_type),
            Some("image/gif")
        );
    }

    #[test]
    fn parse_rejects_fail_closed() {
        for bad in [
            "data:text/html;base64,QUJD",
            "data:image/svg+xml;base64,QUJD",
            "https://x/y.png",
            "data:image/png;base64,\"><script>",
            "data:image/png;base64,",
            "",
        ] {
            assert_eq!(parse_image_data_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn allowed_mime_case_insensitive() {
        assert!(is_allowed_image_mime("IMAGE/PNG"));
        assert!(!is_allowed_image_mime("image/svg+xml"));
    }

    #[test]
    fn base64_bytes_approximates() {
        assert_eq!(base64_bytes("QUJD"), 3);
        assert_eq!(base64_bytes("QQ=="), 1);
        assert_eq!(base64_bytes(""), 0);
    }

    // chat_images.test.ts
    #[test]
    fn block_to_data_url() {
        let url = png_url();
        assert_eq!(
            blk(Some(PNG_B64), Some("image/png"), None),
            Some(url.clone())
        );
        assert_eq!(blk(Some(&url), Some("image/png"), None), Some(url.clone()));
        assert_eq!(blk(None, None, Some(&url)), Some(url.clone()));
        assert_eq!(
            blk(Some("AAAA"), Some("image/jpg"), None).as_deref(),
            Some("data:image/jpeg;base64,AAAA")
        );
        assert_eq!(blk(Some("PHN2Zz4="), Some("image/svg+xml"), None), None);
        assert_eq!(
            blk(Some("not valid !!! base64"), Some("image/png"), None),
            None
        );
        assert_eq!(blk(None, Some("image/png"), None), None);
    }

    #[test]
    fn extract_bare_text_and_image() {
        let c = json(&format!(
            r#"[{{"type":"text","text":"here is your image"}},{{"type":"image","data":"{PNG_B64}","mimeType":"image/png"}}]"#
        ));
        let out = extract_tool_images(&c);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].data_url, png_url());
        assert_eq!(out[0].mime_type, "image/png");
        assert!(out[0].bytes > 0);
    }

    #[test]
    fn extract_acp_wrapped() {
        let c = json(&format!(
            r#"[{{"type":"content","content":{{"type":"image","data":"{PNG_B64}","mimeType":"image/png"}}}}]"#
        ));
        assert_eq!(extract_tool_images(&c).len(), 1);
    }

    #[test]
    fn extract_mixed_drops_invalid() {
        let c = json(&format!(
            r#"[{{"type":"image","data":"{PNG_B64}","mimeType":"image/png"}},{{"type":"image","data":"PHN2Zz4=","mimeType":"image/svg+xml"}},{{"type":"text","text":"ignored"}},{{"type":"diff","path":"x"}}]"#
        ));
        assert_eq!(extract_tool_images(&c).len(), 1);
    }

    #[test]
    fn extract_non_array_or_empty() {
        for s in ["null", "\"nope\"", "[]", "{}"] {
            assert!(extract_tool_images(&json(s)).is_empty(), "{s}");
        }
    }

    #[test]
    fn extract_caps_count() {
        let one = format!(r#"{{"type":"image","data":"{PNG_B64}","mimeType":"image/png"}}"#);
        let many = format!("[{}]", vec![one; MAX_TOOL_IMAGES + 5].join(","));
        assert_eq!(extract_tool_images(&json(&many)).len(), MAX_TOOL_IMAGES);
    }

    #[test]
    fn file_name_ext_and_index() {
        assert_eq!(image_file_name("image/png", 0, ""), "lucid-image-1.png");
        assert_eq!(image_file_name("image/jpeg", 2, ""), "lucid-image-3.jpg");
        assert_eq!(image_file_name("image/webp", 0, ""), "lucid-image-1.webp");
        assert_eq!(image_file_name("image/gif", 0, ""), "lucid-image-1.gif");
        assert_eq!(
            image_file_name("application/octet-stream", 0, ""),
            "lucid-image-1.png"
        );
        assert_eq!(image_file_name("image/png", -3, "a b"), "a-b-1.png");
    }

    #[test]
    fn file_name_neutralizes_traversal() {
        let name = image_file_name("image/png", 0, "../../etc/passwd");
        assert!(!name.contains('/') && !name.contains(".."));
        assert_eq!(name, "etc-passwd-1.png");
    }

    #[test]
    fn preview_embeds_validated_image() {
        let html = preview_image_html(&png_url());
        assert!(html.contains("<img") && html.contains(&png_url()));
        assert!(html.to_lowercase().contains("<!doctype html>"));
        assert!(!html.to_lowercase().contains("<script"));
        assert_eq!(preview_image_html("data:image/svg+xml;base64,PHN2Zz4="), "");
        assert_eq!(preview_image_html("javascript:alert(1)"), "");
    }

    #[test]
    fn golden_fixture() {
        let fx = json(include_str!(
            "../../../../../fixtures/lucid-ui/chat/images.json"
        ));
        for case in fx.get("dataUrl").and_then(Json::as_array).expect("dataUrl") {
            let input = case.get("in").and_then(Json::as_str).expect("in");
            let want = case.get("out");
            let got = parse_image_data_url(input);
            match want.and_then(|w| w.get("mimeType")) {
                Some(m) => {
                    let got = got.expect(input);
                    assert_eq!(Some(got.mime_type), m.as_str(), "{input}");
                    assert_eq!(
                        Some(got.base64),
                        want.and_then(|w| w.get("base64")).and_then(Json::as_str)
                    );
                }
                None => assert_eq!(got, None, "{input}"),
            }
        }
        for case in fx
            .get("fileName")
            .and_then(Json::as_array)
            .expect("fileName")
        {
            let s = |k: &str| case.get(k).and_then(Json::as_str).expect(k);
            let idx = case.get("idx").and_then(Json::as_f64).expect("idx").floor();
            let idx = format!("{idx}").parse::<i64>().expect("integral idx");
            assert_eq!(image_file_name(s("mime"), idx, s("stem")), s("out"));
        }
        for case in fx.get("extract").and_then(Json::as_array).expect("extract") {
            let out = extract_tool_images(case.get("in").expect("in"));
            let want = case.get("out").and_then(Json::as_array).expect("out");
            assert_eq!(out.len(), want.len());
            for (g, w) in out.iter().zip(want) {
                assert_eq!(
                    Some(g.data_url.as_str()),
                    w.get("dataUrl").and_then(Json::as_str)
                );
            }
        }
    }
}
