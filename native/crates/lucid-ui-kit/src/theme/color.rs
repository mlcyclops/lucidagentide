// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! CSS color value parsing for the forms `styles.css` uses.

use egui::Color32;

/// Parses a CSS color: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()`/`rgba()` and
/// `hsl()`/`hsla()` (comma or space separated, optional `/ alpha`, alpha as a number or
/// percentage), `transparent`, `white`, `black`.
///
/// Returns `None` for anything else (`color-mix()`, gradients, other named colors, `var()`
/// left unresolved) and for out-of-range channels.
pub fn parse_color(input: &str) -> Option<Color32> {
    let s = input.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    match s.to_ascii_lowercase().as_str() {
        "transparent" => return Some(Color32::TRANSPARENT),
        "white" => return Some(Color32::WHITE),
        "black" => return Some(Color32::BLACK),
        _ => {}
    }
    let open = s.find('(')?;
    let args = s[open + 1..].strip_suffix(')')?;
    let func = s[..open].trim().to_ascii_lowercase();
    let (chans, alpha) = split_args(args)?;
    let alpha = alpha.map_or(Some(255), parse_alpha)?;
    match func.as_str() {
        "rgb" | "rgba" => {
            let [red, green, blue] = chans;
            Some(Color32::from_rgba_unmultiplied(
                channel(red)?,
                channel(green)?,
                channel(blue)?,
                alpha,
            ))
        }
        "hsl" | "hsla" => {
            let [hue, sat, light] = chans;
            let hue: f32 = hue.trim_end_matches("deg").parse().ok()?;
            let [red, green, blue] = hsl_to_rgb(hue, percent(sat)?, percent(light)?);
            Some(Color32::from_rgba_unmultiplied(red, green, blue, alpha))
        }
        _ => None,
    }
}

/// A bare `R G B` channel triplet (the `--*-rgb` tokens), opaque.
pub(super) fn parse_triplet(s: &str) -> Option<Color32> {
    let mut it = s.split_whitespace();
    let rgb = [it.next()?, it.next()?, it.next()?];
    if it.next().is_some() {
        return None;
    }
    let [r, g, b] = rgb.map(|c| c.parse::<u8>().ok());
    Some(Color32::from_rgb(r?, g?, b?))
}

fn parse_hex(hex: &str) -> Option<Color32> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nib = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok().map(|n| n * 17);
    let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    let (r, g, b, a) = match hex.len() {
        3 => (nib(0)?, nib(1)?, nib(2)?, 255),
        4 => (nib(0)?, nib(1)?, nib(2)?, nib(3)?),
        6 => (byte(0)?, byte(2)?, byte(4)?, 255),
        8 => (byte(0)?, byte(2)?, byte(4)?, byte(6)?),
        _ => return None,
    };
    Some(Color32::from_rgba_unmultiplied(r, g, b, a))
}

/// Splits `a, b, c[, d]` or `a b c[ / d]` into three channels and an optional alpha.
fn split_args(args: &str) -> Option<([&str; 3], Option<&str>)> {
    let (main, slash_alpha) = match args.split_once('/') {
        Some((m, a)) => (m, Some(a.trim())),
        None => (args, None),
    };
    let parts: Vec<&str> = if main.contains(',') {
        main.split(',').map(str::trim).collect()
    } else {
        main.split_whitespace().collect()
    };
    match (parts.as_slice(), slash_alpha) {
        ([r, g, b], a) => Some(([r, g, b], a)),
        ([r, g, b, a], None) => Some(([r, g, b], Some(a))),
        _ => None,
    }
}

/// `0..=1` float to `0..=255`, rejecting out-of-range input.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "range-checked to 0..=1 above, so the rounded product is a whole 0..=255"
)]
fn unit_to_u8(f: f32) -> Option<u8> {
    (0.0..=1.0).contains(&f).then(|| (f * 255.0).round() as u8)
}

fn channel(s: &str) -> Option<u8> {
    match s.strip_suffix('%') {
        Some(p) => unit_to_u8(p.parse::<f32>().ok()? / 100.0),
        None => s.parse().ok(),
    }
}

fn percent(s: &str) -> Option<f32> {
    let f: f32 = s.strip_suffix('%')?.parse().ok()?;
    (0.0..=100.0).contains(&f).then_some(f / 100.0)
}

fn parse_alpha(s: &str) -> Option<u8> {
    match s.strip_suffix('%') {
        Some(p) => unit_to_u8(p.parse::<f32>().ok()? / 100.0),
        None => unit_to_u8(s.parse().ok()?),
    }
}

/// CSS Color 4 `hsl()` to sRGB bytes.
fn hsl_to_rgb(hue: f32, sat: f32, light: f32) -> [u8; 3] {
    let hue = hue.rem_euclid(360.0);
    let chroma = sat * light.min(1.0 - light);
    let chan = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        let value = light - chroma * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        unit_to_u8(value.clamp(0.0, 1.0)).unwrap_or(0)
    };
    [chan(0.0), chan(8.0), chan(4.0)]
}
