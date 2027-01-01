// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Pure dock geometry for Ask Lucid: a port of the helpers at the top of `desktop/renderer/dock.ts`
//! (P-ASKLUCID.1, ADR-0581) and of the pure half of `desktop/renderer/dock_genie.ts` (P-FLEET.MIN1, ADR-0751).
//!
//! Modes:
//! - right: full height under the title bar, width 320..760 by a left-edge handle (reserves space)
//! - bottom: full width at the bottom, height 200..70vh by a top-edge handle (reserves space)
//! - floating: drag by the header, resize by 8 handles, kept inside the viewport (overlays)
//!
//! Minimized is a flag on top of the mode. Numbers are `f64` to match JavaScript, and rounding follows
//! `Math.round` (half toward positive infinity). The golden test replays `dock_golden.json`, written by
//! `native/fixtures/lucid-ui/ask_lucid/dock_export.ts` from the TypeScript originals.

use std::fmt;
use std::str::FromStr;

use serde_json::Value;

/// localStorage key the Electron app persists [`DockState`] under; the Rust shell keeps the same key.
pub const STORAGE_KEY: &str = "lucid.asklucid.dock.v1";

/// Where the dock sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of dock.ts DockMode"
)]
pub enum DockMode {
    /// Full height on the right edge, reserves space.
    #[default]
    Right,
    /// Full width on the bottom edge, reserves space.
    Bottom,
    /// A free window over the page.
    Floating,
}

impl DockMode {
    /// Every mode, in the original's order.
    pub const ALL: [Self; 3] = [Self::Right, Self::Bottom, Self::Floating];

    /// The persisted text form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Floating => "floating",
        }
    }
}

impl fmt::Display for DockMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A string that names no [`DockMode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownDockMode(pub String);

impl fmt::Display for UnknownDockMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown dock mode {:?}", self.0)
    }
}

impl std::error::Error for UnknownDockMode {}

impl FromStr for DockMode {
    type Err = UnknownDockMode;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|m| m.as_str() == s)
            .ok_or_else(|| UnknownDockMode(s.to_owned()))
    }
}

/// Size limits of the dock, in CSS pixels (`DOCK_LIMITS`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockLimits {
    /// Narrowest right dock.
    pub right_min: f64,
    /// Widest right dock.
    pub right_max: f64,
    /// Shortest bottom dock.
    pub bottom_min: f64,
    /// Tallest bottom dock as a share of the viewport height.
    pub bottom_max_ratio: f64,
    /// Narrowest floating dock.
    pub float_min_w: f64,
    /// Shortest floating dock.
    pub float_min_h: f64,
    /// Snap distance from the right or bottom edge.
    pub snap: f64,
    /// Keyboard move and resize step.
    pub step: f64,
}

/// The dock's limits.
pub const DOCK_LIMITS: DockLimits = DockLimits {
    right_min: 320.0,
    right_max: 760.0,
    bottom_min: 200.0,
    bottom_max_ratio: 0.7,
    float_min_w: 320.0,
    float_min_h: 260.0,
    snap: 48.0,
    step: 16.0,
};

/// Below this viewport width a right dock overlays instead of squeezing the page.
const RESERVE_MIN_W: f64 = 900.0;
/// Below this viewport height a bottom dock overlays instead of squeezing the page.
const RESERVE_MIN_H: f64 = 560.0;

/// The window's inner size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Viewport {
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// An axis-aligned rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// A rectangle from untrusted input: any field may be missing or not a finite number.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RawRect {
    /// Left edge, if given.
    pub x: Option<f64>,
    /// Top edge, if given.
    pub y: Option<f64>,
    /// Width, if given.
    pub w: Option<f64>,
    /// Height, if given.
    pub h: Option<f64>,
}

impl From<Rect> for RawRect {
    fn from(r: Rect) -> Self {
        Self {
            x: Some(r.x),
            y: Some(r.y),
            w: Some(r.w),
            h: Some(r.h),
        }
    }
}

/// The persisted dock placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockState {
    /// Placement mode.
    pub mode: DockMode,
    /// Collapsed to a pill on its dock edge.
    pub minimized: bool,
    /// Right dock width.
    pub w: f64,
    /// Bottom dock height.
    pub hb: f64,
    /// Floating left edge.
    pub fx: f64,
    /// Floating top edge.
    pub fy: f64,
    /// Floating width.
    pub fw: f64,
    /// Floating height.
    pub fh: f64,
    /// The user moved or resized the floating rect; false = every apply places it at [`default_float`].
    pub fp: bool,
}

/// A dock state from untrusted input (stored JSON, partial objects), before [`normalize_dock_state`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RawDockState {
    /// `mode`, when it is a string.
    pub mode: Option<String>,
    /// `minimized === true`.
    pub minimized: bool,
    /// `w`, when it is a number.
    pub w: Option<f64>,
    /// `hb`, when it is a number.
    pub hb: Option<f64>,
    /// `fx`, when it is a number.
    pub fx: Option<f64>,
    /// `fy`, when it is a number.
    pub fy: Option<f64>,
    /// `fw`, when it is a number.
    pub fw: Option<f64>,
    /// `fh`, when it is a number.
    pub fh: Option<f64>,
    /// `fp`: `None` when the key is absent, `Some(true)` when it is `true`, `Some(false)` for any other value.
    pub fp: Option<bool>,
}

impl RawDockState {
    /// Reads the fields of a JSON value; anything that is not an object gives the empty state.
    pub fn from_json(v: &Value) -> Self {
        let num = |k: &str| v.get(k).and_then(Value::as_f64);
        Self {
            mode: v.get("mode").and_then(Value::as_str).map(str::to_owned),
            minimized: matches!(v.get("minimized"), Some(Value::Bool(true))),
            w: num("w"),
            hb: num("hb"),
            fx: num("fx"),
            fy: num("fy"),
            fw: num("fw"),
            fh: num("fh"),
            fp: v.get("fp").map(|f| matches!(f, Value::Bool(true))),
        }
    }
}

/// `Math.round`: halves go toward positive infinity.
fn js_round(v: f64) -> f64 {
    let f = v.floor();
    if v - f >= 0.5 { f + 1.0 } else { f }
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(lo.max(hi))
}

fn num(v: Option<f64>, d: f64) -> f64 {
    v.filter(|n| n.is_finite()).unwrap_or(d)
}

/// Width of a right dock for the viewport: 320..760 and never more than the viewport minus a sliver of page.
pub fn clamp_right(w: Option<f64>, vp: Viewport) -> f64 {
    let l = DOCK_LIMITS;
    js_round(clamp(
        num(w, 420.0),
        l.right_min.min(vp.w),
        l.right_max.min(l.right_min.max(vp.w - 120.0)),
    ))
}

/// Height of a bottom dock: 200..70vh.
pub fn clamp_bottom(hb: Option<f64>, vp: Viewport) -> f64 {
    let l = DOCK_LIMITS;
    js_round(clamp(
        num(hb, 320.0),
        l.bottom_min.min(vp.h),
        (vp.h * l.bottom_max_ratio).floor(),
    ))
}

/// Floating rect kept fully inside the viewport, at least the minimum size (or the viewport if smaller).
pub fn clamp_float(rect: RawRect, vp: Viewport) -> Rect {
    let min_w = DOCK_LIMITS.float_min_w.min(vp.w);
    let min_h = DOCK_LIMITS.float_min_h.min(vp.h);
    let w = js_round(clamp(num(rect.w, 420.0), min_w, vp.w));
    let h = js_round(clamp(num(rect.h, 560.0), min_h, vp.h));
    Rect {
        x: js_round(clamp(num(rect.x, vp.w - w - 24.0), 0.0, vp.w - w)),
        y: js_round(clamp(
            num(rect.y, 0f64.max((vp.h - h) / 2.0)),
            0.0,
            vp.h - h,
        )),
        w,
        h,
    }
}

/// #781: where a floating dock opens when it has not been placed yet: right-aligned and vertically centred in
/// `free` (the area clear of the title bar, the right rail and the composer), shrunk to fit but never below the
/// minimum size, and always kept inside the viewport. The original's default `gap` is 16.
pub fn default_float(free: Rect, vp: Viewport, gap: f64) -> Rect {
    let w = 420f64.min(DOCK_LIMITS.float_min_w.max(free.w - 2.0 * gap));
    let h = 560f64.min(DOCK_LIMITS.float_min_h.max(free.h - 2.0 * gap));
    let at = Rect {
        x: free.x + free.w - gap - w,
        y: free.y + gap.max((free.h - h) / 2.0),
        w,
        h,
    };
    clamp_float(at.into(), vp)
}

/// #781 rework: the unplaced float's rect when its content needs at least `min_h` px. Roomy `free` area:
/// exactly [`default_float`]. Too short: the float grows down to `ext_bottom - 8`, 8px under the title bar.
/// Still too short: `None`, and the caller shows the dock docked right for this open. Default `gap` is 16.
pub fn place_float(
    free: Rect,
    ext_bottom: f64,
    vp: Viewport,
    min_h: f64,
    gap: f64,
) -> Option<Rect> {
    let r = default_float(free, vp, gap);
    if r.h >= min_h && r.y >= free.y && r.y + r.h <= free.y + free.h {
        return Some(r);
    }
    let y = free.y + 8.0;
    let room = ext_bottom - 8.0 - y;
    if room < min_h || room < DOCK_LIMITS.float_min_h {
        return None;
    }
    // quirk: the grown height ignores `room` and is clamped only to the viewport, so it can pass `ext_bottom - 8`.
    let h = 560f64.min(min_h.max(DOCK_LIMITS.float_min_h));
    Some(clamp_float(
        Rect {
            x: r.x,
            y,
            w: r.w,
            h,
        }
        .into(),
        vp,
    ))
}

/// One row of the log, in viewport coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    /// Top edge.
    pub t: f64,
    /// Bottom edge.
    pub b: f64,
}

/// #781 rework 2: the unplaced float's rect once no row is cut by the log's visible bottom `log_bottom`. A cut
/// row: grow `h` to show it whole (plus the log's bottom padding `pad`) when the float still ends at or above
/// `max_bottom`; otherwise shrink `h` so the log ends just below the last whole row, never below `min_h`.
/// `x`, `y` and `w` never change.
pub fn settle_rows(
    r: Rect,
    rows: &[Row],
    log_bottom: f64,
    pad: f64,
    max_bottom: f64,
    min_h: f64,
) -> Rect {
    let Some(cut) = rows
        .iter()
        .find(|s| s.t < log_bottom - 0.5 && s.b > log_bottom + 0.5)
    else {
        return r;
    };
    let grow = (cut.b + pad - log_bottom).ceil();
    if r.y + r.h + grow <= max_bottom {
        return Rect { h: r.h + grow, ..r };
    }
    let whole = rows
        .iter()
        .filter(|s| s.b <= log_bottom + 0.5)
        .map(|s| s.b)
        .fold(f64::NEG_INFINITY, f64::max);
    let drop = if whole == f64::NEG_INFINITY {
        0.0
    } else {
        0f64.max((log_bottom - (whole + pad)).floor())
    };
    Rect {
        h: min_h.max(r.h - drop),
        ..r
    }
}

/// Sanitized state from anything; unknown modes fall back to right.
///
/// A blob from before `fp` counts as placed only when its rect is off the old default `clamp_float({}, vp)`
/// by more than 4 px (zoom rounding): older builds persisted that default as soon as Float was clicked.
pub fn normalize_dock_state(s: &RawDockState, vp: Viewport) -> DockState {
    let mode = s
        .mode
        .as_deref()
        .and_then(|m| m.parse().ok())
        .unwrap_or_default();
    let f = clamp_float(
        RawRect {
            x: s.fx,
            y: s.fy,
            w: s.fw,
            h: s.fh,
        },
        vp,
    );
    let def = clamp_float(RawRect::default(), vp);
    // quirk: a non-finite number (1e400 in JSON) still counts as "a number" for the legacy check.
    let legacy = s.fp.is_none()
        && [s.fx, s.fy, s.fw, s.fh].iter().any(Option::is_some)
        && (f.x - def.x)
            .abs()
            .max((f.y - def.y).abs())
            .max((f.w - def.w).abs())
            .max((f.h - def.h).abs())
            > 4.0;
    DockState {
        mode,
        minimized: s.minimized,
        w: clamp_right(s.w, vp),
        hb: clamp_bottom(s.hb, vp),
        fx: f.x,
        fy: f.y,
        fw: f.w,
        fh: f.h,
        fp: s.fp == Some(true) || legacy,
    }
}

/// State from stored text; missing or malformed text gives the defaults.
pub fn parse_dock_state(text: Option<&str>, vp: Viewport) -> DockState {
    let raw = text.filter(|t| !t.is_empty()).and_then(|t| {
        serde_json::from_str::<Value>(t)
            .or_else(|_| serde_json::from_str::<Value>(&null_overflows(t)))
            .ok()
    });
    normalize_dock_state(
        &raw.as_ref()
            .map(RawDockState::from_json)
            .unwrap_or_default(),
        vp,
    )
}

/// `text` with every number literal that overflows `f64` (`1e400`) replaced by `null`.
// quirk: `JSON.parse` reads `1e400` as Infinity where serde_json refuses the whole text. Every
// field goes through `num`, which treats a non-finite number as absent, so `null` reads the same.
pub(super) fn null_overflows(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut in_str = false;
    while let Some(c) = rest.chars().next() {
        if in_str {
            let n = if c == '\\' { 2 } else { 1 };
            let end = rest.char_indices().nth(n).map_or(rest.len(), |(i, _)| i);
            in_str = c != '"';
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if c == '-' || c.is_ascii_digit() {
            let end = rest
                .find(|ch: char| !matches!(ch, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
                .unwrap_or(rest.len());
            let lit = &rest[..end];
            let inf = lit.parse::<f64>().is_ok_and(f64::is_infinite);
            out.push_str(if inf { "null" } else { lit });
            rest = &rest[end..];
        } else {
            in_str = c == '"';
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// The stored text of a state, byte-identical to the Electron app's `JSON.stringify`.
pub fn serialize_dock_state(s: &DockState) -> String {
    format!(
        r#"{{"v":1,"mode":"{}","minimized":{},"w":{},"hb":{},"fx":{},"fy":{},"fw":{},"fh":{},"fp":{}}}"#,
        s.mode,
        s.minimized,
        json_num(s.w),
        json_num(s.hb),
        json_num(s.fx),
        json_num(s.fy),
        json_num(s.fw),
        json_num(s.fh),
        s.fp
    )
}

/// The edge a floating dock snaps to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed result set of dock.ts snapZone"
)]
pub enum SnapEdge {
    /// The right edge.
    Right,
    /// The bottom edge.
    Bottom,
}

/// Snap target for a pointer at (`px`, `py`); the nearer edge wins in the corner, right on a tie.
/// The original's default `threshold` is [`DOCK_LIMITS`]`.snap`.
pub fn snap_zone(px: f64, py: f64, vp: Viewport, threshold: f64) -> Option<SnapEdge> {
    let dr = vp.w - px;
    let db = vp.h - py;
    match (dr <= threshold, db <= threshold) {
        (true, b) if !b || dr <= db => Some(SnapEdge::Right),
        (_, true) => Some(SnapEdge::Bottom),
        _ => None,
    }
}

/// Floating rect after dragging handle `dir` (n, s, e, w, ne, nw, se, sw) by (`dx`, `dy`), within the viewport.
pub fn resize_float(rect: Rect, dir: &str, dx: f64, dy: f64, vp: Viewport) -> Rect {
    let l = DOCK_LIMITS;
    let min_w = l.float_min_w.min(vp.w);
    let min_h = l.float_min_h.min(vp.h);
    let Rect {
        mut x,
        mut y,
        mut w,
        mut h,
    } = rect;
    // quirk: `dir` is matched by substring, so "news" or "ew" drags every named edge in this order.
    if dir.contains('e') {
        w = clamp(w + dx, min_w, vp.w - x);
    }
    if dir.contains('w') {
        let nx = clamp(x + dx, 0.0, x + w - min_w);
        w += x - nx;
        x = nx;
    }
    if dir.contains('s') {
        h = clamp(h + dy, min_h, vp.h - y);
    }
    if dir.contains('n') {
        let ny = clamp(y + dy, 0.0, y + h - min_h);
        h += y - ny;
        y = ny;
    }
    Rect {
        x: js_round(x),
        y: js_round(y),
        w: js_round(w),
        h: js_round(h),
    }
}

/// Floating rect moved by (`dx`, `dy`) and kept inside the viewport.
pub fn move_float(rect: Rect, dx: f64, dy: f64, vp: Viewport) -> Rect {
    clamp_float(
        Rect {
            x: rect.x + dx,
            y: rect.y + dy,
            ..rect
        }
        .into(),
        vp,
    )
}

/// Which page edges a shown dock pushes aside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Reserve {
    /// The page gives up width on the right.
    pub right: bool,
    /// The page gives up height at the bottom.
    pub bottom: bool,
}

/// Whether a shown dock in `mode` pushes the page aside or lies over it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors reservesSpace(mode, shown, vp) of dock.ts"
)]
pub fn reserves_space(mode: DockMode, shown: bool, vp: Viewport) -> Reserve {
    Reserve {
        right: shown && mode == DockMode::Right && vp.w >= RESERVE_MIN_W,
        bottom: shown && mode == DockMode::Bottom && vp.h >= RESERVE_MIN_H,
    }
}

/// A computed `zoom` value as a factor. Anything that is not a positive finite number is 1.
pub fn page_zoom(computed: Option<&str>) -> f64 {
    let z = parse_float(computed.unwrap_or(""));
    if z.is_finite() && z > 0.0 { z } else { 1.0 }
}

/// `px` viewport pixels as a length inside an element drawn at `zoom`, to a tenth of a pixel.
pub fn reserved_inside(px: f64, zoom: f64) -> f64 {
    js_round(px / if zoom > 0.0 { zoom } else { 1.0 } * 10.0) / 10.0
}

/// JavaScript `parseFloat`: the longest numeric prefix after leading whitespace, NaN when there is none.
fn parse_float(s: &str) -> f64 {
    // JS StrWhiteSpaceChar: Unicode White_Space minus U+0085, plus U+FEFF.
    let s = s.trim_start_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
    let b = s.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    if s[i..].starts_with("Infinity") {
        return if b[0] == b'-' {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let digits = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        i
    };
    let int_end = digits(i);
    let mut end = int_end;
    let mut any = int_end > i;
    if b.get(end) == Some(&b'.') {
        let frac_end = digits(end + 1);
        any |= frac_end > end + 1;
        end = frac_end;
    }
    if !any {
        return f64::NAN;
    }
    if matches!(b.get(end), Some(b'e' | b'E')) {
        i = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'+' | b'-')));
        let exp_end = digits(i);
        if exp_end > i {
            end = exp_end;
        }
    }
    s[..end].parse().unwrap_or(f64::NAN)
}

/// A number as JavaScript prints it (`String(n)`, `JSON.stringify` for finite values), for the magnitudes the
/// dock produces. Non-finite numbers print as `null`, as `JSON.stringify` does.
fn json_num(v: f64) -> String {
    if !v.is_finite() {
        "null".to_owned()
    } else if v == 0.0 {
        "0".to_owned()
    } else {
        // ponytail: Rust's shortest round-trip form equals JS for 1e-6 <= |v| < 1e21; dock values stay in range.
        format!("{v}")
    }
}

// ---------------- genie (dock_genie.ts) ----------------

/// At or above this CPU or memory percent the dock swaps instantly.
pub const GENIE_MAX_LOAD_PCT: f64 = 80.0;
/// Minimize duration, ms: the pour reads better slow.
pub const GENIE_OUT_MS: u32 = 460;
/// Restore duration, ms: the return should feel immediate.
pub const GENIE_IN_MS: u32 = 360;
/// The funnel's narrow end never gets thinner than this share of the dock.
const MIN_SPOUT_PCT: f64 = 30.0;

/// A screen box (a `getBoundingClientRect` result).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GenieBox {
    /// Left edge.
    pub left: f64,
    /// Top edge.
    pub top: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Machine load in percent; `None` = unknown.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MachineLoad {
    /// CPU use.
    pub cpu_pct: Option<f64>,
    /// Memory use.
    pub mem_pct: Option<f64>,
}

/// Whether the genie may run: never under OS reduced motion, never while CPU or memory is at or above
/// [`GENIE_MAX_LOAD_PCT`]. Unknown load never blocks.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors genieAllowed(load, reducedMotion) of dock_genie.ts"
)]
pub fn genie_allowed(load: Option<MachineLoad>, reduced_motion: bool) -> bool {
    if reduced_motion {
        return false;
    }
    let high = |v: Option<f64>| v.is_some_and(|v| v.is_finite() && v >= GENIE_MAX_LOAD_PCT);
    !load.is_some_and(|l| high(l.cpu_pct) || high(l.mem_pct))
}

/// `transform-origin` of every genie keyframe.
pub const GENIE_TRANSFORM_ORIGIN: &str = "0 0";

/// One Web Animations keyframe of the genie.
#[derive(Debug, Clone, PartialEq)]
pub struct GenieFrame {
    /// Position in the animation, 0..1.
    pub offset: f64,
    /// CSS `transform`.
    pub transform: String,
    /// CSS `clip-path`.
    pub clip_path: String,
    /// Opacity.
    pub opacity: f64,
    /// Easing toward the next frame; the last frame has none.
    pub easing: Option<&'static str>,
}

fn r1(v: f64) -> f64 {
    js_round(v * 10.0) / 10.0
}

fn r4(v: f64) -> f64 {
    js_round(v * 10_000.0) / 10_000.0
}

/// Keyframes that carry `from` (the dock) into `to` (the pill), transform-origin top-left. `None` when either
/// box has no size. The bottom edge narrows toward the pill first (the funnel), then the box slides and shrinks.
pub fn genie_frames(from: GenieBox, to: GenieBox) -> Option<[GenieFrame; 3]> {
    if !(from.width >= 1.0 && from.height >= 1.0 && to.width >= 1.0 && to.height >= 1.0) {
        return None;
    }
    let (dx, dy) = (to.left - from.left, to.top - from.top);
    let (sx, sy) = (to.width / from.width, to.height / from.height);
    let span = MIN_SPOUT_PCT.max(to.width / from.width * 100.0);
    let center = (to.left + to.width / 2.0 - from.left) / from.width * 100.0;
    let mid = (100.0 - span / 2.0).min((span / 2.0).max(center));
    let (l, r) = (
        json_num(r1(mid - span / 2.0)),
        json_num(r1(mid + span / 2.0)),
    );
    let full = "polygon(0% 0%, 100% 0%, 100% 100%, 0% 100%)";
    let n = |v: f64| json_num(v);
    Some([
        GenieFrame {
            offset: 0.0,
            transform: "translate(0px, 0px) scale(1, 1)".to_owned(),
            clip_path: full.to_owned(),
            opacity: 1.0,
            easing: Some("cubic-bezier(.55, 0, .8, .45)"),
        },
        GenieFrame {
            offset: 0.42,
            transform: format!(
                "translate({}px, {}px) scale({}, {})",
                n(r1(dx * 0.06)),
                n(r1(dy * 0.14)),
                n(r4(1.0 - (1.0 - sx) * 0.1)),
                n(r4(1.0 - (1.0 - sy) * 0.18))
            ),
            clip_path: format!("polygon(0% 0%, 100% 0%, {r}% 100%, {l}% 100%)"),
            opacity: 1.0,
            easing: Some("cubic-bezier(.35, 0, .2, 1)"),
        },
        GenieFrame {
            offset: 1.0,
            transform: format!(
                "translate({}px, {}px) scale({}, {})",
                n(r1(dx)),
                n(r1(dy)),
                n(r4(sx)),
                n(r4(sy))
            ),
            clip_path: full.to_owned(),
            opacity: 0.15,
            easing: None,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_round_matches_math_round() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-0.4), 0.0);
        assert_eq!(js_round(0.499_999_999_999_999_94), 0.0);
    }
}
