// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/figma_client.ts`: pure Figma import core (URL to file key, top frames, board HTML).

use serde::{Deserialize, Serialize};

/// Base URL of the Figma REST API.
pub const FIGMA_API: &str = "https://api.figma.com/v1";
/// Most frames one import collects.
pub const MAX_FRAMES: usize = 24;

/// A node of the parsed `/v1/files/:key` document. Every field is optional, as in TS.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FigmaNode {
    /// Node id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Figma node type (`FRAME`, `CANVAS`, ...).
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub node_type: Option<String>,
    /// Child nodes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub children: Option<Vec<FigmaNode>>,
}

/// A top-level frame found in the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRef {
    /// Node id.
    pub id: String,
    /// Frame name, trimmed.
    pub name: String,
    /// Name of the page holding the frame.
    pub page: String,
}

/// One rendered frame on the design board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardFrame {
    /// Frame name.
    pub name: String,
    /// Page name.
    pub page: String,
    /// Rendered image as a data URL; only `data:image/*` is shown.
    #[serde(rename = "dataUrl")]
    pub data_url: String,
}

/// Extract the file key from a Figma URL or accept a bare key; None when implausible.
pub fn parse_figma_file_key(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find("figma.com/") {
        let rest = &lower[from + i + 10..];
        let start = from + i + 10;
        for pre in ["file/", "design/", "proto/"] {
            if rest.starts_with(pre) {
                let k = &s[start + pre.len()..];
                let n = k.bytes().take_while(u8::is_ascii_alphanumeric).count();
                if n >= 10 {
                    return Some(k[..n].to_string());
                }
            }
        }
        from += i + 1;
    }
    if s.len() >= 10 && s.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Some(s.to_string());
    }
    None
}

/// Top-level `FRAME` / `COMPONENT` / `COMPONENT_SET` / `SECTION` / `INSTANCE` nodes across pages, capped at `cap`.
pub fn collect_top_frames(document: Option<&FigmaNode>, cap: usize) -> Vec<FrameRef> {
    let mut out = Vec::new();
    let pages = document.and_then(|d| d.children.as_deref()).unwrap_or(&[]);
    for page in pages {
        let page_name = or_default(page.name.as_deref(), "Page");
        for node in page.children.as_deref().unwrap_or(&[]) {
            if out.len() >= cap {
                return out;
            }
            let t = node.node_type.as_deref().unwrap_or("").to_uppercase();
            let frame_like = matches!(
                t.as_str(),
                "FRAME" | "COMPONENT" | "COMPONENT_SET" | "SECTION" | "INSTANCE"
            );
            if let Some(id) = node.id.as_deref().filter(|id| frame_like && !id.is_empty()) {
                out.push(FrameRef {
                    id: id.to_string(),
                    name: or_default(node.name.as_deref(), "Frame"),
                    page: page_name.clone(),
                });
            }
        }
    }
    out
}

/// JS `(s || fallback).trim()`.
fn or_default(s: Option<&str>, fallback: &str) -> String {
    match s {
        Some(v) if !v.is_empty() => v.trim().to_string(),
        _ => fallback.to_string(),
    }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

/// The design-board HTML; only `data:image/*` URLs become an img src.
pub fn figma_board_html(file_name: &str, frames: &[BoardFrame]) -> String {
    let cards = frames
        .iter()
        .map(|f| {
            let ok_img = f
                .data_url
                .get(..11)
                .is_some_and(|p| p.eq_ignore_ascii_case("data:image/"));
            let body = if ok_img {
                format!(
                    "<img class=\"ff-img\" alt=\"{}\" src=\"{}\" loading=\"lazy\" />",
                    esc(&f.name),
                    esc(&f.data_url)
                )
            } else {
                "<div class=\"ff-missing\">Couldn't render this frame.</div>".to_string()
            };
            format!(
                "<figure class=\"ff-card\"><figcaption class=\"ff-cap\"><span class=\"ff-name\">{}</span><span class=\"ff-page\">{}</span></figcaption>{}</figure>",
                esc(&f.name),
                esc(&f.page),
                body
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let count = frames.len();
    let title = esc(file_name);
    let plural = if count == 1 { "" } else { "s" };
    let main = if count > 0 {
        cards
    } else {
        "<div class=\"ff-missing\">No frames were found to render in this file.</div>".to_string()
    };
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{title} - Figma</title>
<style>
  :root{{color-scheme:dark}}
  body{{margin:0;background:#0b0b10;color:#e7e7ee;font:14px/1.4 system-ui,Segoe UI,Roboto,sans-serif}}
  header{{position:sticky;top:0;background:#12121a;border-bottom:1px solid #262633;padding:12px 18px;font-weight:600;z-index:1}}
  header .sub{{color:#9aa;font-weight:400;margin-left:8px;font-size:12.5px}}
  .ff-board{{display:grid;grid-template-columns:repeat(auto-fill,minmax(320px,1fr));gap:18px;padding:18px}}
  .ff-card{{margin:0;background:#15151f;border:1px solid #262633;border-radius:10px;overflow:hidden}}
  .ff-cap{{display:flex;justify-content:space-between;align-items:center;gap:8px;padding:8px 11px;border-bottom:1px solid #232330;font-size:12.5px}}
  .ff-name{{font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
  .ff-page{{color:#8a8aa0;font-size:11px;white-space:nowrap}}
  .ff-img{{display:block;width:100%;height:auto;background:#fff}}
  .ff-missing{{padding:22px;color:#8a8aa0;text-align:center;font-size:12.5px}}
</style></head>
<body>
  <header>{title}<span class="sub">{count} frame{plural} · imported from Figma</span></header>
  <main class="ff-board" id="board">{main}</main>
</body></html>"#
    )
}
