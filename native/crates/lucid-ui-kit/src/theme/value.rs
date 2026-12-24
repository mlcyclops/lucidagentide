// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Evaluates the CSS values `styles.css` uses, under one palette: colors with `color-mix`, box shadows,
//! gradients and lengths. Runs once per theme, when its [`Look`](crate::look::Look) is built.

use egui::Color32;

use super::color::parse_color;
use super::{Palette, tokens};
use crate::paint::{BoxShadow, Fill, Gradient, GradientShape, RadialSize, mix};

/// The declarations of `selector` in `styles.css`, in file order.
///
/// # Panics
///
/// When the generator does not export `selector` (a name in `look.rs` that `gen_tokens.ts` lacks).
pub(crate) fn rule(selector: &str) -> &'static [(&'static str, &'static str)] {
    tokens::RULES
        .iter()
        .find(|(s, _)| *s == selector)
        .map_or_else(
            || panic!("RULE_SELECTORS in gen_tokens.ts has no {selector}"),
            |(_, d)| *d,
        )
}

/// Splits `s` at top-level `sep`s (outside parentheses), trimmed, empty pieces dropped.
pub(crate) fn split_top(s: &str, sep: char) -> Vec<&str> {
    let mut depth = 0_i32;
    s.split(|c: char| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth == 0 && c == sep
    })
    .map(str::trim)
    .filter(|p| !p.is_empty())
    .collect()
}

/// `12px`, `-6px` or `0`, in px.
pub(crate) fn px(s: &str) -> Option<f32> {
    let s = s.trim();
    if s == "0" {
        return Some(0.0);
    }
    s.strip_suffix("px")?.trim().parse().ok()
}

fn percent(s: &str) -> Option<f32> {
    Some(s.trim().strip_suffix('%')?.parse::<f32>().ok()? / 100.0)
}

/// The arguments of `name(...)` when `s` is exactly that call.
fn call<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    s.trim()
        .strip_prefix(name)?
        .strip_prefix('(')?
        .strip_suffix(')')
}

/// A color with `var()` already expanded: everything [`parse_color`] takes, plus `color-mix(in srgb, ..)`.
pub(crate) fn color(s: &str) -> Option<Color32> {
    let s = s.trim();
    let Some(args) = call(s, "color-mix") else {
        return parse_color(s);
    };
    let [space, a, b] = split_top(args, ',')[..] else {
        return None;
    };
    if space != "in srgb" {
        return None;
    }
    let part = |p: &str| -> Option<(Color32, Option<f32>)> {
        match split_top(p, ' ')[..] {
            [c] => Some((color(c)?, None)),
            [c, pct] => Some((color(c)?, Some(percent(pct)?))),
            _ => None,
        }
    };
    let ((ca, pa), (cb, pb)) = (part(a)?, part(b)?);
    let share = pa.or_else(|| pb.map(|p| 1.0 - p)).unwrap_or(0.5);
    Some(mix(ca, share, cb))
}

/// A `box-shadow` list, first shadow first (it paints on top).
pub(crate) fn shadows(s: &str) -> Option<Vec<BoxShadow>> {
    if s.trim() == "none" {
        return Some(Vec::new());
    }
    split_top(s, ',').into_iter().map(shadow).collect()
}

fn shadow(s: &str) -> Option<BoxShadow> {
    let mut lengths = Vec::with_capacity(4);
    let mut inset = false;
    let mut tint = None;
    for word in split_top(s, ' ') {
        if word == "inset" {
            inset = true;
        } else if let Some(l) = px(word) {
            lengths.push(l);
        } else {
            tint = Some(color(word)?);
        }
    }
    let at = |i: usize| lengths.get(i).copied().unwrap_or(0.0);
    (lengths.len() >= 2).then_some(BoxShadow {
        offset: egui::vec2(at(0), at(1)),
        blur: at(2),
        spread: at(3),
        color: tint?,
        inset,
    })
}

/// A `background` list, bottom layer first (the paint order).
pub(crate) fn background(s: &str) -> Option<Vec<Fill>> {
    if matches!(s.trim(), "none" | "transparent" | "0") {
        return Some(Vec::new());
    }
    let mut layers: Vec<Fill> = split_top(s, ',')
        .into_iter()
        .map(layer)
        .collect::<Option<_>>()?;
    layers.reverse();
    layers.retain(|f| !matches!(f, Fill::Solid(Color32::TRANSPARENT)));
    Some(layers)
}

fn layer(s: &str) -> Option<Fill> {
    if let Some(args) = call(s, "linear-gradient") {
        let parts = split_top(args, ',');
        let (head, stops) = parts.split_first()?;
        let deg = head.strip_suffix("deg")?.parse().ok()?;
        return Some(Fill::Gradient(Gradient {
            shape: GradientShape::Linear { deg },
            stops: color_stops(stops)?,
        }));
    }
    if let Some(args) = call(s, "radial-gradient") {
        let parts = split_top(args, ',');
        let (head, stops) = parts.split_first()?;
        let (size, at) = head.split_once(" at ")?;
        let (cx, cy) = at.split_once(' ')?;
        let size = match split_top(size, ' ')[..] {
            ["circle"] => RadialSize::FarthestCorner,
            [w, h] => match (px(w), px(h), percent(w), percent(h)) {
                (Some(w), Some(h), ..) => RadialSize::Px(egui::vec2(w, h)),
                (_, _, Some(w), Some(h)) => RadialSize::Share(egui::vec2(w, h)),
                _ => return None,
            },
            _ => return None,
        };
        return Some(Fill::Gradient(Gradient {
            shape: GradientShape::Radial {
                size,
                center: egui::vec2(percent(cx)?, percent(cy)?),
            },
            stops: color_stops(stops)?,
        }));
    }
    color(s).map(Fill::Solid)
}

/// Color stops with their positions; missing positions spread evenly, as CSS does.
fn color_stops(parts: &[&str]) -> Option<Vec<(f32, Color32)>> {
    let mut stops = Vec::with_capacity(parts.len());
    for p in parts {
        match split_top(p, ' ')[..] {
            [c] => stops.push((None, color(c)?)),
            [c, at] => stops.push((Some(percent(at)?), color(c)?)),
            _ => return None,
        }
    }
    let last = stops.len().checked_sub(1)?;
    stops[0].0.get_or_insert(0.0);
    stops[last].0.get_or_insert(1.0);
    let mut out: Vec<(f32, Color32)> = Vec::with_capacity(stops.len());
    let mut i = 0;
    while i < stops.len() {
        let next = (i..stops.len()).find(|&j| stops[j].0.is_some())?;
        let to = stops[next].0?;
        let from = out.last().map_or(0.0, |s| s.0);
        let mut share = 1.0;
        let count = (i..=next).fold(0.0_f32, |n, _| n + 1.0);
        for stop in &stops[i..=next] {
            out.push((from + (to - from) * share / count, stop.1));
            share += 1.0;
        }
        i = next + 1;
    }
    Some(out)
}

impl Palette {
    /// `value` with every `var(--x)` replaced under this palette.
    pub(crate) fn expand_value(&self, value: &str) -> Option<String> {
        self.expand(value, super::VAR_DEPTH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_mix_blends_premultiplied() {
        assert_eq!(
            color("color-mix(in srgb,#ffffff 50%,#000000)"),
            Some(Color32::from_gray(128))
        );
        // Mixing into transparent keeps the hue and scales its alpha.
        assert_eq!(
            color("color-mix(in srgb,#ffffff 25%,transparent)"),
            Some(Color32::from_white_alpha(64))
        );
        assert_eq!(color("color-mix(in oklab,#fff 25%,#000)"), None);
    }

    #[test]
    fn shadow_lists_parse_in_order() {
        let s = shadows("0 12px 34px -12px rgb(0 0 0 / .55), inset 0 1px 0 #fff").expect("parses");
        assert_eq!(s.len(), 2);
        assert!((s[0].spread + 12.0).abs() < f32::EPSILON && !s[0].inset);
        assert!(s[1].inset && s[1].blur == 0.0);
        assert_eq!(shadows("none"), Some(Vec::new()));
        assert_eq!(shadows("0 0 0 1px bogus"), None);
    }

    #[test]
    fn stops_without_positions_spread_evenly() {
        let at = |s: &str| -> Vec<f32> {
            color_stops(&split_top(s, ','))
                .expect("stops")
                .iter()
                .map(|p| p.0)
                .collect()
        };
        assert_eq!(at("#000,#111,#222"), [0.0, 0.5, 1.0]);
        assert_eq!(at("#000,#111 18%,#111 82%,#000"), [0.0, 0.18, 0.82, 1.0]);
    }
}
