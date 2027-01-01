// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `renderSvg` of `tools/sketch/render.ts` with the options a report passes: the light
//! theme, the hand font, no title, embedded in a page, animated.

#![expect(
    clippy::fn_params_excessive_bools,
    clippy::format_collect,
    clippy::approx_constant,
    reason = "constants and markup are written as the TypeScript writes them"
)]

use std::fmt::Write as _;

use super::layout::{self, Layout, PlacedEdge, PlacedNode, PlacedZone};
use super::rough::{self, CYLINDER_CAP, Rect, Rng, fmt, hash_string};
use super::spec::{Arrow, Dash, Edge, PALETTE, Shape, Spec};
use crate::js;

const STAGGER: f64 = 0.3;
const FLOW_STAGGER: f64 = 0.8;
const MAX_COMETS: usize = 120;

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

const FONT_HAND: &str = r#""Segoe Print","Bradley Hand","Chalkboard SE","Noteworthy","Chilanka","Segoe UI",system-ui,sans-serif"#;
const FONT_CLEAN: &str = r#""Segoe UI","Inter","Helvetica Neue",Arial,system-ui,sans-serif"#;
const LIGHT: &str = "--bg:#fbfaf6;--ink:#1d1c1a;--mute:#6a665d;--edge:#55514a;--pill:#fffdf8;--pillLine:#d8d2c4;--fa:.13;--za:.07;--hatch:.34;";
const DARK: &str = "--bg:#14161a;--ink:#ecebe6;--mute:#9d9a92;--edge:#b4b0a6;--pill:#1d2026;--pillLine:#3a3e46;--fa:.2;--za:.1;--hatch:.45;";

fn dark_color(name: &str, light: &'static str) -> &'static str {
    match name {
        "blue" => "#4aa3ff",
        "purple" => "#b17bf0",
        "emerald" => "#34d399",
        "cyan" => "#3cd3ee",
        "amber" => "#fbbf24",
        "rose" => "#f87171",
        "carbon" => "#d9d9d9",
        _ => light,
    }
}

fn palette_css(scope: &str, dark: bool) -> String {
    PALETTE
        .iter()
        .map(|&(name, hex, _)| {
            let color = if dark { dark_color(name, hex) } else { hex };
            format!("{scope} .c-{name}{{--c:{color}}}")
        })
        .collect()
}

fn style() -> String {
    // The sizes are those of `layout.ts`.
    [
        format!(".sk{{{LIGHT}}}"),
        format!(".sk-hand{{--font:{FONT_HAND}}}.sk-clean{{--font:{FONT_CLEAN}}}"),
        palette_css(".sk", false),
        format!("@media (prefers-color-scheme:dark){{.sk-auto{{{DARK}}}{}}}", palette_css(".sk-auto", true)),
        format!(".sk-dark{{{DARK}}}{}", palette_css(".sk-dark", true)),
        ".sk-bg{fill:var(--bg)}".into(),
        ".sk text{font-family:var(--font);fill:var(--ink)}".into(),
        ".sk .sk-title{font-size:26px;font-weight:700}".into(),
        ".sk .sk-sub{font-size:14px;fill:var(--mute)}".into(),
        ".sk .sk-t1{font-size:17px;font-weight:600}".into(),
        ".sk .sk-t2{font-size:12.5px;fill:var(--mute)}".into(),
        ".sk .sk-zl{font-size:12.5px;font-weight:700;letter-spacing:.09em;fill:var(--c)}".into(),
        ".sk .sk-lt{font-size:12px;fill:var(--mute)}".into(),
        ".sk .sk-bt{font-size:12px;font-weight:700;fill:var(--bg)}".into(),
        ".sk .sk-lgt{font-size:13px;fill:var(--mute)}".into(),
        ".sk .sk-empty{font-size:16px;fill:var(--mute)}".into(),
        ".sk-zfill{fill:var(--c);fill-opacity:var(--za);stroke:none}".into(),
        ".sk-zline{fill:none;stroke:var(--c);stroke-opacity:.55;stroke-width:1.5;stroke-dasharray:7 7;stroke-linecap:round}".into(),
        ".sk-fill{fill:var(--c);fill-opacity:var(--fa);stroke:none}".into(),
        ".sk-line{fill:none;stroke:var(--c);stroke-width:1.9;stroke-linecap:round;stroke-linejoin:round}".into(),
        ".sk-p2{stroke-width:1.2;opacity:.5}".into(),
        ".sk-hatch{fill:none;stroke:var(--c);stroke-opacity:var(--hatch);stroke-width:1.2;stroke-linecap:round}".into(),
        ".sk-edge .sk-line{stroke:var(--c,var(--edge));stroke-width:1.8}".into(),
        ".sk-edge .sk-p2{stroke-width:1.1;opacity:.4}".into(),
        ".sk-edge .sk-dash{stroke-dasharray:9 7}".into(),
        ".sk-edge .sk-dot{stroke-dasharray:1.5 7}".into(),
        ".sk-pill{fill:var(--pill);stroke:var(--pillLine);stroke-width:1}".into(),
        ".sk-bdg{fill:var(--c,var(--ink))}".into(),
        ".sk-lsw{fill:var(--c);fill-opacity:.25;stroke:var(--c);stroke-width:1.5}".into(),
        ".sk-comet circle{fill:var(--c,var(--edge))}".into(),
        "@keyframes sk-draw{from{stroke-dasharray:1 1;stroke-dashoffset:1}to{stroke-dasharray:1 1;stroke-dashoffset:0}}".into(),
        "@keyframes sk-fade{from{opacity:0}to{opacity:1}}".into(),
        "@media (prefers-reduced-motion:no-preference){".into(),
        ".sk-live .sk-draw{animation:sk-draw .8s ease-out var(--d,0s) backwards}".into(),
        ".sk-live .sk-fade{animation:sk-fade .55s ease-out var(--d,0s) backwards}".into(),
        "}".into(),
        "@media (prefers-reduced-motion:reduce){.sk-comet{display:none}}".into(),
    ]
    .join("\n")
}

/// `class` (and `style`) attributes that carry a color through the `--c` custom property.
fn cattr(base: &str, hex: Option<&str>, extra: &str) -> String {
    let safe = hex.filter(|h| {
        h.len() == 7
            && h.starts_with('#')
            && h[1..]
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    let name = safe.and_then(|h| PALETTE.iter().find(|p| p.1 == h).map(|p| p.0));
    let mut style = match (safe, name) {
        (Some(h), None) => format!("--c:{h};"),
        _ => String::new(),
    };
    style.push_str(extra);
    let mut out = match name {
        Some(name) => format!("class=\"{base} c-{name}\""),
        None => format!("class=\"{base}\""),
    };
    if !style.is_empty() {
        // Writing to a String cannot fail.
        let _ = write!(out, " style=\"{style}\"");
    }
    out
}

/// `n.toFixed(2)`: an exact tie rounds away from zero, and `-0` has no sign.
fn fixed2(x: f64) -> String {
    let x = if x == 0.0 { 0.0 } else { x };
    // A binary float has at most 1074 decimals, so this is the exact value: a tie shows as one.
    let exact = format!("{:.1080}", x.abs());
    let dot = exact.find('.').unwrap_or(exact.len());
    let tie = exact[dot + 3..].starts_with('5') && exact[dot + 4..].bytes().all(|b| b == b'0');
    if tie {
        // Nudged past the tie, the value rounds up.
        let up = format!("{:.2}", x.abs().next_up());
        return if x < 0.0 { format!("-{up}") } else { up };
    }
    format!("{x:.2}")
}

fn secs(n: f64) -> String {
    format!("{}s", fixed2(n))
}

fn delay(n: f64) -> String {
    format!("--d:{}", secs(n))
}

fn s(n: f64) -> String {
    js::number_to_string(n)
}

fn render_zone(pz: &PlacedZone, spec: &Spec) -> String {
    let zone = &spec.zones[pz.zone];
    let mut rnd = Rng(hash_string(&format!("{}|z|{}", s(spec.seed), zone.id)));
    let Rect { x, y, w, h } = pz.rect;
    let base = rough::rect_segs(x, y, w, h, 18.0);
    let fill = rough::path_data(&rough::jitter_segs(&base, &mut rnd, 1.1, false), true);
    let outline = rough::path_data(&rough::jitter_segs(&base, &mut rnd, 1.4, true), false);
    format!(
        "<g {} data-zone=\"{}\"><path class=\"sk-zfill sk-fade\" d=\"{fill}\"/><path class=\"sk-zline sk-fade\" d=\"{outline}\"/><text class=\"sk-zl sk-fade\" x=\"{}\" y=\"{}\">{}</text></g>",
        cattr("sk-zone", Some(&zone.color), "--d:0s"),
        esc(&zone.id),
        fmt(x + 20.0),
        fmt(y + 29.0),
        esc(&zone.label.to_uppercase()),
    )
}

/// Where a step badge sits on a node.
fn badge_spot(pn: &PlacedNode, shape: Shape) -> (f64, f64) {
    match shape {
        Shape::Ellipse => (pn.cx - (pn.w / 2.0) * 0.7071, pn.cy - (pn.h / 2.0) * 0.7071),
        Shape::Diamond => (pn.cx - pn.w / 4.0, pn.cy - pn.h / 4.0),
        Shape::Cylinder => (pn.x + 6.0, pn.y + CYLINDER_CAP + 4.0),
        Shape::Rect | Shape::Note => (pn.x + 6.0, pn.y + 6.0),
    }
}

fn badge(x: f64, y: f64, n: f64) -> String {
    format!(
        "<g class=\"sk-badge sk-fade\"><circle class=\"sk-bdg\" cx=\"{}\" cy=\"{}\" r=\"11.5\"/><text class=\"sk-bt\" x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text></g>",
        fmt(x),
        fmt(y),
        fmt(x),
        fmt(y + 4.2),
        s(n),
    )
}

fn stroke(out: &mut String, class: &str, d: &str) {
    // Writing to a String cannot fail.
    let _ = write!(
        out,
        "<path class=\"sk-line {class}\" pathLength=\"1\" d=\"{d}\"/>"
    );
}

fn render_node(pn: &PlacedNode, spec: &Spec, pre: &str) -> String {
    let n = &spec.nodes[pn.index];
    let mut rnd = Rng(hash_string(&format!("{}|n|{}", s(spec.seed), n.id)));
    let bounds = Rect {
        x: pn.x,
        y: pn.y,
        w: pn.w,
        h: pn.h,
    };
    let ink = rough::sketch_shape(n.shape, bounds, &mut rnd);
    let tilt = if n.shape == Shape::Note {
        (f64::from(hash_string(&n.id) % 5) - 2.0) * 0.6
    } else {
        0.0
    };
    let rot = if tilt == 0.0 {
        String::new()
    } else {
        format!(
            " transform=\"rotate({} {} {})\"",
            fixed2(tilt),
            fmt(pn.cx),
            fmt(pn.cy)
        )
    };
    let mut out = format!(
        "<g {} data-id=\"{}\"{rot}><path class=\"sk-fill sk-fade\" d=\"{}\"/>",
        cattr("sk-node", Some(&n.color), &delay(pn.layer * STAGGER)),
        esc(&n.id),
        ink.fill,
    );
    // Writing to a String cannot fail, here and below.
    if n.hatched {
        let clip = format!("{pre}-k{}", pn.index);
        let mut hatch = rough::hatch_path(bounds, true, 7.0, &mut rnd);
        if n.cross {
            hatch.push_str(&rough::hatch_path(bounds, false, 7.0, &mut rnd));
        }
        let _ = write!(
            out,
            "<clipPath id=\"{clip}\"><path d=\"{}\"/></clipPath><g clip-path=\"url(#{clip})\"><path class=\"sk-hatch sk-fade\" d=\"{hatch}\"/></g>",
            ink.fill
        );
    }
    stroke(&mut out, "sk-draw", &ink.fill);
    stroke(&mut out, "sk-p2 sk-draw", &ink.second);
    if let Some(d) = &ink.extra {
        stroke(&mut out, "sk-draw", d);
    }

    let lines = |l: &[String]| f64::from(u32::try_from(l.len()).unwrap_or(0));
    let block_h = lines(&pn.title_lines) * layout::TITLE_LH
        + if pn.sub_lines.is_empty() {
            0.0
        } else {
            layout::SUB_GAP + lines(&pn.sub_lines) * layout::SUB_LH
        };
    let mut y = pn.cy + pn.text_dy - block_h / 2.0;
    for (class, text, line_h, px) in [
        ("sk-t1", &pn.title_lines, layout::TITLE_LH, layout::TITLE_PX),
        ("sk-t2", &pn.sub_lines, layout::SUB_LH, layout::SUB_PX),
    ] {
        if class == "sk-t2" && !text.is_empty() {
            y += layout::SUB_GAP;
        }
        for line in text {
            let _ = write!(
                out,
                "<text class=\"{class} sk-fade\" x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
                fmt(pn.cx),
                fmt(y + line_h * 0.5 + px * 0.34),
                esc(line)
            );
            y += line_h;
        }
    }
    if let Some(step) = n.step {
        let (x, y) = badge_spot(pn, n.shape);
        out.push_str(&badge(x, y, step));
    }
    out.push_str("</g>");
    out
}

fn comet(d: &str, begin: f64, dur: f64, r: &str, peak: &str) -> String {
    let t = fixed2(dur);
    let b = fixed2(begin);
    format!(
        "<circle r=\"{r}\" cx=\"0\" cy=\"0\" opacity=\"0\"><animateMotion dur=\"{t}s\" begin=\"{b}s\" repeatCount=\"indefinite\" path=\"{d}\" keyPoints=\"0;1;1\" keyTimes=\"0;0.34;1\" calcMode=\"linear\"/><animate attributeName=\"opacity\" dur=\"{t}s\" begin=\"{b}s\" repeatCount=\"indefinite\" values=\"0;{peak};{peak};0;0\" keyTimes=\"0;0.03;0.34;0.38;1\"/></circle>"
    )
}

fn render_edge(pe: &PlacedEdge, spec: &Spec) -> String {
    let e: &Edge = &spec.edges[pe.edge];
    let mut rnd = Rng(hash_string(&format!(
        "{}|e|{}|{}>{}",
        s(spec.seed),
        e.id,
        e.from,
        e.to
    )));
    let solid = e.dash == Dash::Solid;
    let (main, second) = rough::sketch_edge(&pe.path, &mut rnd, solid);
    let dash = match e.dash {
        Dash::Dashed => " sk-dash",
        Dash::Dotted => " sk-dot",
        Dash::Solid => "",
    };
    let mut out = format!(
        "<g {} data-from=\"{}\" data-to=\"{}\"><path class=\"sk-line {}{dash}\"{} d=\"{main}\"/>",
        cattr(
            "sk-edge",
            e.color.as_deref(),
            &delay(pe.order * STAGGER + 0.25)
        ),
        esc(&e.from),
        esc(&e.to),
        if solid { "sk-draw" } else { "sk-fade" },
        if solid { " pathLength=\"1\"" } else { "" },
    );
    if let Some(second) = second.filter(|d| !d.is_empty()) {
        stroke(&mut out, "sk-p2 sk-draw", &second);
    }
    let mut heads = String::new();
    if e.arrow != Arrow::None {
        heads.push_str(&rough::arrow_head_path(
            pe.end,
            rough::end_tangent(&pe.path),
            &mut rnd,
        ));
    }
    if e.arrow == Arrow::Both {
        heads.push_str(&rough::arrow_head_path(
            pe.start,
            rough::start_tangent(&pe.path),
            &mut rnd,
        ));
    }
    if !heads.is_empty() {
        // Writing to a String cannot fail.
        let _ = write!(out, "<path class=\"sk-line sk-fade\" d=\"{heads}\"/>");
    }
    out.push_str("</g>");
    out
}

fn render_edge_label(pe: &PlacedEdge, spec: &Spec) -> String {
    let e = &spec.edges[pe.edge];
    if pe.label_w.is_none() && e.step.is_none() {
        return String::new();
    }
    let mut out = format!(
        "<g {}>",
        cattr(
            "sk-elbl",
            e.color.as_deref(),
            &delay(pe.order * STAGGER + 0.45)
        )
    );
    let mut bx = pe.mid.x;
    if let Some(w) = pe.label_w {
        let h = layout::PILL_H;
        // Writing to a String cannot fail.
        let _ = write!(
            out,
            "<g class=\"sk-fade\"><rect class=\"sk-pill\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\"/><text class=\"sk-lt\" x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text></g>",
            fmt(pe.mid.x - w / 2.0),
            fmt(pe.mid.y - h / 2.0),
            fmt(w),
            fmt(h),
            s(h / 2.0),
            fmt(pe.mid.x),
            fmt(pe.mid.y + 4.2),
            esc(&e.label)
        );
        bx = pe.mid.x - w / 2.0 - 6.0;
    }
    if let Some(step) = e.step {
        out.push_str(&badge(bx, pe.mid.y, step));
    }
    out.push_str("</g>");
    out
}

/// One diagram as an `<svg>` element, its element ids starting with `pre`.
pub(super) fn render_svg(spec: &Spec, pre: &str) -> String {
    let l: Layout = layout::layout_spec(spec);
    let mut body = String::new();
    for z in &l.zones {
        body.push_str(&render_zone(z, spec));
    }
    for e in &l.edges {
        body.push_str(&render_edge(e, spec));
    }
    if !l.edges.is_empty() && l.edges.len() <= MAX_COMETS {
        let dur = (l.max_order + 1.0) * FLOW_STAGGER + 2.6;
        for pe in &l.edges {
            let e = &spec.edges[pe.edge];
            let d = rough::path_data(&pe.path, false);
            let begin = 1.4 + pe.order * FLOW_STAGGER;
            let color = e.color.as_deref().or_else(|| {
                spec.nodes
                    .iter()
                    .find(|n| n.id == e.from)
                    .map(|n| n.color.as_str())
            });
            // Writing to a String cannot fail.
            let _ = write!(
                body,
                "<g {}>{}{}{}</g>",
                cattr("sk-comet", color, ""),
                comet(&d, begin, dur, "3.8", "1"),
                comet(&d, begin + 0.14, dur, "2.6", "0.5"),
                comet(&d, begin + 0.28, dur, "1.8", "0.28")
            );
        }
    }
    for n in &l.nodes {
        body.push_str(&render_node(n, spec, pre));
    }
    for e in &l.edges {
        body.push_str(&render_edge_label(e, spec));
    }
    if l.nodes.is_empty() {
        // Writing to a String cannot fail.
        let _ = write!(
            body,
            "<text class=\"sk-empty\" x=\"{}\" y=\"40\" text-anchor=\"middle\">Empty diagram</text>",
            fmt(l.content_w / 2.0)
        );
    }

    let mut legend = String::new();
    if let Some((y, xs)) = &l.legend {
        for ((color, label), &x) in spec.legend.iter().zip(xs) {
            // Writing to a String cannot fail.
            let _ = write!(
                legend,
                "<g {}><rect class=\"sk-lsw\" x=\"{}\" y=\"{}\" width=\"16\" height=\"16\" rx=\"5\"/><text class=\"sk-lgt\" x=\"{}\" y=\"{}\">{}</text></g>",
                cattr("sk-legend", Some(color), ""),
                fmt(x),
                fmt(y - 8.0),
                fmt(x + 25.0),
                fmt(y + 4.5),
                esc(label)
            );
        }
    }

    let (w, h) = (s(l.width), s(l.height));
    format!(
        "<svg class=\"sk sk-hand sk-light sk-live\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\" role=\"img\" aria-label=\"Diagram\"><title>Diagram</title><desc>{} nodes, {} connections</desc><style>{}</style><rect class=\"sk-bg\" x=\"0\" y=\"0\" width=\"{w}\" height=\"{h}\"/><g transform=\"translate({} {})\">{body}</g>{legend}</svg>",
        l.nodes.len(),
        l.edges.len(),
        style(),
        fmt(l.ox),
        fmt(l.oy),
    )
}
