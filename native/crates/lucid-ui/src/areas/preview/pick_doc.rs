// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The renderer side of the Preview element picker (`desktop/preview_pick.ts`): narrows and caps the
//! page-derived pick the frame reports, and writes the context document staged for the composer.
//! All caps count UTF-16 units, as the `TypeScript` does.

use serde_json::Value;

const HTML_MAX: usize = 4000;
const PROPS_MAX: usize = 40;
const STYLE_GROUPS: [(&str, &str); 4] = [
    ("layout", "Layout"),
    ("box", "Box model"),
    ("typography", "Typography"),
    ("colors", "Colors"),
];

/// A rect in whole CSS px with no negative size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PickRect {
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) w: i64,
    pub(super) h: i64,
}

/// A pick as accepted from the frame. Every string is page-derived, validated and capped.
#[derive(Debug, Clone)]
pub(super) struct Picked {
    pub(super) selector: String,
    pub(super) unique: bool,
    pub(super) label: String,
    pub(super) rect: PickRect,
    tag: String,
    text: String,
    html: String,
    html_chars: i64,
    html_truncated: bool,
    styles: Vec<(&'static str, Vec<(String, String)>)>,
    scroll: (i64, i64),
    viewport: (i64, i64),
    hash: String,
}

/// The string at `v` (empty when it is not one), cut to `max` UTF-16 units. A surrogate pair that
/// straddles the cut is dropped whole.
fn capped(v: &Value, max: usize) -> String {
    let s = v.as_str().unwrap_or_default();
    let mut units = 0;
    let end = s.char_indices().find_map(|(i, c)| {
        units += c.len_utf16();
        (units > max).then_some(i)
    });
    s[..end.unwrap_or(s.len())].to_owned()
}

/// [`capped`] as one line, so a page cannot write lines of the document itself. The `TypeScript`
/// keeps the breaks.
fn line(v: &Value, max: usize) -> String {
    capped(v, max)
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

/// JavaScript's `Math.round` (halves toward positive infinity); 0 for a non-number.
fn num(v: &Value) -> i64 {
    let Some(n) = v.as_f64() else { return 0 };
    let floor = n.floor();
    let rounded = if n - floor >= 0.5 { floor + 1.0 } else { floor };
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "rounded to a whole number; out of range saturates"
    )]
    let whole = rounded as i64;
    whole
}

/// JavaScript's `String.prototype.trim`, whose whitespace set includes U+FEFF and not U+0085.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

/// The property name test `^[a-z][a-z-]{0,39}$`.
fn is_prop(k: &str) -> bool {
    k.len() <= 40
        && k.starts_with(|c: char| c.is_ascii_lowercase())
        && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

fn parse_rect(r: &Value) -> PickRect {
    PickRect {
        x: num(&r["x"]),
        y: num(&r["y"]),
        w: num(&r["w"]).max(0),
        h: num(&r["h"]).max(0),
    }
}

/// The frame's pick-select detail as a [`Picked`], or `None` when it is not one.
pub(super) fn parse(raw: &Value) -> Option<Picked> {
    let selector = line(&raw["selector"], 2000);
    let selector = js_trim(&selector);
    if selector.is_empty() || raw["error"].is_string() {
        return None;
    }
    let styles = STYLE_GROUPS
        .iter()
        .filter_map(|&(group, title)| {
            // The TypeScript keeps the first 40 in the object's key order. serde_json here has no
            // preserve_order, so these are the first 40 in the map's (sorted) order.
            let props: Vec<_> = raw["styles"][group]
                .as_object()?
                .iter()
                .filter(|(k, v)| is_prop(k) && v.is_string())
                .take(PROPS_MAX)
                .map(|(k, v)| (k.clone(), line(v, 200)))
                .collect();
            (!props.is_empty()).then_some((title, props))
        })
        .collect();
    let html = capped(&raw["html"], HTML_MAX);
    let shown = utf16_len(&html);
    let html_chars = num(&raw["htmlChars"]).max(shown);
    let (scroll, viewport) = (&raw["scroll"], &raw["viewport"]);
    Some(Picked {
        selector: selector.to_owned(),
        unique: raw["unique"] == true,
        tag: line(&raw["tag"], 60),
        label: line(&raw["label"], 80),
        text: line(&raw["text"], 240),
        html_truncated: raw["htmlTruncated"] == true || html_chars > shown,
        html,
        html_chars,
        styles,
        rect: parse_rect(&raw["rect"]),
        scroll: (num(&scroll["x"]), num(&scroll["y"])),
        viewport: (num(&viewport["w"]).max(0), num(&viewport["h"]).max(0)),
        hash: line(&raw["hash"], 200),
    })
}

/// The staged context file's name. Nothing page-derived may be in it.
pub(super) fn file_name(n: u32) -> String {
    format!("picked-element-{n}.md")
}

/// The staged screenshot's name. Nothing page-derived may be in it.
pub(super) fn shot_name(n: u32) -> String {
    format!("picked-element-{n}.png")
}

fn utf16_len(s: &str) -> i64 {
    s.encode_utf16().fold(0, |n, _| n + 1)
}

/// A non-negative count with comma thousands, as `toLocaleString("en-US")`.
fn grouped(n: i64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A code fence longer than any backtick run in `s`, so page HTML cannot close it.
fn fence_for(s: &str) -> String {
    let longest = s.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    "`".repeat(longest.saturating_add(1).max(3))
}

/// The context item's Markdown. `page` is the previewed file or URL as the panel shows it (never
/// the frame's own address, which carries a capability token); `shot` says where the screenshot
/// went or why there is none.
pub(super) fn document(p: &Picked, page: &str, note: &str, shot: &str) -> String {
    let page = if page.is_empty() { "(unknown)" } else { page };
    let hash = if p.hash.is_empty() {
        String::new()
    } else {
        format!(" ({})", p.hash)
    };
    let unconfirmed = if p.unique {
        ""
    } else {
        " (could not be confirmed unique on the page)"
    };
    let element = if p.label.is_empty() { &p.tag } else { &p.label };
    let PickRect { x, y, w, h } = p.rect;
    let ((vw, vh), (sx, sy)) = (p.viewport, p.scroll);
    let mut lines = vec![
        "# Element picked in the LUCID preview".to_owned(),
        String::new(),
        format!("Page: {page}{hash}"),
        format!("Selector: `{}`{unconfirmed}", p.selector),
        format!("Element: {element}"),
        format!(
            "Bounding box: x {x}, y {y}, {w} x {h} px (viewport {vw} x {vh}, scrolled {sx}, {sy})"
        ),
        format!("Screenshot: {shot}"),
    ];
    if !p.text.is_empty() {
        lines.push(format!("Text: {}", p.text));
    }
    let note = js_trim(note);
    if !note.is_empty() {
        lines.extend([
            String::new(),
            "Note from the user:".to_owned(),
            note.to_owned(),
        ]);
    }
    lines.extend([String::new(), "## Computed style".to_owned()]);
    for (title, props) in &p.styles {
        lines.extend([String::new(), format!("{title}:")]);
        lines.extend(props.iter().map(|(k, v)| format!("- {k}: {v}")));
    }
    if p.styles.is_empty() {
        lines.extend([String::new(), "(none reported)".to_owned()]);
    }
    let total = grouped(p.html_chars);
    let size = if p.html_truncated {
        format!(
            "first {} of {total} characters",
            grouped(utf16_len(&p.html))
        )
    } else {
        format!("{total} characters")
    };
    let fence = fence_for(&p.html);
    lines.extend([
        String::new(),
        format!("## HTML ({size})"),
        String::new(),
        format!("{fence}html"),
        p.html.clone(),
        fence,
        String::new(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Style lines sorted within each group.
    fn sorted(doc: &str) -> Vec<&str> {
        let mut lines: Vec<&str> = doc.split('\n').collect();
        for run in lines.chunk_by_mut(|a, b| a.starts_with("- ") && b.starts_with("- ")) {
            run.sort_unstable();
        }
        lines
    }

    fn style_lines(doc: &str) -> usize {
        doc.split('\n').filter(|l| l.starts_with("- ")).count()
    }

    #[test]
    fn matches_the_typescript_fixture() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../../../../../fixtures/preview/pick.json"))
                .unwrap();
        for case in &cases {
            let raw = &case["raw"];
            let Some(p) = parse(raw) else {
                assert_eq!(case["doc"], Value::Null, "{raw}");
                continue;
            };
            assert_eq!(case["selector"], p.selector.as_str());
            assert_eq!(case["unique"], p.unique);
            let over_cap = STYLE_GROUPS.iter().any(|(g, _)| {
                raw["styles"][g]
                    .as_object()
                    .is_some_and(|o| o.len() > PROPS_MAX)
            });
            let docs = [
                (
                    "doc",
                    document(
                        &p,
                        "/home/n/a.html",
                        "  make it blue \n",
                        "attached as an image (picked-element-1.png)",
                    ),
                ),
                (
                    "bare",
                    document(&p, "", "  ", "not captured (the capture failed)"),
                ),
            ];
            for (key, got) in docs {
                let want = case[key].as_str().unwrap();
                if over_cap {
                    assert_eq!(style_lines(&got), style_lines(want));
                } else {
                    assert_eq!(sorted(&got), sorted(want));
                }
            }
        }
    }

    #[test]
    fn caps_rounding_and_names() {
        // The pair straddles the cap: dropped whole.
        assert_eq!(capped(&Value::from("ab\u{1f600}"), 3), "ab");
        assert_eq!(capped(&Value::from("ab\u{1f600}"), 4), "ab\u{1f600}");
        assert_eq!(num(&Value::from(-2.5)), -2);
        assert_eq!(num(&Value::from(2.5)), 3);
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(file_name(1), "picked-element-1.md");
        assert_eq!(shot_name(2), "picked-element-2.png");
    }
}
