// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! App themes: the 23 `styles.css` palettes as token tables, the `theme.ts` registry and
//! resolve rules, CSS color parsing, and the mapping onto egui [`egui::Visuals`].
//!
//! Token lookup order for a palette is: its own block, then the shared `@derived` block, then
//! the shared `@shape` block, matching how the CSS cascade sees `:root` declarations.

mod color;
#[cfg(test)]
mod css;
mod tokens;
pub(crate) mod value;

use egui::{Color32, CornerRadius, Stroke};

use crate::look;

pub use color::parse_color;
pub use tokens::THEMES;

/// One `:root[data-theme="<id>"]` palette block from `styles.css`.
#[derive(Debug)]
pub struct Palette {
    /// The `data-theme` id, e.g. `lucid-dark`.
    pub id: &'static str,
    /// `color-scheme:dark` in the block.
    pub dark: bool,
    /// `(name, value)`: CSS custom property name without `--`, raw CSS value.
    pub tokens: &'static [(&'static str, &'static str)],
}

/// Max `var()` nesting followed before giving up (cycles land here).
const VAR_DEPTH: u8 = 8;

impl Palette {
    /// Raw CSS value of `token` (no `--`), looked up in this palette, then `@derived`, then `@shape`.
    pub fn raw(&self, token: &str) -> Option<&'static str> {
        [self.tokens, tokens::DERIVED, tokens::SHAPE]
            .into_iter()
            .flatten()
            .find(|(k, _)| *k == token)
            .map(|(_, v)| *v)
    }

    /// `token`'s value with every `var(--x)` replaced by `x`'s resolved value.
    /// `None` when the token or a referenced token without fallback is missing, or nesting
    /// passes 8 levels.
    pub fn resolve(&self, token: &str) -> Option<String> {
        self.expand(self.raw(token)?, VAR_DEPTH)
    }

    fn expand(&self, value: &str, depth: u8) -> Option<String> {
        let mut out = String::with_capacity(value.len());
        let mut rest = value;
        while let Some(at) = rest.find("var(") {
            out.push_str(&rest[..at]);
            let inner_start = at + 4;
            let close = matching_paren(&rest[inner_start..])? + inner_start;
            let inner = &rest[inner_start..close];
            let (name, fallback) = match inner.split_once(',') {
                Some((n, f)) => (n.trim(), Some(f.trim())),
                None => (inner.trim(), None),
            };
            let name = name.strip_prefix("--")?;
            let next = depth.checked_sub(1)?;
            let sub = match self.raw(name) {
                Some(v) => self.expand(v, next)?,
                None => self.expand(fallback?, next)?,
            };
            out.push_str(&sub);
            rest = &rest[close + 1..];
        }
        out.push_str(rest);
        Some(out)
    }

    /// `token` as a color. Accepts what [`parse_color`] accepts after `var()` resolution, plus
    /// a bare `R G B` channel triplet (the `--*-rgb` tokens). `None` for anything else,
    /// including `color-mix()`, gradients and unknown tokens.
    pub fn color(&self, token: &str) -> Option<Color32> {
        let v = self.resolve(token)?;
        parse_color(&v).or_else(|| color::parse_triplet(&v))
    }

    /// `token` as a length in px (`12px` or a unitless number). `None` for other units.
    pub fn spacing(&self, token: &str) -> Option<f32> {
        let v = self.resolve(token)?;
        let v = v.trim();
        v.strip_suffix("px").unwrap_or(v).trim().parse().ok()
    }

    /// `token` as a whole-px radius for egui's `u8` corner radii.
    fn radius(&self, token: &str) -> Option<CornerRadius> {
        let v = self.resolve(token)?;
        let v = v.trim();
        v.strip_suffix("px")
            .unwrap_or(v)
            .parse::<u8>()
            .ok()
            .map(CornerRadius::same)
    }
}

/// Byte index of the `)` closing an already-opened paren in `s`.
fn matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(i),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Every palette, in `styles.css` order.
pub fn palettes() -> &'static [Palette] {
    tokens::PALETTES
}

/// The palette with `data-theme` id `id`.
pub fn palette(id: &str) -> Option<&'static Palette> {
    tokens::PALETTES.iter().find(|p| p.id == id)
}

/// The base palette (the bare `:root`).
///
/// # Panics
///
/// Never: the drift test pins `lucid-dark` in the generated table.
pub fn lucid_dark() -> &'static Palette {
    palette(DEFAULT_THEME_ID).expect("styles.css declares lucid-dark; the drift test pins it")
}

/// The light counterpart of [`lucid_dark`].
///
/// # Panics
///
/// Never: the drift test pins `lucid-light` in the generated table.
pub fn lucid_light() -> &'static Palette {
    palette(OS_LIGHT_THEME_ID).expect("styles.css declares lucid-light; the drift test pins it")
}

/// Sets egui visuals from `p`'s tokens and switches `ctx` to `p`'s dark/light theme.
///
/// Mapping: `bg-1` panel, `bg-2` window/faint, `bg-sunk` extreme (text-edit ground),
/// `bg-code` code, `txt*` text, `accent` selection at 34% (the CSS `::selection` mix),
/// `bg-3`/`bg-4`/`accent-deep` widget idle/hover/press, `line*` borders, `cyan` links,
/// `amber`/`red` warn/error, `r-sm`/`r-md`/`r-lg` radii. A token that fails to parse
/// keeps egui's default for that slot.
///
/// With the kit's look on ([`look::enable`]) it also sets text sizes, spacing and scrollbars.
pub fn apply(ctx: &egui::Context, p: &Palette) {
    look::enable(ctx);
    look::set_current(ctx, p);
    let theme = if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    let mut vis = theme.default_visuals();
    let set_color = |t: &str, slot: &mut Color32| {
        if let Some(col) = p.color(t) {
            *slot = col;
        }
    };
    let set_radius = |t: &str, slot: &mut CornerRadius| {
        if let Some(rad) = p.radius(t) {
            *slot = rad;
        }
    };
    set_color("bg-1", &mut vis.panel_fill);
    set_color("bg-2", &mut vis.window_fill);
    set_color("bg-2", &mut vis.faint_bg_color);
    set_color("bg-sunk", &mut vis.extreme_bg_color);
    set_color("bg-code", &mut vis.code.bg_color);
    set_color("line", &mut vis.window_stroke.color);
    set_color("cyan", &mut vis.hyperlink_color);
    set_color("amber", &mut vis.warn_fg_color);
    set_color("red", &mut vis.error_fg_color);
    set_radius("r-lg", &mut vis.window_corner_radius);
    set_radius("r-md", &mut vis.menu_corner_radius);
    set_radius("r-sm", &mut vis.code.corner_radius);
    vis.code.text_color = p.color("txt-code");
    vis.weak_text_color = p.color("txt-3");
    if let Some(a) = p.color("accent") {
        vis.selection.bg_fill = a.gamma_multiply(0.34);
    }
    set_color("txt", &mut vis.selection.stroke.color);
    set_color("txt", &mut vis.text_cursor.stroke.color);

    let w = &mut vis.widgets;
    for (wv, bg, line, fg) in [
        (&mut w.noninteractive, "bg-2", "line-soft", "txt"),
        (&mut w.inactive, "bg-3", "line", "txt-2"),
        (&mut w.hovered, "bg-4", "line-strong", "txt"),
        (&mut w.active, "bg-4", "accent", "txt"),
        (&mut w.open, "bg-3", "line-strong", "txt"),
    ] {
        set_color(bg, &mut wv.bg_fill);
        set_color(bg, &mut wv.weak_bg_fill);
        set_color(line, &mut wv.bg_stroke.color);
        set_color(fg, &mut wv.fg_stroke.color);
        set_radius("r-sm", &mut wv.corner_radius);
    }
    if vis.widgets.noninteractive.bg_stroke.width <= 0.0 {
        vis.widgets.noninteractive.bg_stroke =
            Stroke::new(1.0, vis.widgets.noninteractive.bg_stroke.color);
    }
    if look::enabled(ctx) {
        look::restyle(look::look(ctx), &mut vis);
        ctx.style_mut_of(theme, look::respace);
    }
    ctx.set_visuals_of(theme, vis);
    ctx.set_theme(theme);
}

/// A theme's light/dark scheme (`ThemeDef.scheme` in theme.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scheme {
    /// Dark ground.
    Dark,
    /// Light ground.
    Light,
}

/// One entry of theme.ts `THEMES`.
#[derive(Debug)]
pub struct ThemeDef {
    /// Stable persisted key, kebab-case.
    pub id: &'static str,
    /// One-line UI label.
    pub label: &'static str,
    /// Dark or light.
    pub scheme: Scheme,
    /// One short sentence for the settings row.
    pub blurb: &'static str,
    /// Picker chip preview: `--bg-0`, `--accent`, `--txt` hexes, kept in sync by hand in theme.ts.
    pub swatch: [&'static str; 3],
    /// Special (seasonal) palette, kept out of the base picker grid.
    pub special: bool,
}

/// theme.ts `DEFAULT_THEME_ID`.
pub const DEFAULT_THEME_ID: &str = "lucid-dark";
/// theme.ts `SYSTEM_THEME_ID`: the explicit "follow my OS" choice.
pub const SYSTEM_THEME_ID: &str = "system";
/// Where an OS "prefers light" hint lands for a `system` user.
const OS_LIGHT_THEME_ID: &str = "lucid-light";

fn theme_by_id(id: &str) -> Option<&'static ThemeDef> {
    THEMES.iter().find(|t| t.id == id)
}

/// theme.ts `resolveTheme`: a known id wins; `system` follows `prefers_light`; anything else
/// (unset, empty, retired) is the default, never the OS hint. `os` is the OS color-scheme
/// preference (theme.ts `prefersLight`).
///
/// # Panics
///
/// Never: both fallback ids are in `THEMES` (the golden test pins it).
pub fn resolve_theme(id: Option<&str>, os: Scheme) -> &'static ThemeDef {
    if let Some(t) = id.and_then(theme_by_id) {
        return t;
    }
    let fallback = if id == Some(SYSTEM_THEME_ID) && os == Scheme::Light {
        OS_LIGHT_THEME_ID
    } else {
        DEFAULT_THEME_ID
    };
    theme_by_id(fallback).expect("both fallback ids are in THEMES; the golden test pins it")
}

/// theme.ts `themeAttr`: the `data-theme` value, always an id with a palette.
pub fn theme_attr(id: &str) -> &'static str {
    resolve_theme(Some(id), Scheme::Dark).id
}

/// theme.ts `monacoThemeFor`: `lucid-light` for light themes, else `lucid-dark`.
pub fn monaco_theme_for(id: &str) -> &'static str {
    match resolve_theme(Some(id), Scheme::Dark).scheme {
        Scheme::Light => OS_LIGHT_THEME_ID,
        Scheme::Dark => DEFAULT_THEME_ID,
    }
}

/// theme.ts `themeGroups`: non-special themes grouped dark first, empty groups dropped.
pub fn theme_groups() -> Vec<(Scheme, Vec<&'static ThemeDef>)> {
    [Scheme::Dark, Scheme::Light]
        .into_iter()
        .map(|s| {
            let ts = THEMES
                .iter()
                .filter(|t| t.scheme == s && !t.special)
                .collect::<Vec<_>>();
            (s, ts)
        })
        .filter(|(_, ts)| !ts.is_empty())
        .collect()
}

#[cfg(test)]
mod tests;
