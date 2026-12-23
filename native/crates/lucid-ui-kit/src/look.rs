// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The look of the app under one theme, evaluated from `styles.css`: every color token as a typed field
//! and, per component, its metrics and its face in each state. [`look`] hands out the current one.
//!
//! [`enable`] is the switch: until the app calls it the older widgets keep egui's stock drawing.

use std::sync::OnceLock;

use egui::{Color32, Context, Id, Margin, Painter, Rect, Shape, Stroke, StrokeKind, Vec2};

use crate::fonts;
use crate::paint::{BoxShadow, Fill, fill_shape, mix, shadow_shape};
use crate::theme::value::{background, color, px, rule, shadows, split_top};
use crate::theme::{Palette, lucid_dark, palettes};
use crate::type_scale::{BODY_LINE, BODY_SPACING, Line, TypeStyle};

fn outline_shape(rect: Rect, radius: f32, s: Stroke, kind: StrokeKind, opacity: f32) -> Shape {
    let s = Stroke::new(s.width, s.color.gamma_multiply(opacity));
    Shape::rect_stroke(rect, radius, s, kind)
}

/// The CSS properties a [`Face`] is built from.
const FACE_PROPS: &[&str] = &[
    "background",
    "background-color",
    "color",
    "border",
    "border-color",
    "border-radius",
    "box-shadow",
    "outline",
    "outline-offset",
    "opacity",
    "transform",
    "filter",
];

/// How a box is painted in one state: CSS `background`, `border`, `box-shadow`, `color` and friends.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Face {
    /// Background layers, bottom first.
    pub fills: Vec<Fill>,
    /// Border, inside the box.
    pub border: Stroke,
    /// Text and icon color.
    pub text: Color32,
    /// Corner radius; more than half the box is a pill.
    pub radius: f32,
    /// `box-shadow`, first on top.
    pub shadows: Vec<BoxShadow>,
    /// `outline` and its offset.
    pub outline: Option<(Stroke, f32)>,
    /// `opacity`.
    pub opacity: f32,
    /// `transform: translateY(..)`.
    pub shift_y: f32,
    /// `filter: brightness(..)`, already applied to the colors once the face is built.
    brightness: f32,
}

impl Face {
    fn new(text: Color32) -> Self {
        Self {
            fills: Vec::new(),
            border: Stroke::NONE,
            text,
            radius: 0.0,
            shadows: Vec::new(),
            outline: None,
            opacity: 1.0,
            shift_y: 0.0,
            brightness: 1.0,
        }
    }

    /// Paints the box (not its content) in `rect`.
    pub fn paint(&self, painter: &Painter, rect: Rect) {
        painter.add(self.shape(painter, rect, 1.0));
    }

    /// The shapes of the box at `opacity`.
    pub(crate) fn shape(&self, painter: &Painter, rect: Rect, opacity: f32) -> Shape {
        let rect = rect.translate(egui::vec2(0.0, self.shift_y));
        let inner = rect.shrink(self.border.width);
        let inner_radius = (self.radius - self.border.width).max(0.0);
        let shadow = |s: &BoxShadow| {
            if s.inset {
                shadow_shape(painter, inner, inner_radius, s, opacity)
            } else {
                shadow_shape(painter, rect, self.radius, s, opacity)
            }
        };
        let mut out: Vec<Shape> = Vec::with_capacity(self.shadows.len() + self.fills.len() + 2);
        out.extend(self.shadows.iter().rev().filter(|s| !s.inset).map(shadow));
        out.extend(
            self.fills
                .iter()
                .map(|f| fill_shape(painter, rect, self.radius.into(), f, opacity)),
        );
        out.extend(self.shadows.iter().rev().filter(|s| s.inset).map(shadow));
        if self.border.width > 0.0 && self.border.color.a() > 0 {
            out.push(outline_shape(
                rect,
                self.radius,
                self.border,
                StrokeKind::Inside,
                opacity,
            ));
        }
        if let Some((stroke, offset)) = self.outline {
            let rect = rect.expand(offset);
            out.push(outline_shape(
                rect,
                self.radius + offset,
                stroke,
                StrokeKind::Outside,
                opacity,
            ));
        }
        Shape::Vec(out)
    }

    /// Applies CSS declarations in order, later ones winning. The ones that are not about the face (layout,
    /// type, motion) are skipped.
    fn apply(&mut self, p: &Palette, decls: &[(&str, &str)], context: &str) {
        for (name, raw) in decls.iter().filter(|(n, _)| FACE_PROPS.contains(n)) {
            let value = p
                .expand_value(raw)
                .unwrap_or_else(|| panic!("{} {context}: {name}:{raw} has an unknown var()", p.id));
            assert!(
                self.declare(name, &value).is_some(),
                "{} {context}: cannot read {name}:{value}",
                p.id
            );
        }
    }

    /// `Some` when the declaration was understood.
    fn declare(&mut self, name: &str, value: &str) -> Option<()> {
        match name {
            "background" | "background-color" => self.fills = background(value)?,
            "color" if matches!(value, "inherit" | "currentColor") => {}
            "color" => self.text = color(value)?,
            "border" => {
                self.border = match split_top(value, ' ')[..] {
                    ["0" | "none"] => Stroke::NONE,
                    [w, "solid" | "dashed", c] => Stroke::new(px(w)?, color(c)?),
                    _ => return None,
                }
            }
            "border-color" => self.border.color = color(value)?,
            // `0 3px 3px 0` and percentages: such accents are painted by their part.
            "border-radius" => {
                self.radius = match value {
                    "50%" => 999.0,
                    "inherit" => self.radius,
                    v => px(v.split(' ').next()?)?,
                }
            }
            "box-shadow" => self.shadows = shadows(value)?,
            "outline" => {
                self.outline = match split_top(value, ' ')[..] {
                    ["none"] => None,
                    [w, "solid", c] => Some((Stroke::new(px(w)?, color(c)?), 0.0)),
                    _ => return None,
                }
            }
            "outline-offset" => {
                if let Some(o) = &mut self.outline {
                    o.1 = px(value)?;
                }
            }
            "opacity" => self.opacity = value.parse().ok()?,
            "transform" => {
                self.shift_y = value
                    .split_once("translateY(")
                    .and_then(|(_, r)| px(r.split(')').next()?))
                    .unwrap_or(0.0);
            }
            "filter" => {
                // A later `filter` replaces an earlier one, so this is applied once, at the end.
                self.brightness = match value.split_once("brightness(") {
                    Some((_, r)) => r.split(')').next()?.parse().ok()?,
                    None => 1.0,
                };
            }
            _ => return None,
        }
        Some(())
    }

    fn brighten(&mut self, by: f32) {
        let f = |c: Color32| {
            let [r, g, b, a] = c.to_array();
            let ch = |x: u8| crate::paint::to_u8(f32::from(x) * by).min(a);
            Color32::from_rgba_premultiplied(ch(r), ch(g), ch(b), a)
        };
        self.fills = self.fills.iter().map(|l| l.map(f)).collect();
        self.border.color = f(self.border.color);
        self.text = f(self.text);
        for s in &mut self.shadows {
            s.color = f(s.color);
        }
    }
}

/// What a control looks like right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[expect(clippy::exhaustive_enums, reason = "the states every part has")]
pub enum State {
    /// At rest.
    Rest,
    /// Under the pointer.
    Hover,
    /// Reached with the keyboard.
    Focus,
    /// Held down.
    Pressed,
    /// The chosen one of its group.
    Selected,
    /// Not available.
    Disabled,
}

impl State {
    /// Every state.
    pub const ALL: [Self; 6] = [
        Self::Rest,
        Self::Hover,
        Self::Focus,
        Self::Pressed,
        Self::Selected,
        Self::Disabled,
    ];
}

/// A component's metrics and its face in every state.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Part {
    /// `padding`, inside the border.
    pub pad: MarginPx,
    /// `gap` between its children.
    pub gap: f32,
    /// `width` and `height` (or their `min-`); 0 where CSS sets none.
    pub size: Vec2,
    /// Its text style.
    pub text: TypeStyle,
    /// At rest.
    pub rest: Face,
    /// Under the pointer.
    pub hover: Face,
    /// Keyboard focus.
    pub focus: Face,
    /// Held down.
    pub pressed: Face,
    /// Chosen.
    pub selected: Face,
    /// Chosen and under the pointer.
    pub selected_hover: Face,
    /// Disabled.
    pub disabled: Face,
}

impl Part {
    /// The face for `state`.
    pub fn face(&self, state: State) -> &Face {
        match state {
            State::Rest => &self.rest,
            State::Hover => &self.hover,
            State::Focus => &self.focus,
            State::Pressed => &self.pressed,
            State::Selected => &self.selected,
            State::Disabled => &self.disabled,
        }
    }

    /// Padding plus border, as an egui margin.
    pub fn margin(&self) -> Margin {
        self.pad.with_border(self.rest.border.width)
    }

    /// The height CSS gives the box around one line of its text (or `min-height`/`height`).
    pub fn height(&self) -> f32 {
        self.outer_height(self.text.line_px())
    }

    /// The height of the box around content `inner` tall.
    pub fn outer_height(&self, inner: f32) -> f32 {
        (inner + self.pad.top + self.pad.bottom + 2.0 * self.rest.border.width).max(self.size.y)
    }
}

/// CSS padding in px.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[expect(clippy::exhaustive_structs, reason = "the four sides")]
pub struct MarginPx {
    /// Top.
    pub top: f32,
    /// Right.
    pub right: f32,
    /// Bottom.
    pub bottom: f32,
    /// Left.
    pub left: f32,
}

impl MarginPx {
    fn parse(value: &str) -> Option<Self> {
        let v: Vec<f32> = split_top(value, ' ')
            .into_iter()
            .map(px)
            .collect::<Option<_>>()?;
        let (top, right, bottom, left) = match v[..] {
            [all] => (all, all, all, all),
            [y, x] => (y, x, y, x),
            [top, x, bottom] => (top, x, bottom, x),
            [top, right, bottom, left] => (top, right, bottom, left),
            _ => return None,
        };
        Some(Self {
            top,
            right,
            bottom,
            left,
        })
    }

    /// As an egui margin with `border` added on every side.
    pub fn with_border(self, border: f32) -> Margin {
        let side = |x: f32| px_i8(x + border);
        Margin {
            left: side(self.left),
            right: side(self.right),
            top: side(self.top),
            bottom: side(self.bottom),
        }
    }
}

/// A length for egui's `i8` margins, rounded.
pub(crate) fn px_i8(x: f32) -> i8 {
    i8::try_from(crate::paint::to_u8(x)).unwrap_or(i8::MAX)
}

/// What an element inherits before its own rules apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Element {
    /// A `div` or `span`: the body's font.
    Text,
    /// A `button` or `input`: the browser resets line height and letter spacing.
    Control,
}

/// The text style of `rules` applied in order on `element`.
pub(crate) fn type_of(element: Element, rules: &[&str]) -> TypeStyle {
    let mut t = TypeStyle::new(15.0);
    if element == Element::Control {
        t.size = 13.333;
        t.line = Line::Normal;
        t.spacing = 0.0;
    }
    for (name, value) in rules.iter().flat_map(|r| rule(r)) {
        match *name {
            "font" if *value == "inherit" => {
                t.size = 15.0;
                t.line = BODY_LINE;
            }
            "font-size" => t.size = px(value).unwrap_or(t.size),
            "font-weight" => t.weight = value.parse().unwrap_or(t.weight),
            "font-family" => t.mono = value.contains("--mono"),
            "font-variant-numeric" => t.tabular = value.contains("tabular-nums"),
            "text-transform" => t.upper = *value == "uppercase",
            "line-height" => {
                t.line = match (px(value), value.parse()) {
                    (Some(p), _) => Line::Px(p),
                    (None, Ok(n)) => Line::Times(n),
                    (None, Err(_)) => Line::Normal,
                }
            }
            "letter-spacing" => {
                let em = |v: &str| v.strip_suffix("em")?.parse::<f32>().ok();
                t.spacing = em(value)
                    .map(|e| e * t.size)
                    .or_else(|| px(value))
                    .unwrap_or(0.0);
                if (t.size - 15.0).abs() < 0.01 && *value == ".002em" {
                    t.spacing = BODY_SPACING;
                }
            }
            _ => {}
        }
    }
    t
}

/// The extra rules each state adds to the rest rules, in cascade order.
#[derive(Clone, Copy, Default)]
struct States {
    hover: &'static [&'static str],
    focus: &'static [&'static str],
    pressed: &'static [&'static str],
    selected: &'static [&'static str],
    selected_hover: &'static [&'static str],
    disabled: &'static [&'static str],
}

const STATIC: States = States {
    hover: &[],
    focus: &[],
    pressed: &[],
    selected: &[],
    selected_hover: &[],
    disabled: &[],
};

struct Builder {
    palette: &'static Palette,
    /// What `color` inherits: `--txt`.
    text: Color32,
    ring: Vec<BoxShadow>,
}

impl Builder {
    fn face(&self, rules: &[&str], extra: &[&str]) -> Face {
        let mut f = Face::new(self.text);
        for r in rules.iter().chain(extra) {
            f.apply(self.palette, rule(r), r);
        }
        f.brighten(f.brightness);
        f
    }

    fn part(&self, element: Element, rules: &'static [&'static str], s: States) -> Part {
        let rest = self.face(rules, &[]);
        let hover = self.face(rules, s.hover);
        // `:active` implies `:hover`. A part CSS gives no `:active` look keeps its hover face.
        let pressed_rules: Vec<&str> = s.hover.iter().chain(s.pressed).copied().collect();
        let pressed = self.face(rules, &pressed_rules);
        let mut focus = self.face(rules, s.focus);
        if focus.outline.is_none() && s.focus.is_empty() {
            // The global `:focus-visible` ring. CSS loses it on parts whose own `box-shadow` comes
            // later in the file (the Send button shows no focus at all); here it always shows.
            focus.shadows.splice(0..0, self.ring.iter().copied());
            if focus.radius <= 0.0 {
                focus.radius = 4.0;
            }
        }
        let selected = self.face(rules, s.selected);
        let selected_hover = if s.selected_hover.is_empty() {
            selected.clone()
        } else {
            let all: Vec<&str> = s.selected.iter().chain(s.selected_hover).copied().collect();
            self.face(rules, &all)
        };
        let mut disabled = self.face(rules, s.disabled);
        if s.disabled.is_empty() {
            // styles.css dims disabled controls to .45, .5 or .55 by place; .5 is the common one.
            disabled.opacity = 0.5;
        }
        let mut part = Part {
            pad: MarginPx::default(),
            gap: 0.0,
            size: Vec2::ZERO,
            text: type_of(element, rules),
            rest,
            hover,
            focus,
            pressed,
            selected,
            selected_hover,
            disabled,
        };
        for (name, value) in rules.iter().flat_map(|r| rule(r)) {
            match *name {
                "padding" => part.pad = MarginPx::parse(value).unwrap_or(part.pad),
                "gap" => part.gap = px(value).unwrap_or(0.0),
                "width" | "min-width" => part.size.x = px(value).unwrap_or(part.size.x),
                "height" | "min-height" => part.size.y = px(value).unwrap_or(part.size.y),
                _ => {}
            }
        }
        part
    }
}

macro_rules! look {
    (
        colors { $($color:ident = $token:literal),* $(,)? }
        shadows { $($shadow:ident = $stoken:literal),* $(,)? }
        parts { $($(#[$doc:meta])* $part:ident: $element:ident [$($rule:literal),+] $({ $($state:ident: [$($extra:literal),+]),+ $(,)? })?;)* }
    ) => {
        /// The app's look under one theme. Fields named after a token hold that `--token`.
        #[derive(Clone, Debug, PartialEq)]
        #[non_exhaustive]
        pub struct Look {
            /// The palette it was built from.
            pub id: &'static str,
            /// Whether the theme is dark.
            pub dark: bool,
            $(#[doc = concat!("`--", $token, "`.")] pub $color: Color32,)*
            $(#[doc = concat!("`--", $stoken, "`.")] pub $shadow: Vec<BoxShadow>,)*
            $($(#[$doc])* pub $part: Part,)*
        }

        impl Look {
            fn build(p: &'static Palette) -> Self {
                let token = |t: &str| p.color(t).unwrap_or_else(|| panic!("{}: --{t} is not a color", p.id));
                let list = |t: &str| {
                    p.resolve(t)
                        .and_then(|v| shadows(&v))
                        .unwrap_or_else(|| panic!("{}: --{t} is not a shadow list", p.id))
                };
                let b = Builder { palette: p, text: token("txt"), ring: list("ring") };
                Self {
                    id: p.id,
                    dark: p.dark,
                    $($color: token($token),)*
                    $($shadow: list($stoken),)*
                    $($part: b.part(
                        Element::$element,
                        &[$($rule),+],
                        States { $($($state: &[$($extra),+],)+)? ..STATIC },
                    ),)*
                }
            }

            /// `(name, part)` for every part, in declaration order.
            pub fn parts(&self) -> Vec<(&'static str, &Part)> {
                vec![$((stringify!($part), &self.$part)),*]
            }
        }

        #[cfg(test)]
        const COLOR_TOKENS: &[&str] = &[$($token),*];
    };
}

look! {
    colors {
        bg_0 = "bg-0", bg_1 = "bg-1", bg_2 = "bg-2", bg_3 = "bg-3", bg_4 = "bg-4",
        bg_glow = "bg-glow", bg_sunk = "bg-sunk", bg_code = "bg-code", bg_code_2 = "bg-code-2",
        bg_editor = "bg-editor", bg_elev = "bg-elev", bg_kg = "bg-kg", bg_fade = "bg-fade",
        check_1 = "check-1", check_2 = "check-2",
        tb_1 = "tb-1", tb_2 = "tb-2", tb_3 = "tb-3", sb_1 = "sb-1", sb_2 = "sb-2", sb_3 = "sb-3",
        scroll_thumb = "scroll-thumb", scroll_thumb_h = "scroll-thumb-h", scroll_thumb_a = "scroll-thumb-a",
        line = "line", line_soft = "line-soft", line_strong = "line-strong",
        txt = "txt", txt_2 = "txt-2", txt_3 = "txt-3", txt_4 = "txt-4", txt_code = "txt-code",
        accent = "accent", accent_2 = "accent-2", accent_deep = "accent-deep",
        cyan = "cyan", cyan_2 = "cyan-2",
        green = "green", amber = "amber", red = "red", blue = "blue",
        red_mid = "red-mid", red_deep = "red-deep",
        red_txt = "red-txt", red_txt_2 = "red-txt-2", amber_txt = "amber-txt", amber_txt_2 = "amber-txt-2",
        green_txt = "green-txt", green_txt_2 = "green-txt-2", blue_txt = "blue-txt", blue_2 = "blue-2",
        cyan_txt = "cyan-txt",
        violet = "violet", violet_2 = "violet-2", violet_ic = "violet-ic", violet_txt = "violet-txt",
        hero = "hero", hero_txt = "hero-txt",
        tint = "tint", shade = "shade", on_fill = "on-fill", on_amber = "on-amber",
        sh = "sh-rgb", scrim = "scrim-rgb", scrim_2 = "scrim-2-rgb", glass = "glass-rgb",
        accent_dim = "accent-dim", cyan_dim = "cyan-dim", green_dim = "green-dim",
        amber_dim = "amber-dim", red_dim = "red-dim", blue_dim = "blue-dim",
    }
    shadows {
        shadow = "shadow", shadow_sm = "shadow-sm", shadow_md = "shadow-md", shadow_lg = "shadow-lg",
        emboss = "emboss", ring = "ring",
    }
    parts {
        /// `body`: the window ground, with its glow top right.
        body: Text ["body"];
        /// `.btn-mini`, the button.
        button: Control [".btn-mini"] { hover: [".btn-mini:hover"] };
        /// `.btn-mini.ok`.
        button_ok: Control [".btn-mini"] { hover: [".btn-mini:hover", ".btn-mini.ok:hover"] };
        /// `.btn-mini.danger`.
        button_danger: Control [".btn-mini", ".btn-mini.danger"]
            { hover: [".btn-mini:hover", ".btn-mini.danger", ".btn-mini.danger:hover"] };
        /// `.btn-mini.warn`.
        button_warn: Control [".btn-mini", ".btn-mini.warn"]
            { hover: [".btn-mini:hover", ".btn-mini.warn", ".btn-mini.warn:hover"] };
        /// `.btn-mini.armed`: the second press of a destructive button.
        button_armed: Control [".btn-mini", ".btn-mini.armed"] { hover: [".btn-mini:hover", ".btn-mini.armed"] };
        /// `.perm-btn`: the answer to a question.
        button_large: Control [".perm-btn"] { hover: [".perm-btn:hover"] };
        /// `.perm-btn.ok`: the accent button.
        button_primary: Control [".perm-btn", ".perm-btn.ok"] { hover: [".perm-btn:hover", ".perm-btn.ok:hover"] };
        /// `.perm-btn.no`.
        button_refuse: Control [".perm-btn"] { hover: [".perm-btn:hover", ".perm-btn.no:hover"] };
        /// `.coach-btn`: an outline button.
        button_outline: Control [".coach-btn"] { hover: [".coach-btn:hover"] };
        /// `.share-hosted-cta`: the one big call to action of a panel.
        button_hero: Control [".share-hosted-cta"] {
            hover: [".share-hosted-cta:hover"], focus: [".share-hosted-cta:focus-visible"],
            pressed: [".share-hosted-cta:active"],
        };
        /// `.btn-link`.
        button_link: Control [".btn-link"];
        /// `.btn-mini.btn-icon`: a boxed icon.
        icon_boxed: Control [".btn-mini", ".btn-mini.btn-icon"] { hover: [".btn-mini:hover"] };
        /// `.fb-x`: the plain icon button (close, more).
        icon_ghost: Control [".fb-x"] { hover: [".fb-x:hover"] };
        /// `.side-new`: a small filled icon button.
        icon_small: Control [".side-new"] {
            hover: [".side-new:hover"], focus: [".side-new:focus-visible"], pressed: [".side-new:active"],
        };
        /// `.win-ctrls button`.
        icon_window: Control [".win-ctrls button"] { hover: [".win-ctrls button:hover"], pressed: [".win-ctrls button:active"] };
        /// `.win-ctrls button.close`.
        icon_window_close: Control [".win-ctrls button"]
            { hover: [".win-ctrls button:hover", ".win-ctrls button.close:hover"] };
        /// `.rail-btn`.
        icon_rail: Control [".rail-btn"] {
            hover: [".rail-btn:hover"], focus: [".rail-btn:focus-visible"], pressed: [".rail-btn:active"],
            selected: [".rail-btn.active"], selected_hover: [".rail-btn.active:hover"],
        };
        /// `.rail-btn.active::before`: the bar at the rail's edge.
        rail_bar: Text [".rail-btn.active::before"];
        /// `.ctool.ctool-icon`: a tool under the prompt box.
        icon_tool: Control [".ctool", ".ctool-icon"] {
            hover: [".ctool:hover"], pressed: [".ctool:active"], selected: [".ctool.on"],
        };
        /// `.send-btn`.
        icon_send: Control [".send-btn"] {
            hover: [".send-btn:hover"], pressed: [".send-btn:active"], disabled: [".send-btn:disabled"],
        };
        /// `.send-btn.stop`.
        icon_stop: Control [".send-btn", ".send-btn.stop"] {
            hover: [".send-btn:hover", ".send-btn.stop", ".send-btn.stop:hover"],
            pressed: [".send-btn:active", ".send-btn.stop:hover"],
        };
        /// `.toast .h button`.
        icon_toast: Control [".toast .h button"] { hover: [".toast .h button:hover"] };
        /// `.titlebar .tb-chip`: the title bar's pill buttons.
        pill_button: Control [".titlebar .tb-chip"] { hover: [".titlebar .tb-chip:hover"] };
        /// `.titlebar .model-badge`.
        model_badge: Control [".model-badge", ".titlebar .model-badge"]
            { hover: [".titlebar .model-badge:hover"], pressed: [".titlebar .model-badge:active"] };
        /// `.titlebar .model-badge .dot`.
        model_dot: Text [".model-badge .dot", ".titlebar .model-badge .dot"];
        /// `.chip`: a figure with its label.
        chip: Text [".chip"];
        /// `.chip.alert`, at the rest frame of its pulse.
        chip_alert: Text [".chip"];
        /// `.chip .n`.
        chip_figure: Text [".chip .n"];
        /// `.chip .l`.
        chip_label: Text [".chip .l"];
        /// `.kv`: a small fact.
        kv: Text [".kv"];
        /// `.pill`: a verdict.
        pill: Text [".pill"];
        /// `.pill.quarantined`.
        pill_red: Text [".pill", ".pill.quarantined"];
        /// `.pill.suspicious`.
        pill_amber: Text [".pill", ".pill.suspicious"];
        /// `.pill.trusted`.
        pill_green: Text [".pill", ".pill.trusted"];
        /// `.pill.untrusted`.
        pill_blue: Text [".pill", ".pill.untrusted"];
        /// `.pill.low`.
        pill_neutral: Text [".pill", ".pill.low"];
        /// `.abadge.ok`.
        badge_green: Text [".abadge", ".abadge.ok"];
        /// `.abadge.set`.
        badge_cyan: Text [".abadge", ".abadge.set"];
        /// `.abadge.none`.
        badge_neutral: Text [".abadge", ".abadge.none"];
        /// `.abadge` alone: a word in bold, without a box of its own color.
        badge_plain: Text [".abadge"];
        /// `.abadge.warn`.
        badge_amber: Text [".abadge", ".abadge.warn"];
        /// `.abadge.danger`.
        badge_red: Text [".abadge", ".abadge.danger"];
        /// `.abadge.acct`.
        badge_accent: Text [".abadge", ".abadge.acct"];
        /// `.rail-btn .badge`: a count on a rail icon.
        count: Text [".rail-btn .badge"];
        /// `.rail-btn .badge.med`.
        count_amber: Text [".rail-btn .badge", ".rail-btn .badge.med"];
        /// `.acc-head .count`: a count in a header.
        count_quiet: Text [".acc-head .count"];
        /// `.seg`: the segmented control's trough.
        seg: Text [".seg"];
        /// `.seg button`.
        seg_item: Control [".seg button"]
            { hover: [".seg button:hover"], selected: [".seg button.on"] };
        /// `.insp-tabs`: the tab strip.
        tabs: Text [".insp-tabs"];
        /// `.insp-tab`.
        tab: Control [".insp-tab"]
            { hover: [".insp-tab:hover"], pressed: [".insp-tab:active"], selected: [".insp-tab.active"] };
        /// `.prov-key`: the text input.
        input: Control [".prov-key"]
            { hover: [".prov-key:hover"], focus: [".prov-key:focus"] };
        /// `.prov-key::placeholder`.
        placeholder: Control [".prov-key::placeholder"];
        /// `.cfg-search`: the search input's box.
        search: Text [".cfg-search"];
        /// `.cfg-search input`.
        search_text: Control [".cfg-search input"];
        /// `.tb-search`: the title bar's search pill.
        search_pill: Control [".tb-search"] { hover: [".tb-search:hover"] };
        /// `.tb-search kbd`: a key cap.
        kbd: Control [".tb-search kbd"];
        /// `.composer`: the prompt box.
        composer: Text [".composer"] { focus: [".composer:focus-within"] };
        /// `.composer textarea`.
        composer_text: Control [".composer textarea"];
        /// `.sess`: a session row, two lines.
        row_session: Text [".sess"] { hover: [".sess:hover"], selected: [".sess.active"] };
        /// `.sess.active::before`: the bar at a chosen row's edge.
        row_bar: Text [".sess.active::before"];
        /// `.cfg-opt`: an option row.
        row_option: Text [".cfg-opt"] { hover: [".cfg-opt:hover"], selected: [".cfg-opt.on"] };
        /// `.pal-item`: a command palette row.
        row_palette: Text [".pal-item"] { hover: [".pal-item.sel"], selected: [".pal-item.sel"] };
        /// `.pal-item.sel::before`.
        row_palette_bar: Text [".pal-item.sel::before"];
        /// `.fb-item`: a file row.
        row_file: Control [".fb-item"] { hover: [".fb-item:hover"] };
        /// `.prov`: a card.
        card: Text [".prov"] { hover: [".prov:hover"], focus: [".prov:focus-within"] };
        /// `.acc`: a collapsible section; selected is open.
        section: Text [".acc"] { selected: [".acc.open"] };
        /// `.acc-head`.
        section_head: Text [".acc-head"] { hover: [".acc-head:hover"] };
        /// `.set-coll`: a settings section; selected is open.
        settings_card: Text [".set-coll"] { selected: [".set-coll.open"] };
        /// `.set-note`.
        note: Text [".set-note"];
        /// `.set-note.ok`.
        note_ok: Text [".set-note", ".set-note.ok"];
        /// `.set-note.warn`.
        note_warn: Text [".set-note", ".set-note.warn"];
        /// `.empty`: an empty state.
        empty: Text [".empty"];
        /// `#tip`.
        tip: Text ["#tip", "#tip.show"];
        /// `.ctx-menu`.
        menu: Text [".ctx-menu"];
        /// `.ctx-it`.
        menu_item: Control [".ctx-it"] { hover: [".ctx-it:hover"], disabled: [".ctx-it:disabled"] };
        /// `.ctx-it .kbd`.
        menu_kbd: Text [".ctx-it .kbd"];
        /// `.popover`: an anchored panel.
        popover: Text [".popover", ".popover.show"];
        /// `.share-dock`: a floating panel; pressed is being dragged.
        dock: Text [".share-dock"] { pressed: [".share-dock.dragging"] };
        /// `.share-dock-head`.
        dock_head: Text [".share-dock-head"];
        /// `.set-head`: a panel's header.
        panel_head: Text [".set-head"];
        /// `#settings` in its window.
        window: Text ["#settings", "#settings[data-layout=\"window\"]"];
        /// `#settings` as a drawer on the right.
        drawer: Text ["#settings", "#settings[data-layout=\"panel\"]"];
        /// `.set-scrim`: behind the window and the drawer.
        scrim_panel: Text [".set-scrim"];
        /// `.modal-ov`: behind a dialog.
        scrim_dialog: Text [".modal-ov"];
        /// `#scrim`: behind the command palette.
        scrim_palette: Text ["#scrim", "#scrim.show"];
        /// `.palette`.
        palette: Text [".palette", ".palette.show"];
        /// `.modal`.
        dialog: Text [".modal"];
        /// `.modal-icon`.
        dialog_icon: Text [".modal-icon"];
        /// `.titlebar`.
        titlebar: Text [".titlebar"];
        /// `.rail`.
        rail: Text [".rail"];
        /// `.sidebar`.
        sidebar: Text [".sidebar"];
        /// `.statusbar`.
        statusbar: Text [".statusbar"];

        // The conversation (`parts/thread.rs`, `markdown/prose.rs`).
        /// `.tchip`: one tool call in an answer.
        tool_chip: Control [".tchip"] { hover: [".tchip:hover"] };
        /// `.tchip.fail`.
        tool_chip_fail: Control [".tchip", ".tchip.fail"] { hover: [".tchip:hover"] };
        /// `.subagent`, `.thoughts` and `.reasoning`: a window of the turn that folds.
        fold: Text [".subagent"];
        /// Its head.
        fold_head: Control [".subagent-head"] { hover: [".subagent-head:hover"] };
        /// `.sa-run`: one run of a delegation.
        run: Text [".sa-run"];
        /// `.sa-run-head`.
        run_head: Control [".sa-run-head"] { hover: [".sa-run-head:hover"] };
        /// `.perm`: a question inside the answer.
        ask: Text [".perm"];
        /// `.perm-egress`: a question docked above the prompt box.
        ask_dock: Text [".perm", ".perm-egress"];
        /// `.perm-egress-target`: what it asks about.
        ask_target: Text [".perm-egress-target"];
        /// `.perm-copy`.
        ask_copy: Control [".perm-copy"] { hover: [".perm-copy:hover"] };
        /// `.perm-egress .eg-allow`.
        ask_allow: Control [".perm-btn", ".perm-egress .perm-btn"] { hover: [".perm-egress .eg-allow:hover"] };
        /// `.perm-egress .eg-danger`: allow for good.
        ask_always: Control [".perm-btn", ".perm-egress .perm-btn", ".perm-egress .eg-danger"]
            { hover: [".perm-egress .eg-danger:hover"] };
        /// `.perm-egress .eg-block`.
        ask_block: Control [".perm-btn", ".perm-egress .perm-btn", ".perm-egress .eg-block"]
            { hover: [".perm-egress .eg-block:hover"] };
        /// `.perm-radar`.
        ask_radar: Control [".perm-radar"] { hover: [".perm-radar:hover"] };
        /// `.evt`: an event between the messages.
        event: Text [".evt"];
        /// `.evt.block`: the gate quarantined a call.
        event_block: Text [".evt", ".evt.block"] { hover: [".evt.block:hover"] };
        /// `.toolfail .tf-head`.
        fail_badge: Control [".toolfail .tf-head"] { hover: [".toolfail .tf-head:hover"] };
        /// `.report-cta`.
        report: Control [".report-cta"] { hover: [".report-cta:hover"], pressed: [".report-cta:active"] };
        /// `.q-pill`: a staged prompt.
        queued: Text [".q-pill"];
        /// `.q-pill .q-push`.
        queued_push: Control [".q-pill .q-push"] { hover: [".q-pill .q-push:hover"] };
        /// `.checkin-card`.
        checkin: Text [".checkin-card"];
        /// `.hud-dead`: the line of a run that needs help.
        run_alert: Text [".hud-dead"];
        /// `.noresp-card`.
        no_response: Text [".noresp-card"];
        /// `.msg .text pre`: a code block.
        code_block: Text [".msg .text pre"];
        /// `.msg .text code`: code inside a line.
        code_inline: Text [".msg .text code"];
        /// `.code-copy-btn`.
        code_copy: Control [".code-copy-btn"] { hover: [".code-copy-btn:hover"] };
        /// `.code-ide-btn`.
        code_ide: Control [".code-ide-btn"] { hover: [".code-ide-btn:hover"] };

        // Settings (`parts/form.rs`, `areas/settings`).
        /// `.set-coll-h`: a settings card's header button.
        settings_head: Control [".set-coll-h", "#settings .set-coll-h"]
            { hover: [".set-coll-h:hover"], pressed: [".set-coll-h:active"] };
        /// `.set-coll[data-sec="personal"]`: the Personalization card, with its accent glow.
        settings_personal: Text [".set-coll", ".set-coll[data-sec=\"personal\"]"]
            { selected: [".set-coll[data-sec=\"personal\"].open"] };
        /// `.set-search`: the search box in the Settings head.
        settings_search: Text [".set-search"] { focus: [".set-search:focus-within"] };
        /// `.set-nav-it`: a category.
        nav_item: Control [".set-nav-it"]
            { hover: [".set-nav-it:hover"], focus: [".set-nav-it:focus-visible"], selected: [".set-nav-it.on"] };
        /// `.set-tile`: a status tile of the Overview.
        tile: Control [".set-tile"] { hover: [".set-tile:hover"], focus: [".set-tile:focus-visible"] };
        /// `.set-tile-b`: its badge.
        tile_badge: Control [".set-tile-b"];
        /// `.set-tile-b.t-ok`.
        tile_badge_ok: Control [".set-tile-b", ".set-tile-b.t-ok"];
        /// `.set-tile-b.t-warn`.
        tile_badge_warn: Control [".set-tile-b", ".set-tile-b.t-warn"];
        /// `.set-tile-b.t-info`.
        tile_badge_info: Control [".set-tile-b", ".set-tile-b.t-info"];
        /// `.set-tile-b.t-wait`.
        tile_badge_wait: Control [".set-tile-b", ".set-tile-b.t-wait"];
        /// `.set-toggle`: a switch or radio with its text.
        toggle: Text [".set-toggle"] { hover: [".set-toggle:hover"] };
        /// `.set-skel`: a bar that stands for what is still loading.
        skeleton: Text [".set-skel"];
        /// `.prov-acc`: a provider that folds.
        accordion: Text [".prov-acc"] { hover: [".prov-acc:hover"] };
        /// `.role-seg`: a role chip.
        role: Control [".role-seg"] { hover: [".role-seg:hover"], selected: [".role-seg.on"] };
        /// `.role-seg-hero`: the wide chip under them.
        role_hero: Control [".role-seg", ".role-seg-hero"]
            { hover: [".role-seg-hero:hover"], selected: [".role-seg.on", ".role-seg-hero.on"] };
        /// `.psc-kg-hero`: the wide button to the knowledge graphs.
        kg_hero: Control [".role-seg", ".role-seg-hero", ".psc-kg-hero"] { hover: [".psc-kg-hero:hover"] };
        /// `.ws-current`: the folder in use.
        folder: Text [".ws-current"];
        /// `.ws-recent-item`: a recent folder and its remove button.
        recent: Text [".ws-recent-item"] { hover: [".ws-recent-item:hover"] };
        /// `.mcpq-chip`: a filter.
        filter: Control [".mcpq-chip"] { hover: [".mcpq-chip:hover"], selected: [".mcpq-chip.on"] };
        /// `.mcpq-tile`: a server of the catalog.
        catalog_tile: Text [".mcpq-tile"];
        /// `.lp-preset-chip`: fills a form with a known setup.
        preset: Control [".lp-preset-chip"] { hover: [".lp-preset-chip:hover"] };
        /// `.lp-row-wrap`: a saved local provider.
        local_row: Text [".lp-row-wrap"];
        /// `.lp-add`: the dashed form that adds one.
        local_add: Text [".lp-add"];
        /// `.lp-pill`.
        tag: Text [".lp-pill"];
        /// `.lp-pill.ok`.
        tag_ok: Text [".lp-pill", ".lp-pill.ok"];
        /// `.lp-pill.warn`.
        tag_warn: Text [".lp-pill", ".lp-pill.warn"];
        /// `.ds-chip`: a dataset.
        dataset: Text [".ds-chip"]
            { hover: [".ds-chip:hover"], focus: [".ds-chip:focus-visible"], selected: [".ds-chip.on"] };
        /// `.ds-pbtn`: the persona button.
        persona: Control [".ds-pbtn"] { hover: [".ds-pbtn:hover"], selected: [".ds-pbtn.on"] };
        /// `.aq`: the monthly allowance.
        allowance: Text [".aq"];
        /// `.wl-auth`: the credential part of the whitelist form.
        auth_box: Text [".wl-auth"];
        /// `.bg-thumb.empty`: no background image yet.
        thumb: Text [".bg-thumb", ".bg-thumb.empty"];
        /// `.theme-opt`: a theme tile.
        theme_tile: Control [".theme-opt"]
            { hover: [".theme-opt:hover"], focus: [".theme-opt:focus-visible"], selected: [".theme-opt.on"] };
        /// `.season-dd`: the box of the special themes; selected is open.
        season_box: Text [".season-dd"] { selected: [".season-dd.open"] };
        /// `.season-trigger`: its button.
        season_trigger: Control [".season-trigger"] { hover: [".season-trigger:hover"] };
        /// `.season-opt`: one of its rows.
        season_row: Control [".season-opt"]
            { hover: [".season-opt:hover"], focus: [".season-opt:hover"], selected: [".season-opt.on"] };
        /// `.season-kind`: "Holiday" or "Event".
        season_kind: Text [".season-kind"];
        /// `.seg.pscope-seg`: the compartments' trough.
        scope: Text [".seg", ".seg.pscope-seg"];
        /// `.seg-btn.pscope`: a compartment.
        scope_item: Control [".seg button", ".seg-btn.pscope"]
            { hover: [".seg-btn.pscope:hover"], selected: [".seg-btn.pscope.on"] };
        /// `.pscope-note`: what the chosen compartment means.
        scope_note: Text [".pscope-note"];
        /// `.pscope-note.ok`.
        scope_note_ok: Text [".pscope-note", ".pscope-note.ok"];
        /// `.pscope-note.warn`.
        scope_note_warn: Text [".pscope-note", ".pscope-note.warn"];
        /// `.pscope-note.danger`.
        scope_note_danger: Text [".pscope-note", ".pscope-note.danger"];
        /// `.psc`: a count of the store.
        stat: Text [".psc"];

        // The Fleet (`areas/fleet`).
        /// `.share-dock-btn`: the button that puts a dock away.
        dock_button: Control [".share-dock-btn"] { hover: [".share-dock-btn:hover"] };
        /// `.fleet-next`: "Next that needs you".
        fleet_next: Control [".btn-mini", ".fleet-next"] { hover: [".btn-mini:hover", ".fleet-next"] };
        /// `.fleet-hr-lanes`: how many agents run.
        fleet_count: Text [".fleet-headroom", ".fleet-hr-lanes"];
        /// `.fleet-hr-hot`: a meter that has held the line.
        fleet_hot: Text [".fleet-headroom", ".fleet-hr-hot"];
        /// `.fleet-hr-hot.over`.
        fleet_hot_over: Text [".fleet-headroom", ".fleet-hr-hot", ".fleet-hr-hot.over"];
        /// `.fleet-card`: an agent's card, idle or starting.
        lane: Text [".fleet-card"];
        /// `.fleet-card.lane-working`.
        lane_working: Text [".fleet-card", ".fleet-card.lane-working"];
        /// `.fleet-card.lane-awaiting-input`.
        lane_awaiting: Text [".fleet-card", ".fleet-card.lane-awaiting-input"];
        /// `.fleet-card.lane-needs-approval`.
        lane_approval: Text [".fleet-card", ".fleet-card.lane-needs-approval"];
        /// `.fleet-card.lane-done`.
        lane_done: Text [".fleet-card", ".fleet-card.lane-done"];
        /// `.fleet-card.lane-error`.
        lane_error: Text [".fleet-card", ".fleet-card.lane-error"];
        /// `.fleet-card.lane-likely-stuck`.
        lane_stuck: Text [".fleet-card", ".fleet-card.lane-likely-stuck"];
        /// `.fleet-card.lane-stopped`.
        lane_stopped: Text [".fleet-card", ".fleet-card.lane-stopped"];
        /// `.fleet-card-head`.
        lane_head: Text [".fleet-card-head"];
        /// The head of a card that waits for an approval.
        lane_head_approval: Text [".fleet-card-head", ".fleet-card.lane-needs-approval .fleet-card-head"];
        /// `.fleet-lane-name`.
        lane_name: Text [".fleet-lane-name", ".fleet-card-head .fleet-lane-name"];
        /// `.fleet-model`: the model select in a card's head.
        lane_model: Control [".fleet-model", ".fleet-card-head .fleet-model"] { focus: [".fleet-model:focus"] };
        /// `.fleet-card-head .fleet-card-btn`.
        lane_button: Control [".fleet-card-btn", ".fleet-card-head .fleet-card-btn"]
            { hover: [".fleet-card-btn:hover", ".fleet-card-head .fleet-card-btn:hover"] };
        /// `.fleet-send`: the send button of a card's prompt bar.
        lane_send: Control [".fleet-card-btn", ".fleet-send"] { hover: [".fleet-card-btn:hover"] };
        /// `.fleet-grp-chip`; selected is a named group.
        lane_group: Control [".fleet-grp-chip", ".fleet-card-head .fleet-grp-chip"]
            { hover: [".fleet-grp-chip:hover"], selected: [".fleet-grp-chip.named"] };
        /// `.fleet-group-head`: the divider over a group.
        group_head: Text [".fleet-group-head"];
        /// `.fleet-grp-btn`: its buttons.
        group_button: Control [".fleet-grp-btn"] { hover: [".fleet-grp-btn:hover"] };
        /// `.fleet-usage`: how full an agent's context is.
        lane_usage: Text [".fleet-usage"];
        /// `.fleet-usage` near its limit.
        lane_usage_warn: Text [".fleet-usage", ".fleet-usage[data-tone=\"warn\"]"];
        /// `.fleet-usage` at its limit.
        lane_usage_danger: Text [".fleet-usage", ".fleet-usage[data-tone=\"danger\"]"];
        /// `.fleet-quiet`: how long an agent has said nothing.
        lane_quiet: Text [".fleet-quiet"];
        /// `.fleet-health`: LUCID asked a quiet agent for its status.
        lane_probe: Text [".fleet-health", ".fleet-health[data-health-action=\"probe\"]"];
        /// `.fleet-health`: LUCID restarted an agent in place.
        lane_recovered: Text [".fleet-health", ".fleet-health[data-health-action=\"recover\"]"];
        /// `.fleet-approve`: the question of an agent.
        lane_ask: Text [".fleet-approve"];
        /// `.fleet-recover`: a stopped agent.
        lane_recover: Text [".fleet-recover"];
        /// `.fleet-recover` of a failed agent.
        lane_recover_error: Text [".fleet-recover", ".fleet-card.lane-error .fleet-recover"];
        /// `.fleet-tchip`: a tool call in a card.
        lane_tool: Control [".fleet-tchip"] { hover: [".fleet-tchip:hover"] };
        /// `.fleet-tchip.fail`.
        lane_tool_fail: Control [".fleet-tchip", ".fleet-tchip.fail"] { hover: [".fleet-tchip:hover"] };
        /// `.fleet-tinline`: what a tool call opens.
        lane_tool_body: Text [".fleet-tinline"];
        /// `.fleet-jump`: down to the newest line.
        lane_jump: Control [".fleet-jump"] { hover: [".fleet-jump:hover"] };
        /// `.fleet-turn-copy`.
        lane_copy: Control [".fleet-turn-copy"] { hover: [".fleet-turn-copy:hover"] };
        /// `.fleet-think`.
        lane_think: Text [".fleet-think"];
        /// `.fleet-attach`: the images of the next prompt.
        lane_attach: Text [".fleet-attach"];
        /// `.fleet-queue`: the staged prompts of a card.
        lane_queue: Text [".fleet-queue"];
        /// `.fleet-q-btn`.
        lane_queue_button: Control [".fleet-q-btn"] { hover: [".fleet-q-btn:hover"] };
        /// `.fleet-compose`: a card's prompt bar.
        lane_compose: Text [".fleet-compose"];
        /// `.fleet-input`.
        lane_input: Control [".fleet-input"] { focus: [".fleet-input:focus"] };
        /// `.fleet-checkin`.
        lane_checkin: Text [".fleet-checkin"];
        /// `.lane-progress`.
        lane_progress: Text [".lane-progress"];
        /// `.lane-alive`.
        alive: Text [".lane-progress", ".lane-alive"];
        /// `.lane-alive` of a turn that moves.
        alive_ok: Text [".lane-progress", ".lane-alive", ".lane-alive[data-state=\"working\"]"];
        /// `.lane-alive` of a turn that waits.
        alive_wait: Text [".lane-progress", ".lane-alive", ".lane-alive[data-state=\"waiting\"]"];
        /// `.lane-alive` of a call without activity.
        alive_flat: Text [".lane-progress", ".lane-alive", ".lane-alive[data-state=\"flat\"]"];
        /// `.lane-alive` of a stuck call or a gone process.
        alive_dead: Text [".lane-progress", ".lane-alive", ".lane-alive[data-state=\"stuck\"]"];
        /// `.fleet-spawn-in`: a field of the new agent form.
        spawn_input: Control [".fleet-spawn-in"] { focus: [".fleet-spawn-in:focus"] };
        /// `.fleet-spawn-err`.
        spawn_error: Text [".fleet-spawn-err"];
        /// `.fleet-spawn-more`: a part of the form that folds.
        spawn_more: Text [".fleet-spawn-more"];
        /// `.fleet-boards`: the row of board tabs.
        boards: Text [".fleet-boards"];
        /// `.fleet-boards-handle`: slides that row open.
        boards_handle: Control [".fleet-boards-handle"] { hover: [".fleet-boards-handle:hover"] };
        /// `.fleet-board-tab`.
        board_tab: Control [".fleet-board-tab"]
            { hover: [".fleet-board-tab:hover"], selected: [".fleet-board-tab.on"] };
        /// `.fleet-board-more`: a board's menu button.
        board_more: Control [".fleet-board-more"] { hover: [".fleet-board-more:hover"] };
        /// `.fleet-board-add`.
        board_add: Control [".fleet-board-add"] { hover: [".fleet-board-add:hover:not(:disabled)"] };
        /// `.fleet-board-rename`.
        board_rename: Control [".fleet-board-rename"];
        /// `.goal-modal`: the goal and automations sheet.
        goal_card: Text [".goal-modal"];
        /// `.goal-auto`: a saved automation; selected is one that runs.
        automation: Text [".goal-auto"] { selected: [".goal-auto.on"] };
        /// `.ga-del`: a button of its row.
        automation_delete: Control [".ga-run"] { hover: [".ga-del:hover"] };
        /// `.jobs-card`: the sheet of scheduled jobs.
        jobs_card: Text [".jobs-card"];
        /// `.set-close`: the close button of a sheet.
        sheet_close: Control [".set-close"] { hover: [".set-close:hover"] };
        /// `.ab-add`: adds a step to a workflow.
        builder_add: Control [".ab-add"] { hover: [".ab-add:hover"] };
        /// `.ab-btn`: a button of the Agent Builder.
        builder_button: Control [".ab-btn"] { hover: [".ab-btn:hover"], selected: [".ab-btn.active"] };
        /// `.ab-btn.ok`: its main button.
        builder_ok: Control [".ab-btn", ".ab-btn.ok"] { hover: [".ab-btn:hover", ".ab-btn.ok:hover"] };
        /// `.ab-del`: takes a step out.
        builder_delete: Control [".ab-del"] { hover: [".ab-del:hover"] };
        /// `.ab-in`: a field of its side panel.
        builder_input: Control [".ab-in"] { focus: [".ab-in:focus"] };
        /// `.ab-runrow`: a run, a revision or a template.
        builder_row: Control [".ab-runrow"] { hover: [".ab-runrow:hover"] };
        /// `.ab-cred-row`: a credential the workflow names.
        builder_secret: Text [".ab-cred-row"];
        /// `.ab-run-approval`: a run that waits for an answer.
        builder_ask: Text [".ab-run-approval"];
        /// `.ab-run-out`: what a run said.
        builder_out: Text [".ab-run-out"];
        /// `.agr-field input`: a field of an Agent's popout.
        agent_input: Control [".agr-field input"];
        /// `.job-row`.
        job_row: Text [".job-row"];
        /// `.job-form`.
        job_form: Text [".job-form"];
        /// `.dnr-panel`: the review of a lane's changes.
        review_panel: Text [".dnr-panel"];
        /// `.dnr-icon-btn`: a button of its head.
        review_icon: Control [".dnr-icon-btn"] { hover: [".dnr-icon-btn:hover"] };
        /// `.dnr-file`: one file of the diff.
        review_file: Text [".dnr-file"];
        /// `.dnr-st`: what happened to the file.
        review_state: Text [".dnr-st"];
        /// `.dnr-hunk`.
        review_hunk: Text [".dnr-hunk"];
        /// `.dnr-box`: a note being written.
        review_box: Text [".dnr-box"];
        /// `.dnr-input`: its text.
        review_input: Control [".dnr-input"] { focus: [".dnr-input:focus"] };
        /// `.dnr-note`: a note kept.
        review_note: Text [".dnr-note"];
        /// `.btn-mini.dnr-send`: the buttons of the review's foot.
        review_send: Control [".btn-mini", ".dnr-send"] { hover: [".btn-mini:hover"] };
        /// `.gitai-msg`: the commit message.
        commit_message: Control [".gitai-msg"] { focus: [".gitai-msg:focus"] };
        /// `.gitai-out`: what a hook printed.
        commit_output: Text [".gitai-out"];
        /// `#fleetDockPill`: the Fleet put away; selected is an agent that needs you.
        fleet_pill: Text [".share-dock-pill", "#fleetDockPill"]
            { hover: [".share-dock-pill:hover"], selected: ["#fleetDockPill.attn"] };
        /// `#fleetDockPill` while an agent works.
        fleet_pill_live: Text [".share-dock-pill", "#fleetDockPill", ".share-dock-pill.live"]
            { hover: [".share-dock-pill:hover"], selected: ["#fleetDockPill.attn"] };
    }
}

/// A toast in one tone (`.toast-card` and what is in it).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ToastLook {
    /// `.toast-card`.
    pub card: Part,
    /// `.toast-art`: the icon's tile.
    pub art: Part,
    /// `.toast-prog`: the countdown line.
    pub progress: Part,
    /// `--tone`.
    pub tone: Color32,
    /// `--tone-h`: the title.
    pub title: Color32,
}

impl Look {
    /// The toast look for `tone`, `tint` and `title`, the tokens `.toast.<tone>` sets.
    fn toast(p: &'static Palette, tone: &str, title: &str) -> ToastLook {
        let b = Builder {
            palette: p,
            text: p.color("txt").unwrap_or(Color32::WHITE),
            ring: Vec::new(),
        };
        // `--tone` is a component variable, so its rules are expanded by hand.
        let part = |sel: &'static str| {
            let mut face = Face::new(b.text);
            for (name, raw) in rule(sel) {
                let own = raw.replace("var(--tone)", &format!("var(--{tone})"));
                face.apply(p, &[(name, own.as_str())], sel);
            }
            Part {
                rest: face,
                ..b.part_metrics(sel)
            }
        };
        ToastLook {
            card: part(".toast-card"),
            art: part(".toast-art"),
            progress: part(".toast-prog"),
            tone: p.color(tone).unwrap_or(b.text),
            title: p.color(title).unwrap_or(b.text),
        }
    }
}

impl Builder {
    /// Only the metrics of `sel`; its faces are empty.
    fn part_metrics(&self, sel: &'static str) -> Part {
        let empty = Face::new(self.text);
        let mut part = Part {
            pad: MarginPx::default(),
            gap: 0.0,
            size: Vec2::ZERO,
            text: type_of(Element::Text, &[sel]),
            rest: empty.clone(),
            hover: empty.clone(),
            focus: empty.clone(),
            pressed: empty.clone(),
            selected: empty.clone(),
            selected_hover: empty.clone(),
            disabled: empty,
        };
        for (name, value) in rule(sel) {
            match *name {
                "padding" => part.pad = MarginPx::parse(value).unwrap_or(part.pad),
                "gap" => part.gap = px(value).unwrap_or(0.0),
                "width" => part.size.x = px(value).unwrap_or(0.0),
                "height" => part.size.y = px(value).unwrap_or(0.0),
                _ => {}
            }
        }
        part
    }
}

/// The four toast looks, `ok`, `info`, `warn`, `danger`.
#[derive(Clone, Debug, PartialEq)]
struct Themed {
    look: Look,
    toasts: [ToastLook; 4],
}

fn themed(p: &'static Palette) -> &'static Themed {
    static ALL: OnceLock<Vec<OnceLock<Themed>>> = OnceLock::new();
    let all = ALL.get_or_init(|| palettes().iter().map(|_| OnceLock::new()).collect());
    let at = palettes().iter().position(|q| q.id == p.id).unwrap_or(0);
    all[at].get_or_init(|| Themed {
        look: Look::build(p),
        toasts: [
            Look::toast(p, "green", "green-txt-2"),
            Look::toast(p, "cyan", "cyan-txt"),
            Look::toast(p, "amber", "amber-txt-2"),
            Look::toast(p, "red", "red-txt-2"),
        ],
    })
}

/// The look of `palette`, built on first use.
pub fn look_of(palette: &'static Palette) -> &'static Look {
    &themed(palette).look
}

/// The toast look of the current theme for tone `index` (`ok`, `info`, `warn`, `danger`).
pub(crate) fn toast_look(ctx: &Context, index: usize) -> &'static ToastLook {
    &themed(current_palette(ctx)).toasts[index]
}

fn palette_id() -> Id {
    Id::unique("lucid-ui-kit-palette")
}

/// The palette last given to [`theme::apply`](crate::theme::apply); Lucid Dark before that.
pub fn current_palette(ctx: &Context) -> &'static Palette {
    ctx.data(|d| d.get_temp::<&'static str>(palette_id()))
        .and_then(crate::theme::palette)
        .unwrap_or_else(lucid_dark)
}

pub(crate) fn set_current(ctx: &Context, p: &Palette) {
    ctx.data_mut(|d| d.insert_temp(palette_id(), p.id));
}

/// The look of the theme `ctx` shows.
pub fn look(ctx: &Context) -> &'static Look {
    look_of(current_palette(ctx))
}

fn enabled_id() -> Id {
    Id::unique("lucid-ui-kit-look")
}

/// Turns the kit's look on: installs the fonts, and from the next [`theme::apply`](crate::theme::apply) on
/// sets egui's text sizes, spacing and scrollbars from `styles.css`. The older widgets (`button`,
/// `icon_button`, `text_field`, `tooltip`, `Popover`, `ToastStack`) then draw as kit parts too.
pub fn enable(ctx: &Context) {
    fonts::install(ctx);
    ctx.data_mut(|d| d.insert_temp(enabled_id(), true));
}

/// Whether [`enable`] ran.
pub fn enabled(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(enabled_id())).unwrap_or(false)
}

/// The parts of egui's stock widgets the palette mapping in `theme::apply` leaves out.
pub(crate) fn restyle(l: &Look, vis: &mut egui::Visuals) {
    // egui fills scrollbar handles with `bg_fill` (buttons use `weak_bg_fill`).
    vis.widgets.inactive.bg_fill = l.scroll_thumb;
    vis.widgets.hovered.bg_fill = l.scroll_thumb_h;
    vis.widgets.active.bg_fill = l.scroll_thumb_a;
    // egui takes one shadow, and only a positive spread: the ambient half of `--shadow-lg`.
    if let Some(s) = l.shadow_lg.get(1) {
        let blur = crate::paint::to_u8(s.blur + s.spread);
        let shadow = egui::Shadow {
            offset: [0, 12],
            blur,
            spread: 0,
            color: s.color,
        };
        vis.window_shadow = shadow;
        vis.popup_shadow = shadow;
    }
    vis.window_stroke.color = l.line_strong;
    // egui thickens light text on dark; the browser does not.
    vis.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Off;
}

/// egui's text sizes, spacing and scrollbars under the kit's look. Areas that still use stock labels get the
/// app's 13px row size, not the transcript's 15px.
pub(crate) fn respace(style: &mut egui::Style) {
    use egui::{FontFamily, FontId, TextStyle, vec2};
    let sans = |t: TypeStyle| FontId::new(t.size, FontFamily::Proportional);
    for (name, font) in [
        (TextStyle::Body, sans(crate::type_scale::ROW)),
        (TextStyle::Button, sans(crate::type_scale::SMALL)),
        (TextStyle::Small, sans(crate::type_scale::CAPTION)),
        (TextStyle::Heading, sans(crate::type_scale::TITLE)),
        (
            TextStyle::Monospace,
            FontId::new(crate::type_scale::SMALL.size, FontFamily::Monospace),
        ),
    ] {
        style.text_styles.insert(name, font);
    }
    let sp = &mut style.spacing;
    sp.button_padding = vec2(8.0, 4.0);
    sp.interact_size.y = 24.0;
    // `::-webkit-scrollbar`: an 11px lane holding a 5px thumb (3px of clear border), no track.
    sp.scroll = egui::style::ScrollStyle {
        floating: false,
        bar_width: 5.0,
        bar_inner_margin: 3.0,
        bar_outer_margin: 3.0,
        foreground_color: false,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.0,
        ..egui::style::ScrollStyle::solid()
    };
}

/// Whether motion is off: egui's animation time is zero under the OS reduced-motion setting.
pub fn reduced_motion(ctx: &Context) -> bool {
    ctx.global_style().animation_time <= 0.0
}

/// `--t-fast`, `--t` and `--t-slow`, in seconds.
pub const T_FAST: f32 = 0.130;
/// `--t`.
pub const T: f32 = 0.180;
/// `--t-slow`.
pub const T_SLOW: f32 = 0.240;

/// `seconds`, or 0 under reduced motion.
pub fn motion(ctx: &Context, seconds: f32) -> f32 {
    if reduced_motion(ctx) { 0.0 } else { seconds }
}

/// The color a translucent surface over a blurred page averages out to: `surface` over the page ground.
pub(crate) fn over(surface: Color32, ground: Color32) -> Color32 {
    let rest = 1.0 - f32::from(surface.a()) / 255.0;
    let [r, g, b, _] = surface.to_array();
    let under = mix(ground, rest, Color32::TRANSPARENT).to_array();
    Color32::from_rgb(
        r.saturating_add(under[0]),
        g.saturating_add(under[1]),
        b.saturating_add(under[2]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{lucid_light, palette};

    #[test]
    fn every_theme_builds_every_part() {
        for p in palettes() {
            let l = look_of(p);
            assert_eq!(l.id, p.id);
            assert!(!l.shadow_lg.is_empty() && !l.ring.is_empty());
        }
    }

    #[test]
    fn look_covers_every_palette_color() {
        let missing: Vec<_> = lucid_dark()
            .tokens
            .iter()
            .map(|(k, _)| *k)
            // An `--x-rgb` triplet is the token `--x` again.
            .filter(|k| {
                !COLOR_TOKENS.contains(&k.trim_end_matches("-rgb")) && !COLOR_TOKENS.contains(k)
            })
            .collect();
        assert!(missing.is_empty(), "no Look field for {missing:?}");
    }

    #[test]
    fn button_metrics_and_states_come_from_btn_mini() {
        let l = look_of(lucid_dark());
        assert_eq!(
            (l.button.pad.left, l.button.pad.top, l.button.gap),
            (8.0, 4.0, 5.0)
        );
        // 14 of text, 8 of padding, 2 of border.
        assert_eq!(l.button.height(), 24.0);
        assert_eq!(l.button.rest.fills, [Fill::Solid(l.bg_2)]);
        assert_eq!(l.button.hover.fills, [Fill::Solid(l.bg_3)]);
        assert_eq!(l.button_danger.rest.text, l.red);
        assert_eq!(l.button_danger.hover.border.color, l.red);
        assert_eq!(l.button_danger.hover.text, l.red_txt);
    }

    #[test]
    fn themes_differ_where_their_tokens_do() {
        let dark = look_of(lucid_dark());
        let light = look_of(lucid_light());
        assert_ne!(dark.shadow_lg, light.shadow_lg);
        assert_ne!(dark.icon_send.rest.fills, light.icon_send.rest.fills);
        let ever = look_of(palette("evergreen").expect("evergreen"));
        assert_ne!(ever.body.rest.fills, dark.body.rest.fills);
    }
}
