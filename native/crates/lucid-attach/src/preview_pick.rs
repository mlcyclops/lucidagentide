// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pick element in the Preview panel (`desktop/preview_pick.ts`).
//!
//! The preview frame is opaque-origin sandboxed, so the selector, the HTML and the styles are computed inside
//! it by [`PICK_FRAME_JS`], which the inspect bridge carries. It only reads the page. Everything it sends is
//! page-derived: [`parse_pick_result`] narrows and caps it again, [`pick_context_doc`] writes it into a file
//! that goes through the attachment path (scanned, then fenced as untrusted at send), and the file name is
//! LUCID's own.

use crate::js;
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// `outerHTML` characters (UTF-16 units) kept per pick.
pub const PICK_HTML_MAX: usize = 4000;

/// The pure in-frame helpers: selector generation, the HTML cap and the computed-style subset.
pub const PICK_CORE_JS: &str = include_str!("preview_pick/pick_core.js");

/// Pick mode inside the frame: capture-phase listeners and the `pick(cmd)` the bridge routes to.
pub const PICK_MODE_JS: &str = include_str!("preview_pick/pick_mode.js");

/// What the bridge carries: the helpers plus pick mode.
pub const PICK_FRAME_JS: &str = concat!(
    include_str!("preview_pick/pick_core.js"),
    include_str!("preview_pick/pick_mode.js")
);

/// A rect in the frame's viewport, CSS px.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PickRect {
    /// Left.
    pub x: f64,
    /// Top.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// A scroll offset.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PickPoint {
    /// Horizontal.
    pub x: f64,
    /// Vertical.
    pub y: f64,
}

/// A viewport size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PickSize {
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// A computed-style group, in the order the context document prints them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum PickStyleGroup {
    /// Layout.
    Layout,
    /// Box model.
    Box,
    /// Typography.
    Typography,
    /// Colors.
    Colors,
}

impl PickStyleGroup {
    /// Every group.
    pub const ALL: [Self; 4] = [Self::Layout, Self::Box, Self::Typography, Self::Colors];

    /// The key the frame uses.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Layout => "layout",
            Self::Box => "box",
            Self::Typography => "typography",
            Self::Colors => "colors",
        }
    }

    /// The heading in the context document.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Layout => "Layout",
            Self::Box => "Box model",
            Self::Typography => "Typography",
            Self::Colors => "Colors",
        }
    }
}

/// A pick as accepted from the frame. Every string is page-derived, so `Debug` prints none of them.
#[derive(Clone, PartialEq, Default)]
pub struct PickedElement {
    /// A CSS selector for the element.
    pub selector: String,
    /// The frame confirmed with `querySelectorAll` that the selector matches this element alone.
    pub unique: bool,
    /// Tag name.
    pub tag: String,
    /// `tag#id.class` label.
    pub label: String,
    /// The element's text.
    pub text: String,
    /// The element's `outerHTML`, capped.
    pub html: String,
    /// The uncapped length the frame reported; a whole number.
    pub html_chars: f64,
    /// Whether `html` is a prefix.
    pub html_truncated: bool,
    /// Computed style: the groups that have properties, each in the frame's order.
    pub styles: BTreeMap<PickStyleGroup, Vec<(String, String)>>,
    /// Bounding box.
    pub rect: PickRect,
    /// Page scroll.
    pub scroll: PickPoint,
    /// Frame viewport.
    pub viewport: PickSize,
    /// The page's `location.hash`.
    pub hash: String,
}

impl std::fmt::Debug for PickedElement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickedElement")
            .field("page_strings", &"<redacted>")
            .field("unique", &self.unique)
            .field("html_chars", &self.html_chars)
            .field("html_truncated", &self.html_truncated)
            .field("rect", &self.rect)
            .field("scroll", &self.scroll)
            .field("viewport", &self.viewport)
            .finish_non_exhaustive()
    }
}

/// A field printed on one line of the context document: capped, and each run of line breaks a space, so a
/// page cannot write lines of its own there.
fn line(v: Option<&Value>, max: usize) -> String {
    one_line(&text(v, max))
}

fn one_line(s: &str) -> String {
    let is_break = |c| matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}');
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
    out
}

/// A string field capped at `max` UTF-16 units; anything but a string is empty.
fn text(v: Option<&Value>, max: usize) -> String {
    js::clip(v.and_then(Value::as_str).unwrap_or(""), max).to_owned()
}

/// A number field rounded like `Math.round`; anything but a number is 0.
fn num(v: Option<&Value>) -> f64 {
    let n = v.and_then(Value::as_f64).unwrap_or(0.0);
    let floor = n.floor();
    // Adding 0.0 turns -0.0 into 0.0, which prints as JS prints it.
    if n - floor >= 0.5 {
        floor + 1.0
    } else {
        floor + 0.0
    }
}

/// An object field; anything else has no members.
fn member<'a>(v: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    v.and_then(Value::as_object).and_then(|o| o.get(key))
}

/// A rect the frame reported (hover or pick), narrowed to whole numbers with no negative size.
pub fn parse_pick_rect(raw: &Value) -> PickRect {
    let raw = Some(raw);
    PickRect {
        x: num(member(raw, "x")),
        y: num(member(raw, "y")),
        w: num(member(raw, "w")).max(0.0),
        h: num(member(raw, "h")).max(0.0),
    }
}

/// `^[a-z][a-z-]{0,39}$`.
fn is_css_property(k: &str) -> bool {
    k.len() <= 40
        && k.starts_with(|c: char| c.is_ascii_lowercase())
        && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

fn properties(group: &Map<String, Value>) -> Vec<(String, String)> {
    group
        .iter()
        .filter_map(|(k, v)| {
            let v = v.as_str().filter(|_| is_css_property(k))?;
            Some((k.clone(), one_line(js::clip(v, 200))))
        })
        .take(40)
        .collect()
}

/// The frame's `pick-select` detail, or `None` when it is not one. Every field is narrowed and capped here: a
/// page cannot widen what reaches the composer.
pub fn parse_pick_result(raw: &Value) -> Option<PickedElement> {
    let d = Some(raw);
    let field = |key| member(d, key);
    let selector = line(field("selector"), 2000);
    let selector = js::trim(&selector);
    if selector.is_empty() || field("error").is_some_and(Value::is_string) {
        return None;
    }
    let styles = PickStyleGroup::ALL
        .into_iter()
        .filter_map(|g| {
            let props = properties(member(field("styles"), g.as_str())?.as_object()?);
            (!props.is_empty()).then_some((g, props))
        })
        .collect();
    let html = text(field("html"), PICK_HTML_MAX);
    // `html` is capped, so its length is far inside `u32`.
    let kept = f64::from(u32::try_from(js::len(&html)).unwrap_or(u32::MAX));
    let html_chars = num(field("htmlChars")).max(kept);
    Some(PickedElement {
        selector: selector.to_owned(),
        unique: field("unique") == Some(&Value::Bool(true)),
        tag: line(field("tag"), 60),
        label: line(field("label"), 80),
        text: line(field("text"), 240),
        html,
        html_chars,
        html_truncated: field("htmlTruncated") == Some(&Value::Bool(true)) || html_chars > kept,
        styles,
        rect: field("rect").map(parse_pick_rect).unwrap_or_default(),
        scroll: PickPoint {
            x: num(member(field("scroll"), "x")),
            y: num(member(field("scroll"), "y")),
        },
        viewport: PickSize {
            w: num(member(field("viewport"), "w")).max(0.0),
            h: num(member(field("viewport"), "h")).max(0.0),
        },
        hash: line(field("hash"), 200),
    })
}

/// The hover label's text, `button.cta  120 x 32`.
pub fn pick_hover_text(label: &str, rect: &PickRect) -> String {
    format!("{label}  {} x {}", rect.w, rect.h)
}

/// The staged context file's name. LUCID's own words only: the name sits in the trusted header line of the
/// prompt's attachment block, so nothing page-derived may be in it.
pub fn pick_file_name(n: u32) -> String {
    format!("picked-element-{n}.md")
}

/// The staged screenshot's name.
pub fn pick_shot_name(n: u32) -> String {
    format!("picked-element-{n}.png")
}

/// What the renderer adds to a pick.
#[derive(Clone, Copy)]
pub struct PickContext<'a> {
    /// The previewed file or URL as the panel shows it, never the frame's own address (it carries the
    /// engine's capability token).
    pub page: &'a str,
    /// The user's note.
    pub note: &'a str,
    /// Where the screenshot went, or why there is none.
    pub shot: &'a str,
}

impl std::fmt::Debug for PickContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PickContext(<redacted>)")
    }
}

/// A code fence longer than any backtick run in `s`, so page HTML cannot close it.
fn fence_for(s: &str) -> String {
    let longest = s.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest.saturating_add(1).max(3))
}

/// A whole number with en-US thousands separators.
fn grouped(n: f64) -> String {
    let digits = format!("{n:.0}");
    let mut out = String::with_capacity(digits.len() * 2);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The context item's text, the staged Markdown file.
pub fn pick_context_doc(p: &PickedElement, ctx: &PickContext<'_>) -> String {
    let or = |first: &'_ str, other: &'static str| {
        if first.is_empty() {
            other.to_owned()
        } else {
            first.to_owned()
        }
    };
    let hash = if p.hash.is_empty() {
        String::new()
    } else {
        format!(" ({})", p.hash)
    };
    let mut lines = vec![
        "# Element picked in the LUCID preview".to_owned(),
        String::new(),
        format!("Page: {}{hash}", or(ctx.page, "(unknown)")),
        format!(
            "Selector: `{}`{}",
            p.selector,
            if p.unique {
                ""
            } else {
                " (could not be confirmed unique on the page)"
            }
        ),
        format!(
            "Element: {}",
            if p.label.is_empty() { &p.tag } else { &p.label }
        ),
        format!(
            "Bounding box: x {}, y {}, {} x {} px (viewport {} x {}, scrolled {}, {})",
            p.rect.x,
            p.rect.y,
            p.rect.w,
            p.rect.h,
            p.viewport.w,
            p.viewport.h,
            p.scroll.x,
            p.scroll.y
        ),
        format!("Screenshot: {}", ctx.shot),
    ];
    if !p.text.is_empty() {
        lines.push(format!("Text: {}", p.text));
    }
    let note = js::trim(ctx.note);
    if !note.is_empty() {
        lines.extend([
            String::new(),
            "Note from the user:".to_owned(),
            note.to_owned(),
        ]);
    }
    lines.extend([String::new(), "## Computed style".to_owned()]);
    for (group, props) in &p.styles {
        lines.extend([String::new(), format!("{}:", group.label())]);
        lines.extend(props.iter().map(|(k, v)| format!("- {k}: {v}")));
    }
    if p.styles.is_empty() {
        lines.extend([String::new(), "(none reported)".to_owned()]);
    }
    let total = grouped(p.html_chars);
    let mut heading = "## HTML (".to_owned();
    if p.html_truncated {
        // `write!` to a String cannot fail.
        let shown = f64::from(u32::try_from(js::len(&p.html)).unwrap_or(u32::MAX));
        let _ = write!(heading, "first {} of ", grouped(shown));
    }
    let _ = write!(heading, "{total} characters)");
    let fence = fence_for(&p.html);
    lines.extend([
        String::new(),
        heading,
        String::new(),
        format!("{fence}html"),
        p.html.clone(),
        fence,
        String::new(),
    ]);
    lines.join("\n")
}

/// The frame element's geometry, as `getBoundingClientRect`, `offsetWidth` and `clientLeft`/`Top` report it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameBox {
    /// Window left.
    pub left: f64,
    /// Window top.
    pub top: f64,
    /// Rendered width.
    pub width: f64,
    /// Layout width.
    pub offset_width: f64,
    /// Left border.
    pub client_left: f64,
    /// Top border.
    pub client_top: f64,
}

/// A rect in window CSS px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WinRect {
    /// Left.
    pub x: f64,
    /// Top.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// A rect in the frame's viewport to window CSS px. The preview stage may be scaled (Fit, zoom, device
/// mode), so the factor is the frame's rendered width over its layout width.
pub fn map_frame_rect(r: &PickRect, f: &FrameBox) -> WinRect {
    let s = if f.offset_width > 0.0 && f.width > 0.0 {
        f.width / f.offset_width
    } else {
        1.0
    };
    WinRect {
        x: f.left + (f.client_left + r.x) * s,
        y: f.top + (f.client_top + r.y) * s,
        width: r.w * s,
        height: r.h * s,
    }
}

/// The overlay layer's geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerBox {
    /// Window left.
    pub left: f64,
    /// Window top.
    pub top: f64,
    /// Rendered width.
    pub width: f64,
    /// Layout width.
    pub offset_width: f64,
}

/// A window rect in the overlay layer's own CSS px. They differ when an ancestor is CSS-zoomed.
pub fn to_layer_rect(r: WinRect, layer: &LayerBox) -> WinRect {
    let z = if layer.offset_width > 0.0 && layer.width > 0.0 {
        layer.width / layer.offset_width
    } else {
        1.0
    };
    WinRect {
        x: (r.x - layer.left) / z,
        y: (r.y - layer.top) / z,
        width: r.width / z,
        height: r.height / z,
    }
}

/// The overlap of two rects (zero size when they do not meet).
pub fn intersect_rect(a: WinRect, b: WinRect) -> WinRect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    WinRect {
        x,
        y,
        width: (right - x).max(0.0),
        height: (bottom - y).max(0.0),
    }
}

/// The parts of a key event the Pick shortcut reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the four modifier flags of a DOM KeyboardEvent"
)]
pub struct PickKey<'a> {
    /// `KeyboardEvent.key`.
    pub key: &'a str,
    /// Control.
    pub ctrl: bool,
    /// Command.
    pub meta: bool,
    /// Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
}

/// Ctrl+Shift+C (Cmd+Shift+C on a Mac) toggles Pick while the Preview panel is open.
pub fn is_pick_shortcut(e: &PickKey<'_>) -> bool {
    (e.ctrl || e.meta) && e.shift && !e.alt && e.key.eq_ignore_ascii_case("c")
}
