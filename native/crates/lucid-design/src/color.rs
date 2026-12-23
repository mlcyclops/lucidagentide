// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The only color syntax the Design suite accepts (`color.ts`), as a linear hand-written scanner over
//! untrusted input: `#rgb #rgba #rrggbb #rrggbbaa`, `rgb()`/`rgba()` with comma or space separators,
//! numbers or percentages and an optional `/ alpha`. Everything else is refused.

use crate::util::js_trim;

/// `[r, g, b, a]`, straight alpha.
pub type Rgba = [u8; 4];

/// Longest color text looked at, in UTF-16 units.
const MAX_COLOR_TEXT: usize = 64;

fn hex_val(c: u8) -> Option<u8> {
    char::from(c)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

fn parse_hex(digits: &str) -> Option<Rgba> {
    let n = digits.len();
    if ![3, 4, 6, 8].contains(&n) {
        return None;
    }
    let mut d = [0u8; 8];
    for (slot, c) in d.iter_mut().zip(digits.bytes()) {
        *slot = hex_val(c)?;
    }
    // Short forms repeat each digit; long forms pair them. A missing alpha is opaque.
    let mut rgba = [255; 4];
    let short = n < 6;
    for (i, out) in rgba
        .iter_mut()
        .take(if short { n } else { n / 2 })
        .enumerate()
    {
        *out = if short {
            d[i] * 17
        } else {
            d[2 * i] * 16 + d[2 * i + 1]
        };
    }
    Some(rgba)
}

#[derive(Clone, Copy)]
struct Num {
    value: f64,
    percent: bool,
}

/// One signed decimal number with an optional trailing `%`, from `at`. Returns it and where it ends.
fn scan_number(s: &str, at: usize) -> Option<(Num, usize)> {
    let b = s.as_bytes();
    let mut i = at;
    let mut sign = 1.0;
    if let Some(&c @ (b'+' | b'-')) = b.get(i) {
        if c == b'-' {
            sign = -1.0;
        }
        i += 1;
    }
    let start = i;
    let (mut saw_digit, mut saw_dot) = (false, false);
    while let Some(&c) = b.get(i) {
        if c.is_ascii_digit() {
            saw_digit = true;
        } else if c == b'.' && !saw_dot {
            saw_dot = true;
        } else {
            break;
        }
        i += 1;
    }
    if !saw_digit {
        return None;
    }
    // Only ASCII digits and one dot lie in the range, so both ends are char boundaries.
    let value = sign * s.get(start..i)?.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    let percent = b.get(i) == Some(&b'%');
    Some((Num { value, percent }, i + usize::from(percent)))
}

/// Rounds a value already in `0..=255`.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=255 first; `as` sends NaN to 0"
)]
fn byte(v: f64) -> u8 {
    v.clamp(0.0, 255.0).round() as u8
}

fn parse_func(text: &str) -> Option<Rgba> {
    let head = text.as_bytes();
    let mut i = if head
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"rgba("))
    {
        5
    } else if head
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"rgb("))
    {
        4
    } else {
        return None;
    };
    let body = text.strip_suffix(')')?;
    let bytes = body.as_bytes();
    let skip_ws = |mut i: usize| {
        while matches!(bytes.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        i
    };
    let mut toks = [Num {
        value: 0.0,
        percent: false,
    }; 4];
    let mut count = 0;
    let mut slash_at = None;
    let (mut saw_comma, mut saw_space, mut pending_sep) = (false, false, false);
    i = skip_ws(i);
    while i < body.len() {
        let (tok, end) = scan_number(body, i)?;
        *toks.get_mut(count)? = tok;
        count += 1;
        pending_sep = false;
        i = skip_ws(end);
        if i >= body.len() {
            break;
        }
        match bytes.get(i) {
            Some(b',') => {
                if saw_space {
                    return None;
                }
                saw_comma = true;
                pending_sep = true;
                i = skip_ws(i + 1);
            }
            Some(b'/') => {
                if slash_at.is_some() || saw_comma {
                    return None;
                }
                slash_at = Some(count);
                pending_sep = true;
                i = skip_ws(i + 1);
            }
            // Space-separated syntax: whitespace must separate the numbers, never mixed with commas.
            _ => {
                if saw_comma || i == end {
                    return None;
                }
                saw_space = true;
            }
        }
    }
    if pending_sep || count < 3 || slash_at.is_some_and(|at| at != 3) {
        return None;
    }
    let channel = |t: Num| {
        byte(if t.percent {
            (t.value / 100.0) * 255.0
        } else {
            t.value
        })
    };
    let [red, green, blue, fourth] = toks;
    let alpha = if count == 4 {
        let unit = if fourth.percent {
            fourth.value / 100.0
        } else {
            fourth.value
        };
        byte(unit.clamp(0.0, 1.0) * 255.0)
    } else {
        255
    };
    Some([channel(red), channel(green), channel(blue), alpha])
}

/// Parses an accepted color string, or `None`.
pub fn parse_color(s: &str) -> Option<Rgba> {
    if s.encode_utf16().count() > MAX_COLOR_TEXT {
        return None;
    }
    let t = js_trim(s);
    match t.strip_prefix('#') {
        Some(digits) => parse_hex(digits),
        None => parse_func(t),
    }
}

/// `#rrggbb` when opaque, else `#rrggbbaa`. Takes up to four channels, clamped and rounded; a missing
/// color channel is 0 and a missing alpha 255.
pub fn to_hex(c: &[f64]) -> String {
    let at = |i: usize| byte(c.get(i).copied().unwrap_or(0.0));
    let alpha = c.get(3).copied().unwrap_or(255.0);
    let [r, g, b] = [at(0), at(1), at(2)];
    if alpha.round() >= 255.0 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{:02x}", byte(alpha))
    }
}

/// Canonical lowercase `#rrggbb` / `#rrggbbaa` of any accepted input.
pub fn normalize_color(s: &str) -> Option<String> {
    parse_color(s).map(|c| to_hex(&c.map(f64::from)))
}

/// A CSS Color 4 named color, any case. Kept out of [`parse_color`], whose grammar is fixed; SVG import
/// consults this as a plain lookup.
pub fn named_color(s: &str) -> Option<Rgba> {
    if s.encode_utf16().count() > 24 {
        return None;
    }
    let name = js_trim(s).to_lowercase();
    NAMED
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, rgba)| rgba.to_be_bytes())
}

/// Exactly `#rrggbb` or `#rrggbbaa`: the form of `VPaint` colors and the document background.
pub fn is_hex_color(s: &str) -> bool {
    matches!(s.len(), 7 | 9)
        && s.strip_prefix('#')
            .is_some_and(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[rustfmt::skip]
const NAMED: [(&str, u32); 149] = [
    ("aliceblue", 0xf0f8_ffff),
    ("antiquewhite", 0xfaeb_d7ff),
    ("aqua", 0x00ff_ffff),
    ("aquamarine", 0x7fff_d4ff),
    ("azure", 0xf0ff_ffff),
    ("beige", 0xf5f5_dcff),
    ("bisque", 0xffe4_c4ff),
    ("black", 0x0000_00ff),
    ("blanchedalmond", 0xffeb_cdff),
    ("blue", 0x0000_ffff),
    ("blueviolet", 0x8a2b_e2ff),
    ("brown", 0xa52a_2aff),
    ("burlywood", 0xdeb8_87ff),
    ("cadetblue", 0x5f9e_a0ff),
    ("chartreuse", 0x7fff_00ff),
    ("chocolate", 0xd269_1eff),
    ("coral", 0xff7f_50ff),
    ("cornflowerblue", 0x6495_edff),
    ("cornsilk", 0xfff8_dcff),
    ("crimson", 0xdc14_3cff),
    ("cyan", 0x00ff_ffff),
    ("darkblue", 0x0000_8bff),
    ("darkcyan", 0x008b_8bff),
    ("darkgoldenrod", 0xb886_0bff),
    ("darkgray", 0xa9a9_a9ff),
    ("darkgreen", 0x0064_00ff),
    ("darkgrey", 0xa9a9_a9ff),
    ("darkkhaki", 0xbdb7_6bff),
    ("darkmagenta", 0x8b00_8bff),
    ("darkolivegreen", 0x556b_2fff),
    ("darkorange", 0xff8c_00ff),
    ("darkorchid", 0x9932_ccff),
    ("darkred", 0x8b00_00ff),
    ("darksalmon", 0xe996_7aff),
    ("darkseagreen", 0x8fbc_8fff),
    ("darkslateblue", 0x483d_8bff),
    ("darkslategray", 0x2f4f_4fff),
    ("darkslategrey", 0x2f4f_4fff),
    ("darkturquoise", 0x00ce_d1ff),
    ("darkviolet", 0x9400_d3ff),
    ("deeppink", 0xff14_93ff),
    ("deepskyblue", 0x00bf_ffff),
    ("dimgray", 0x6969_69ff),
    ("dimgrey", 0x6969_69ff),
    ("dodgerblue", 0x1e90_ffff),
    ("firebrick", 0xb222_22ff),
    ("floralwhite", 0xfffa_f0ff),
    ("forestgreen", 0x228b_22ff),
    ("fuchsia", 0xff00_ffff),
    ("gainsboro", 0xdcdc_dcff),
    ("ghostwhite", 0xf8f8_ffff),
    ("gold", 0xffd7_00ff),
    ("goldenrod", 0xdaa5_20ff),
    ("gray", 0x8080_80ff),
    ("green", 0x0080_00ff),
    ("greenyellow", 0xadff_2fff),
    ("grey", 0x8080_80ff),
    ("honeydew", 0xf0ff_f0ff),
    ("hotpink", 0xff69_b4ff),
    ("indianred", 0xcd5c_5cff),
    ("indigo", 0x4b00_82ff),
    ("ivory", 0xffff_f0ff),
    ("khaki", 0xf0e6_8cff),
    ("lavender", 0xe6e6_faff),
    ("lavenderblush", 0xfff0_f5ff),
    ("lawngreen", 0x7cfc_00ff),
    ("lemonchiffon", 0xfffa_cdff),
    ("lightblue", 0xadd8_e6ff),
    ("lightcoral", 0xf080_80ff),
    ("lightcyan", 0xe0ff_ffff),
    ("lightgoldenrodyellow", 0xfafa_d2ff),
    ("lightgray", 0xd3d3_d3ff),
    ("lightgreen", 0x90ee_90ff),
    ("lightgrey", 0xd3d3_d3ff),
    ("lightpink", 0xffb6_c1ff),
    ("lightsalmon", 0xffa0_7aff),
    ("lightseagreen", 0x20b2_aaff),
    ("lightskyblue", 0x87ce_faff),
    ("lightslategray", 0x7788_99ff),
    ("lightslategrey", 0x7788_99ff),
    ("lightsteelblue", 0xb0c4_deff),
    ("lightyellow", 0xffff_e0ff),
    ("lime", 0x00ff_00ff),
    ("limegreen", 0x32cd_32ff),
    ("linen", 0xfaf0_e6ff),
    ("magenta", 0xff00_ffff),
    ("maroon", 0x8000_00ff),
    ("mediumaquamarine", 0x66cd_aaff),
    ("mediumblue", 0x0000_cdff),
    ("mediumorchid", 0xba55_d3ff),
    ("mediumpurple", 0x9370_dbff),
    ("mediumseagreen", 0x3cb3_71ff),
    ("mediumslateblue", 0x7b68_eeff),
    ("mediumspringgreen", 0x00fa_9aff),
    ("mediumturquoise", 0x48d1_ccff),
    ("mediumvioletred", 0xc715_85ff),
    ("midnightblue", 0x1919_70ff),
    ("mintcream", 0xf5ff_faff),
    ("mistyrose", 0xffe4_e1ff),
    ("moccasin", 0xffe4_b5ff),
    ("navajowhite", 0xffde_adff),
    ("navy", 0x0000_80ff),
    ("oldlace", 0xfdf5_e6ff),
    ("olive", 0x8080_00ff),
    ("olivedrab", 0x6b8e_23ff),
    ("orange", 0xffa5_00ff),
    ("orangered", 0xff45_00ff),
    ("orchid", 0xda70_d6ff),
    ("palegoldenrod", 0xeee8_aaff),
    ("palegreen", 0x98fb_98ff),
    ("paleturquoise", 0xafee_eeff),
    ("palevioletred", 0xdb70_93ff),
    ("papayawhip", 0xffef_d5ff),
    ("peachpuff", 0xffda_b9ff),
    ("peru", 0xcd85_3fff),
    ("pink", 0xffc0_cbff),
    ("plum", 0xdda0_ddff),
    ("powderblue", 0xb0e0_e6ff),
    ("purple", 0x8000_80ff),
    ("rebeccapurple", 0x6633_99ff),
    ("red", 0xff00_00ff),
    ("rosybrown", 0xbc8f_8fff),
    ("royalblue", 0x4169_e1ff),
    ("saddlebrown", 0x8b45_13ff),
    ("salmon", 0xfa80_72ff),
    ("sandybrown", 0xf4a4_60ff),
    ("seagreen", 0x2e8b_57ff),
    ("seashell", 0xfff5_eeff),
    ("sienna", 0xa052_2dff),
    ("silver", 0xc0c0_c0ff),
    ("skyblue", 0x87ce_ebff),
    ("slateblue", 0x6a5a_cdff),
    ("slategray", 0x7080_90ff),
    ("slategrey", 0x7080_90ff),
    ("snow", 0xfffa_faff),
    ("springgreen", 0x00ff_7fff),
    ("steelblue", 0x4682_b4ff),
    ("tan", 0xd2b4_8cff),
    ("teal", 0x0080_80ff),
    ("thistle", 0xd8bf_d8ff),
    ("tomato", 0xff63_47ff),
    ("turquoise", 0x40e0_d0ff),
    ("violet", 0xee82_eeff),
    ("wheat", 0xf5de_b3ff),
    ("white", 0xffff_ffff),
    ("whitesmoke", 0xf5f5_f5ff),
    ("yellow", 0xffff_00ff),
    ("yellowgreen", 0x9acd_32ff),
    ("transparent", 0x0000_0000),
];
