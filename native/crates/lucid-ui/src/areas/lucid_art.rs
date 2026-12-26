// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The mini Lucid (`desktop/renderer/agents_rail_art.ts` and the `.agr-*`, `.spw-*` rules of `styles.css`): the
//! seated figure in its glass brick, alone, walking, and as the bust on the rail's toggle.
//!
//! The markup is the original's. The original moves its groups with CSS keyframes; here a [`Pose`] holds where each
//! group is at one moment and is written into the markup, which is drawn as one small texture. The same pose draws
//! nothing new, so a figure at rest costs one image.

use egui::{Color32, Id, Painter, Rect, vec2};
use lucid_ui_kit::paint::{BoxShadow, alpha, box_shadows, mix, paint_svg_live};

/// Steps a second of a figure at work (`STEP_FPS`): more frames only cost.
pub(crate) const STEP_FPS: f64 = 8.0;
/// Steps a second of a short motion: a glance, a walk, the toggle under the pointer.
pub(crate) const SMOOTH_FPS: f64 = 24.0;
/// How long a glance takes (`GLANCE_MS`: the keyframes run 3.2 s).
pub(crate) const GLANCE_S: f64 = 3.2;
/// How long a moved Agent looks around (`agrAround`).
pub(crate) const AROUND_S: f64 = 2.0;
/// Width by height of the brick's drawing.
pub(crate) const BRICK_RATIO: f32 = 54.0 / 40.0;
/// Width by height of the walker's drawing.
pub(crate) const WALKER_RATIO: f32 = 40.0 / 48.0;

/// The five colors of a suit (`--K --D --L --G --g`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Suit {
    /// Gi.
    pub(crate) k: Color32,
    /// Gi shadow.
    pub(crate) d: Color32,
    /// Gi highlight.
    pub(crate) l: Color32,
    /// Accent: headband and belt.
    pub(crate) g: Color32,
    /// Accent shade.
    pub(crate) g2: Color32,
}

/// The skin, eye and outline inks are the character's own, the same in every theme.
const SKIN: &str = "#eec39a";
const SKIN_SHADE: &str = "#d8a377";
const EYE: &str = "#f4f7f5";
const PUPIL: Color32 = Color32::from_rgb(0x0a, 0x0e, 0x12);

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

// ------------------------------------------------------------------------------------------- motion

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `t`.
pub(crate) fn bezier([x1, y1, x2, y2]: [f32; 4], t: f32) -> f32 {
    let at = |a: f32, b: f32, u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * a + 3.0 * v * u * u * b + u * u * u
    };
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..16 {
        let mid = f32::midpoint(lo, hi);
        if at(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, f32::midpoint(lo, hi))
}

/// `ease`, what a CSS animation without a timing function uses between two keyframes.
const EASE: [f32; 4] = [0.25, 0.1, 0.25, 1.0];
pub(crate) const EASE_IN_OUT: [f32; 4] = [0.42, 0.0, 0.58, 1.0];
const EASE_OUT: [f32; 4] = [0.0, 0.0, 0.58, 1.0];
/// `--ease-out`.
pub(crate) const EASE_OUT_LUCID: [f32; 4] = [0.16, 1.0, 0.3, 1.0];
/// `--ease`.
const EASE_LUCID: [f32; 4] = [0.2, 0.8, 0.2, 1.0];
/// `--spring`.
const SPRING: [f32; 4] = [0.34, 1.56, 0.64, 1.0];

/// The value at `p` (0 to 1) of keyframes `(position, value)` in order, eased from each to the next.
pub(crate) fn frames(p: f32, ease: [f32; 4], keys: &[(f32, f32)]) -> f32 {
    let next = keys.iter().position(|k| k.0 > p).unwrap_or(keys.len());
    match (next.checked_sub(1).map(|i| keys[i]), keys.get(next)) {
        (Some((t0, a)), Some((t1, b))) => a + (b - a) * bezier(ease, (p - t0) / (t1 - t0)),
        (Some((_, a)), None) => a,
        (None, Some((_, b))) => *b,
        (None, None) => 0.0,
    }
}

/// Where a loop of `period` seconds is at `t`, 0 to 1.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a share between 0 and 1"
)]
pub(crate) fn turn(t: f64, period: f64) -> f32 {
    (t / period).rem_euclid(1.0) as f32
}

/// `t` on the clock of `fps` steps a second.
fn stepped(t: f64, fps: f64) -> f64 {
    (t * fps).floor() / fps
}

/// Asks for the next step of a clock of `fps` steps a second.
pub(crate) fn next_step(p: &Painter, fps: f64) {
    p.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(1.0 / fps));
}

/// How far into its loops Agent `id` is, so that no two breathe in step (`loopDelay`).
pub(crate) fn loop_offset(id: &str) -> f64 {
    let hash = id
        .encode_utf16()
        .fold(0_u32, |h, c| h.wrapping_mul(31).wrapping_add(u32::from(c)));
    f64::from(hash % 480) / 100.0
}

/// Eyes shut for a moment around `at`, from `from` on (`agrBlink`, `agrBlinkG`).
fn blink(p: f32, from: f32, at: f32) -> f32 {
    frames(p, EASE, &[(0.0, 1.0), (from, 1.0), (at, 0.12), (1.0, 1.0)])
}

// --------------------------------------------------------------------------------------------- pose

/// Where the parts of a seated figure are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pose {
    /// Typing on the keyboard, else hands folded.
    typing: bool,
    /// The eyes are open, else two arcs.
    open: bool,
    /// How far the upper body is raised.
    upper: f32,
    /// The scarf's end, in degrees.
    tail: f32,
    /// The head: degrees, and down.
    head: (f32, f32),
    /// How open the open eyes are.
    lids: f32,
    /// The pupils, right and down.
    gaze: (f32, f32),
    /// The left and the right hand, down.
    hands: (f32, f32),
    /// How lit the left and the right key are.
    keys: (f32, f32),
    /// The two code bits: how lit, and down.
    bits: [(f32, f32); 2],
}

impl Pose {
    /// Meditating, still.
    pub(crate) const IDLE: Self = Self {
        typing: false,
        open: false,
        upper: 0.0,
        tail: 0.0,
        head: (0.0, 0.0),
        lids: 1.0,
        gaze: (0.0, 0.0),
        hands: (0.0, 0.0),
        keys: (0.0, 0.0),
        bits: [(0.0, 0.0); 2],
    };

    /// Typing, looking at the keys, without motion.
    pub(crate) const WORK_STILL: Self = Self {
        typing: true,
        open: true,
        gaze: (0.0, 0.6),
        keys: (1.0, 1.0),
        ..Self::IDLE
    };

    /// Typing at `t` seconds: breath, blinks, bursts on the keys with a rest between them, rising code bits.
    fn work(t: f64) -> Self {
        let burst = turn(t, 2.4);
        let tap = |a: f32, b: f32| {
            let keys = [
                (0.0, 0.0),
                (a - 0.06, 0.0),
                (a, -1.3),
                (a + 0.06, 0.0),
                (b - 0.06, 0.0),
                (b, -1.3),
                (b + 0.06, 0.0),
                (1.0, 0.0),
            ];
            frames(burst, EASE, &keys)
        };
        let key = |a: f32, b: f32| {
            let keys = [
                (0.0, 0.35),
                (a - 0.02, 0.35),
                (a, 1.0),
                (a + 0.03, 0.35),
                (b - 0.02, 0.35),
                (b, 1.0),
                (b + 0.03, 0.35),
                (1.0, 0.35),
            ];
            frames(burst, EASE, &keys)
        };
        let bit = |ahead: f64| {
            let p = turn(t + ahead, 2.4);
            (
                frames(p, EASE_OUT, &[(0.0, 0.0), (0.12, 0.9), (0.6, 0.0)]),
                frames(p, EASE_OUT, &[(0.0, 0.0), (0.6, -8.0)]),
            )
        };
        Self {
            upper: frames(
                turn(t, 4.8),
                EASE_IN_OUT,
                &[(0.0, 0.0), (0.5, -0.6), (1.0, 0.0)],
            ),
            tail: flutter(t, 2.4),
            lids: blink(turn(t, 4.6), 0.93, 0.955),
            hands: (tap(0.06, 0.30), tap(0.18, 0.42)),
            keys: (key(0.12, 0.36), key(0.24, 0.48)),
            bits: [bit(0.5), bit(1.4)],
            ..Self::WORK_STILL
        }
    }

    /// A glance `t` seconds in: left, up, down, then at the user with one blink.
    fn glance(t: f64) -> Self {
        let p = turn(t.clamp(0.0, GLANCE_S - 0.001), GLANCE_S);
        let hold = |v: [f32; 5]| {
            let [left, up, down, end, _] = v;
            let keys = [
                (0.0, 0.0),
                (0.05, 0.0),
                (0.12, left),
                (0.27, left),
                (0.34, up),
                (0.47, up),
                (0.54, down),
                (0.67, down),
                (0.75, end),
                (1.0, end),
            ];
            frames(p, EASE_LUCID, &keys)
        };
        Self {
            open: true,
            lids: blink(p, 0.84, 0.87),
            gaze: (
                hold([-1.0, 0.0, 0.0, 0.0, 0.0]),
                hold([0.0, -0.7, 0.7, 0.25, 0.0]),
            ),
            head: (
                hold([-5.0, 0.0, 1.0, 0.0, 0.0]),
                hold([0.0, -0.5, 0.35, 0.0, 0.0]),
            ),
            ..Self::IDLE
        }
    }

    /// The moved Agent `t` seconds after it landed: a look at its new place (`agrAround`).
    fn around(self, t: f64) -> Self {
        let p = turn(t.clamp(0.0, AROUND_S - 0.001), AROUND_S);
        let x = [
            (0.0, 0.0),
            (0.16, -1.0),
            (0.30, -1.0),
            (0.44, 1.0),
            (0.58, 1.0),
            (0.72, 0.0),
            (1.0, 0.0),
        ];
        let y = [
            (0.0, 0.0),
            (0.58, 0.0),
            (0.72, -0.6),
            (0.84, -0.6),
            (1.0, 0.0),
        ];
        Self {
            open: true,
            lids: 1.0,
            gaze: (frames(p, EASE_LUCID, &x), frames(p, EASE_LUCID, &y)),
            ..self
        }
    }
}

/// The scarf's end at `t` seconds (`agrTail`).
fn flutter(t: f64, period: f64) -> f32 {
    frames(
        turn(t, period),
        EASE_IN_OUT,
        &[(0.0, -4.0), (0.5, 8.0), (1.0, -4.0)],
    )
}

/// What a figure is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Doing {
    /// Meditating.
    Idle,
    /// Typing.
    Work,
    /// Meditating, and glancing up since that many seconds.
    Glance(f64),
    /// Watching a tile that is dragged past, above it or not.
    Watch {
        /// The dragged tile is above.
        up: bool,
        /// Typing, else meditating.
        work: bool,
    },
    /// Just moved, that many seconds ago.
    Around {
        /// Seconds since.
        since: f64,
        /// Typing, else meditating.
        work: bool,
    },
}

/// The pose of `who` now. Still is reduced motion or the lowest performance mode: the pose shows the state, nothing
/// moves. Asks for the next frame when there is one.
fn pose(p: &Painter, who: &Lucid<'_>) -> Pose {
    let still = who.still;
    // The eyes that follow a tile leave the rest as it is: at work the hands go on.
    let base = |work: bool| match (work, still) {
        (false, _) => Pose::IDLE,
        (true, true) => Pose::WORK_STILL,
        (true, false) => {
            next_step(p, STEP_FPS);
            Pose::work(stepped(who.t, STEP_FPS))
        }
    };
    match who.doing {
        Doing::Glance(since) if !still => {
            next_step(p, SMOOTH_FPS);
            Pose::glance(stepped(since, SMOOTH_FPS))
        }
        Doing::Idle | Doing::Glance(_) => base(false),
        Doing::Work => base(true),
        Doing::Watch { up, work } => Pose {
            open: true,
            lids: 1.0,
            gaze: (0.0, if up { -0.8 } else { 0.8 }),
            ..base(work)
        },
        Doing::Around { work, .. } if still => base(work),
        Doing::Around { since, work } => {
            next_step(p, SMOOTH_FPS);
            base(work).around(stepped(since, SMOOTH_FPS))
        }
    }
}

// ------------------------------------------------------------------------------------------- markup

/// A group's `transform` attribute.
fn rotate(deg: f32, x: f32, y: f32, down: f32) -> String {
    format!("transform=\"translate(0 {down:.2}) rotate({deg:.2} {x} {y})\"")
}

/// The inks as SVG attributes: `(gi, gi shadow, gi highlight line, accent, accent shade)`.
struct Inks {
    k: String,
    d_line: String,
    l_line: String,
    g: String,
    g2: String,
    suit: Suit,
}

/// `.agr-sk`, `.agr-sk2`, `.agr-sk3`.
const EDGE: &str = "stroke=\"#10161d\" stroke-width=\".9\" stroke-linejoin=\"round\"";
const EDGE_2: &str = "stroke=\"#10161d\" stroke-width=\".6\"";
const EDGE_3: &str = "stroke=\"#10161d\" stroke-width=\".5\"";

impl Inks {
    fn new(suit: &Suit) -> Self {
        let line = |c: Color32, w: &str| {
            format!(
                "fill=\"none\" stroke=\"{}\" stroke-width=\"{w}\" stroke-linecap=\"round\"",
                hex(c)
            )
        };
        Self {
            k: format!("fill=\"{}\" {EDGE}", hex(suit.k)),
            d_line: line(suit.d, ".9"),
            l_line: line(suit.l, ".9"),
            g: hex(suit.g),
            g2: hex(suit.g2),
            suit: *suit,
        }
    }

    /// `LUCID_HEAD`.
    fn head(&self, pose: &Pose) -> String {
        let (g, g2) = (&self.g, &self.g2);
        let turn = rotate(pose.head.0, 23.0, 22.8, pose.head.1);
        let tail = rotate(pose.tail, 29.4, 13.0, 0.0);
        let sheen = self.l_line.replace("\".9\"", "\"1.6\"");
        let pupil = hex(PUPIL);
        let eyes = if pose.open {
            let (x, y) = pose.gaze;
            format!(
                "<g transform=\"translate(20 15.4) scale(1 {:.3}) translate(-20 -15.4)\">\
                 <ellipse cx=\"16.4\" cy=\"15.4\" rx=\"2.15\" ry=\"1.8\" fill=\"{EYE}\"/>\
                 <ellipse cx=\"23.6\" cy=\"15.4\" rx=\"2.15\" ry=\"1.8\" fill=\"{EYE}\"/>\
                 <g transform=\"translate({x:.2} {y:.2})\"><circle cx=\"16.4\" cy=\"15.5\" r=\"1.08\" fill=\"{pupil}\"/>\
                 <circle cx=\"23.6\" cy=\"15.5\" r=\"1.08\" fill=\"{pupil}\"/><circle cx=\"16.8\" cy=\"15.05\" r=\".36\" fill=\"{EYE}\"/>\
                 <circle cx=\"24\" cy=\"15.05\" r=\".36\" fill=\"{EYE}\"/></g></g>",
                pose.lids
            )
        } else {
            format!(
                "<path d=\"M14.5 15.5q1.9 1.4 3.8 0M21.7 15.5q1.9 1.4 3.8 0\" fill=\"none\" stroke=\"{pupil}\" \
                 stroke-width=\".85\" stroke-linecap=\"round\"/>"
            )
        };
        format!(
            "<g {turn}><g {tail}>\
             <path fill=\"{g}\" {EDGE_3} d=\"M29.4 10.6c2.6-1.4 5-1.2 7.2.2l-.8 1.3c-2-.9-4-.9-6 .2z\"/>\
             <path fill=\"{g2}\" {EDGE_3} d=\"M29.4 12.3c2.4.2 4.3 1.3 5.6 3.2l-1.2.8c-1.1-1.5-2.6-2.4-4.4-2.6z\"/></g>\
             <rect {k} x=\"9.4\" y=\"3.4\" width=\"21.2\" height=\"19.4\" rx=\"8.4\"/>\
             <path {sheen} d=\"M14 5.9c4-1.6 8-1.6 12 0\"/>\
             <rect fill=\"{g}\" x=\"9.85\" y=\"9\" width=\"20.3\" height=\"3.1\"/>\
             <rect fill=\"{g2}\" x=\"9.9\" y=\"11.45\" width=\"20.2\" height=\".65\"/>\
             <rect fill=\"{g2}\" {EDGE_3} x=\"28.2\" y=\"9.3\" width=\"2.6\" height=\"2.5\" rx=\".7\"/>\
             <rect fill=\"{SKIN}\" x=\"11.9\" y=\"12.8\" width=\"16.2\" height=\"5.6\" rx=\"2.4\"/>\
             <path fill=\"{SKIN_SHADE}\" d=\"M12.3 16.8h15.4v.3c0 .7-.5 1.3-1.2 1.3H13.5c-.7 0-1.2-.6-1.2-1.3z\"/>\
             {eyes}</g>",
            k = self.k,
        )
    }

    /// `figure`: the seated Lucid, 40 x 40 units.
    fn seated(&self, pose: &Pose) -> String {
        let (k, d, l, g, g2) = (&self.k, &self.d_line, &self.l_line, &self.g, &self.g2);
        let skin = format!("fill=\"{SKIN}\" {EDGE_2}");
        let legs = format!(
            "<path {k} d=\"M8.6 35.2c0-3.6 2.8-5.6 7-5.8h8.8c4.2.2 7 2.2 7 5.8 0 1.5-1.1 2.3-2.6 2.3H11.2c-1.5 0-2.6-.8-2.6-2.3z\"/>\
             <path {d} d=\"M13 34.4c4.6 1.5 9.4 1.5 14 0\"/>\
             <path {l} d=\"M11.2 33.2c.6-1.2 1.6-1.9 3-2.2M28.8 33.2c-.6-1.2-1.6-1.9-3-2.2\"/>"
        );
        let torso = format!(
            "<path {k} d=\"M14.2 21.8h11.6c1.3 0 2.1.8 2.3 2l1 6.4H10.9l1-6.4c.2-1.2 1-2 2.3-2z\"/>\
             <path {d} d=\"M16.8 22.2l4.2 4.8M23.2 22.2l-2.4 2.8\"/>\
             <rect fill=\"{g}\" x=\"11.2\" y=\"27.9\" width=\"17.6\" height=\"2.1\" rx=\".5\"/>\
             <rect fill=\"{g2}\" x=\"19.1\" y=\"27.6\" width=\"1.8\" height=\"2.7\" rx=\".5\"/>"
        );
        let head = self.head(pose);
        let upper = format!("<g transform=\"translate(0 {:.2})\">", pose.upper);
        if !pose.typing {
            return format!(
                "{legs}{upper}{torso}\
                 <path {k} d=\"M13.6 23.4c-2.8 1.8-3.4 4-3.2 6.2.4 1.2 1.6 1.4 2.6 1l3-1.4z\"/>\
                 <path {k} d=\"M26.4 23.4c2.8 1.8 3.4 4 3.2 6.2-.4 1.2-1.6 1.4-2.6 1l-3-1.4z\"/>\
                 <ellipse {skin} cx=\"20\" cy=\"31.2\" rx=\"2.9\" ry=\"1.5\"/>{head}</g>"
            );
        }
        let board = hex(mix(self.suit.g, 0.22, PUPIL));
        let (k1, k2) = pose.keys;
        let (left, right) = pose.hands;
        let [(lit1, y1), (lit2, y2)] = pose.bits;
        format!(
            "{legs}<rect x=\"10.6\" y=\"31.4\" width=\"18.8\" height=\"2.6\" rx=\"1\" fill=\"{board}\" stroke=\"{g}\" stroke-width=\".45\"/>\
             <rect x=\"13\" y=\"32.1\" width=\"2.4\" height=\"1.1\" rx=\".3\" fill=\"{g}\" opacity=\"{k1:.2}\"/>\
             <rect x=\"24.6\" y=\"32.1\" width=\"2.4\" height=\"1.1\" rx=\".3\" fill=\"{g}\" opacity=\"{k2:.2}\"/>\
             <rect x=\"16.4\" y=\"32.1\" width=\"7.2\" height=\"1.1\" rx=\".3\" fill=\"{g}\" opacity=\".45\"/>\
             {upper}{torso}<path {k} d=\"M13.6 23.4c-2.4 1.2-3.4 3.2-3.4 5.4.1.9.8 1.4 1.7 1.3l2.6-1.4z\"/>\
             <path {k} d=\"M26.4 23.4c2.4 1.2 3.4 3.2 3.4 5.4-.1.9-.8 1.4-1.7 1.3l-2.6-1.4z\"/>{head}</g>\
             <g transform=\"translate(0 {left:.2})\"><path {k} d=\"M11.2 29.2c1.3 1.2 2.6 1.6 3.8 1.3l.2-1.7c-1.2.1-2.4-.1-3.4-.6z\"/>\
             <circle {skin} cx=\"15.7\" cy=\"30.5\" r=\"1.45\"/></g>\
             <g transform=\"translate(0 {right:.2})\"><path {k} d=\"M28.8 29.2c-1.3 1.2-2.6 1.6-3.8 1.3l-.2-1.7c1.2.1 2.4-.1 3.4-.6z\"/>\
             <circle {skin} cx=\"24.3\" cy=\"30.5\" r=\"1.45\"/></g>\
             <rect x=\"16.2\" y=\"{:.2}\" width=\"1.1\" height=\"1.1\" fill=\"{g}\" opacity=\"{lit1:.2}\"/>\
             <rect x=\"22.6\" y=\"{:.2}\" width=\"1.1\" height=\"1.1\" fill=\"{g}\" opacity=\"{lit2:.2}\"/>",
            28.4 + y1,
            28.0 + y2,
        )
    }
}

/// `agentArt`: the glass brick around the seated Lucid.
fn brick(suit: &Suit, pose: &Pose) -> String {
    let white = Color32::WHITE;
    let trim = hex(mix(suit.g, 0.55, white));
    let (hi, mid, low) = (
        hex(mix(suit.g, 0.62, white)),
        hex(mix(suit.g, 0.58, suit.k)),
        hex(mix(suit.g2, 0.70, Color32::BLACK)),
    );
    let g = hex(suit.g);
    // `.agr-idle .agr-aura`.
    let aura = if pose.typing { "1" } else { ".8" };
    let figure = Inks::new(suit).seated(pose);
    format!(
        "<svg viewBox=\"0 0 54 40\"><defs>\
         <linearGradient id=\"b\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"{hi}\" stop-opacity=\".72\"/>\
         <stop offset=\".45\" stop-color=\"{mid}\" stop-opacity=\".5\"/><stop offset=\"1\" stop-color=\"{low}\" stop-opacity=\".8\"/></linearGradient>\
         <linearGradient id=\"w\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#03060d\"/><stop offset=\"1\" stop-color=\"#101a30\"/></linearGradient>\
         <radialGradient id=\"g\" cx=\".5\" cy=\".62\" r=\".62\"><stop offset=\"0\" stop-color=\"{g}\" stop-opacity=\".42\"/><stop offset=\"1\" stop-color=\"{g}\" stop-opacity=\"0\"/></radialGradient>\
         <linearGradient id=\"s\" x1=\"0\" y1=\"0\" x2=\"0\" y2=\"1\"><stop offset=\"0\" stop-color=\"#fff\" stop-opacity=\".42\"/><stop offset=\"1\" stop-color=\"#fff\" stop-opacity=\"0\"/></linearGradient>\
         <radialGradient id=\"p\" cx=\"8\" cy=\"5\" r=\"5\" gradientUnits=\"userSpaceOnUse\"><stop offset=\"0\" stop-color=\"#fff\" stop-opacity=\".95\"/><stop offset=\"1\" stop-color=\"#fff\" stop-opacity=\"0\"/></radialGradient>\
         <clipPath id=\"c\"><rect x=\"5\" y=\"5\" width=\"44\" height=\"30\" rx=\"4\"/></clipPath><clipPath id=\"o\"><rect x=\".5\" y=\".5\" width=\"53\" height=\"39\" rx=\"6\"/></clipPath></defs>\
         <rect x=\".5\" y=\".5\" width=\"53\" height=\"39\" rx=\"6\" fill=\"url(#b)\"/>\
         <path d=\"M2 34V6a4 4 0 0 1 4-4h42\" fill=\"none\" stroke=\"#fff\" stroke-opacity=\".55\" stroke-width=\"1.2\"/>\
         <path d=\"M52 6v28a4 4 0 0 1-4 4H6\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".45\" stroke-width=\"1.2\"/>\
         <rect x=\"3\" y=\"3\" width=\"48\" height=\"34\" rx=\"4.5\" fill=\"none\" stroke=\"{trim}\" stroke-opacity=\".75\" stroke-width=\".8\"/>\
         <rect x=\"5\" y=\"5\" width=\"44\" height=\"30\" rx=\"4\" fill=\"url(#w)\"/>\
         <rect x=\"5\" y=\"5\" width=\"44\" height=\"30\" rx=\"4\" fill=\"url(#g)\" opacity=\"{aura}\"/>\
         <g clip-path=\"url(#c)\"><g transform=\"translate(10.2 3.75) scale(.84)\">{figure}</g></g>\
         <rect x=\"5\" y=\"5\" width=\"44\" height=\"30\" rx=\"4\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".7\"/>\
         <path d=\"M8 35.6h38\" stroke=\"#fff\" stroke-opacity=\".28\" stroke-width=\".6\"/>\
         <g clip-path=\"url(#o)\"><path d=\"M0 0h54v13.6Q27 20 0 15.2z\" fill=\"url(#s)\"/>\
         <path d=\"M11 35 19 5h5l-8 30z\" fill=\"#fff\" fill-opacity=\".14\"/><path d=\"M22 35 30 5h2l-8 30z\" fill=\"#fff\" fill-opacity=\".08\"/>\
         <circle cx=\"8\" cy=\"5\" r=\"5\" fill=\"url(#p)\"/></g>\
         <rect x=\".5\" y=\".5\" width=\"53\" height=\"39\" rx=\"6\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".35\" stroke-width=\".8\"/></svg>"
    )
}

/// `lucidFigureArt`: the seated Lucid alone, over a soft floor shadow.
fn alone(suit: &Suit, pose: &Pose) -> String {
    format!(
        "<svg viewBox=\"0 0 40 40\"><ellipse cx=\"20\" cy=\"37.6\" rx=\"12.5\" ry=\"1.9\" fill=\"{}\" opacity=\".18\"/>{}</svg>",
        hex(suit.g),
        Inks::new(suit).seated(pose)
    )
}

/// Where the parts of the walker are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stride {
    /// The left leg, in degrees; the right one goes the other way.
    leg: f32,
    /// The left arm, in degrees; the right one goes the other way.
    arm: f32,
    /// How far the body is raised.
    bob: f32,
    tail: f32,
    lids: f32,
    /// He goes right: the drawing faces left.
    mirrored: bool,
}

/// `lucidWalkerArt`: the standing Lucid, 40 x 48 units.
fn walking(suit: &Suit, stride: &Stride) -> String {
    let inks = Inks::new(suit);
    let (gi, g, g2) = (&inks.k, &inks.g, &inks.g2);
    let (fold, light) = (&inks.d_line, &inks.l_line);
    let tabi = format!("fill=\"{}\" {EDGE}", hex(suit.d));
    let leg = |x: f32, deg: f32, hip: f32| {
        format!(
            "<g {}><rect {gi} x=\"{x}\" y=\"31.6\" width=\"4.6\" height=\"11\" rx=\"2\"/>\
             <path {tabi} d=\"M{:.1} 42.6c0-1.3-1-2-2.3-2h-1.6c-1.6 0-2.8 1-2.8 2.3 0 .7.5 1.1 1.2 1.1h4.4c.7 0 1.1-.6 1.1-1.4z\"/>\
             <path {light} d=\"M{:.1} 34.2v4\"/></g>",
            rotate(deg, hip, 32.0, 0.0),
            x + 5.3,
            x + 1.0
        )
    };
    let arm = |path: &str, hand: f32, deg: f32, joint: f32| {
        format!(
            "<g {}><path {gi} d=\"{path}\"/><circle fill=\"{SKIN}\" {EDGE_2} cx=\"{hand}\" cy=\"31.4\" r=\"1.45\"/></g>",
            rotate(deg, joint, 23.2, 0.0)
        )
    };
    let head = inks.head(&Pose {
        open: true,
        lids: stride.lids,
        tail: stride.tail,
        ..Pose::IDLE
    });
    let face = if stride.mirrored {
        "translate(40 0) scale(-1 1)"
    } else {
        "translate(0 0)"
    };
    format!(
        "<svg viewBox=\"0 0 40 48\"><g transform=\"{face}\"><ellipse cx=\"20\" cy=\"45.4\" rx=\"9.5\" ry=\"1.7\" fill=\"{g}\" opacity=\".22\"/>\
         {}{}<g transform=\"translate(0 {:.2})\">\
         <path {gi} d=\"M14.4 21.6h11.2c1.3 0 2.1.8 2.3 2l.9 9.8H11.2l.9-9.8c.2-1.2 1-2 2.3-2z\"/>\
         <path {fold} d=\"M16.8 22.2l4.2 4.8M23.2 22.2l-2.4 2.8\"/>\
         <rect fill=\"{g}\" x=\"11.8\" y=\"28.6\" width=\"16.4\" height=\"2.2\" rx=\".5\"/><rect fill=\"{g2}\" x=\"19.1\" y=\"28.3\" width=\"1.8\" height=\"2.8\" rx=\".5\"/>\
         {}{}{head}</g></g></svg>",
        leg(14.6, stride.leg, 16.9),
        leg(20.8, -stride.leg, 23.1),
        stride.bob,
        arm(
            "M13.9 22.6c-2.1.7-3.1 2.5-3.3 4.7l-.3 3.3c0 .8.6 1.3 1.4 1.3h.9l1.7-4.6z",
            11.7,
            -stride.arm,
            13.6
        ),
        arm(
            "M26.1 22.6c2.1.7 3.1 2.5 3.3 4.7l.3 3.3c0 .8-.6 1.3-1.4 1.3h-.9l-1.7-4.6z",
            28.3,
            stride.arm,
            26.4
        ),
    )
}

/// Where the parts of the toggle's bust are.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bust {
    /// Lit: under the pointer, or the Agents show.
    lit: bool,
    /// Under the pointer, 0 to 1 and a little past it on the way (`--spring`).
    tilt: f32,
    tail: f32,
    lids: f32,
    happy: bool,
    /// The spark: how lit, its size and its turn.
    spark: (f32, f32, f32),
}

/// CSS `saturate(.3) brightness(.9)`, for the toggle at rest.
fn muted(c: Color32) -> Color32 {
    let [red, green, blue, _] = c.to_array().map(f32::from);
    let luma = 0.213 * red + 0.715 * green + 0.072 * blue;
    let ch = |v: f32| {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to a byte"
        )]
        let byte = ((luma + (v - luma) * 0.3) * 0.9).round().clamp(0.0, 255.0) as u8;
        byte
    };
    Color32::from_rgb(ch(red), ch(green), ch(blue))
}

/// `toggleArt`: the bust in the brand colors, 24 x 24 units.
fn bust(suit: &Suit, look: &Bust) -> String {
    let ink = |c: Color32| hex(if look.lit { c } else { muted(c) });
    let fixed = |v: [u8; 3]| ink(Color32::from_rgb(v[0], v[1], v[2]));
    let (gi, fold, light, g, g2) = (
        ink(suit.k),
        ink(suit.d),
        ink(suit.l),
        ink(suit.g),
        ink(suit.g2),
    );
    let (edge, skin, eye, pupil, white) = (
        fixed([0x10, 0x16, 0x1d]),
        fixed([0xee, 0xc3, 0x9a]),
        fixed([0xf4, 0xf7, 0xf5]),
        ink(PUPIL),
        ink(Color32::WHITE),
    );
    let eyes = if look.happy {
        format!(
            "<path d=\"M8 12.6l1.3-1.3 1.3 1.3M13.4 12.6l1.3-1.3 1.3 1.3\" fill=\"none\" stroke=\"{pupil}\" stroke-width=\".8\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
        )
    } else {
        format!(
            "<g transform=\"translate(12 12) scale(1 {:.3}) translate(-12 -12)\"><ellipse cx=\"9.3\" cy=\"12\" rx=\"1.6\" ry=\"1.35\" fill=\"{eye}\"/>\
             <ellipse cx=\"14.7\" cy=\"12\" rx=\"1.6\" ry=\"1.35\" fill=\"{eye}\"/><circle cx=\"9.3\" cy=\"12.1\" r=\".82\" fill=\"{pupil}\"/>\
             <circle cx=\"14.7\" cy=\"12.1\" r=\".82\" fill=\"{pupil}\"/><circle cx=\"9.6\" cy=\"11.75\" r=\".28\" fill=\"{white}\"/><circle cx=\"15\" cy=\"11.75\" r=\".28\" fill=\"{white}\"/></g>",
            look.lids
        )
    };
    let (lit, size, deg) = look.spark;
    format!(
        "<svg viewBox=\"0 0 24 24\"><path d=\"M5.2 23.5c0-4 2.8-5.6 6.8-5.6s6.8 1.6 6.8 5.6z\" fill=\"{gi}\" stroke=\"{edge}\" stroke-width=\".7\"/>\
         <path d=\"M9.6 18.2 12 21l2.4-2.8\" fill=\"none\" stroke=\"{fold}\" stroke-width=\".8\"/><g {head}><g {tail}>\
         <path d=\"M18.6 7.6c1.9-1 3.6-.9 5 .1l-.6 1c-1.4-.6-2.8-.6-4.2.1z\" fill=\"{g}\" stroke=\"{edge}\" stroke-width=\".35\"/>\
         <path d=\"M18.6 8.9c1.6.1 2.9.9 3.8 2.2l-.9.6c-.7-1-1.7-1.6-2.9-1.8z\" fill=\"{g2}\"/></g>\
         <rect x=\"4.2\" y=\"2.4\" width=\"15.6\" height=\"15.4\" rx=\"6.4\" fill=\"{gi}\" stroke=\"{edge}\" stroke-width=\".7\"/>\
         <path d=\"M7.6 4.3c3-1.2 5.8-1.2 8.8 0\" fill=\"none\" stroke=\"{light}\" stroke-width=\"1.1\" stroke-linecap=\"round\"/>\
         <rect x=\"4.55\" y=\"6.6\" width=\"14.9\" height=\"2.5\" fill=\"{g}\"/><rect x=\"4.6\" y=\"8.5\" width=\"14.8\" height=\".6\" fill=\"{g2}\"/>\
         <rect x=\"17.6\" y=\"6.8\" width=\"2\" height=\"2\" rx=\".5\" fill=\"{g2}\" stroke=\"{edge}\" stroke-width=\".3\"/>\
         <rect x=\"6.2\" y=\"9.8\" width=\"11.6\" height=\"4.4\" rx=\"1.9\" fill=\"{skin}\"/>{eyes}</g>\
         <path d=\"M21 1.2l.55 1.45L23 3.2l-1.45.55L21 5.2l-.55-1.45L19 3.2l1.45-.55z\" fill=\"{g}\" opacity=\"{lit:.2}\" \
         transform=\"translate(21 3.2) rotate({deg:.1}) scale({size:.2}) translate(-21 -3.2)\"/></svg>",
        head = rotate(-7.0 * look.tilt, 13.9, 17.8, -1.2 * look.tilt),
        tail = rotate(look.tail, 18.6, 9.3, 0.0),
    )
}

// ------------------------------------------------------------------------------------------ drawing

/// The key of a drawing: its colors and the numbers of its pose.
fn key(suit: &Suit, pose: &impl std::fmt::Debug) -> (Suit, String) {
    (*suit, format!("{pose:?}"))
}

/// One figure on the screen.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lucid<'a> {
    /// Names the drawing: one for each place a figure shows in.
    pub(crate) id: Id,
    /// Its colors.
    pub(crate) suit: &'a Suit,
    /// What it is doing.
    pub(crate) doing: Doing,
    /// Seconds on its own clock.
    pub(crate) t: f64,
    /// Nothing moves.
    pub(crate) still: bool,
}

impl Lucid<'_> {
    /// The figure in its glass brick, in `r` ([`BRICK_RATIO`]).
    pub(crate) fn in_brick(&self, p: &Painter, r: Rect) {
        let pose = pose(p, self);
        if pose.typing {
            // `.agr-tile.work .agr-art`.
            let glow = BoxShadow {
                offset: vec2(0.0, 0.0),
                blur: 8.0,
                spread: 0.0,
                color: alpha(self.suit.g, 0.4),
                inset: false,
            };
            box_shadows(p, r.shrink(0.5), 4.0, std::iter::once(&glow));
        }
        paint_svg_live(p, self.id, r, key(self.suit, &pose), || {
            brick(self.suit, &pose)
        });
    }

    /// The figure alone, in the square `r`.
    pub(crate) fn alone(&self, p: &Painter, r: Rect) {
        let pose = pose(p, self);
        paint_svg_live(p, self.id, r, key(self.suit, &pose), || {
            alone(self.suit, &pose)
        });
    }
}

/// How the walker goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Walk {
    /// Marching, else standing.
    pub(crate) marching: bool,
    /// To the right.
    pub(crate) right: bool,
}

/// The walker in the rect of `place` ([`WALKER_RATIO`]), which the id names, at `t` seconds.
pub(crate) fn walker(p: &Painter, place: (Id, Rect), suit: &Suit, t: f64, walk: Walk) {
    let mut stride = Stride {
        leg: 0.0,
        arm: 0.0,
        bob: 0.0,
        tail: 0.0,
        lids: 1.0,
        mirrored: walk.right,
    };
    if walk.marching {
        next_step(p, SMOOTH_FPS);
        let t = stepped(t, SMOOTH_FPS);
        let step = turn(t, 0.62);
        let at = |keys| frames(step, EASE_IN_OUT, keys);
        let swing = at(&[(0.0, 1.0), (0.5, -1.0), (1.0, 1.0)]);
        stride.leg = 16.0 * swing;
        stride.arm = 14.0 * swing;
        stride.bob = at(&[
            (0.0, 0.0),
            (0.25, -0.8),
            (0.5, 0.0),
            (0.75, -0.8),
            (1.0, 0.0),
        ]);
        stride.tail = flutter(t, 1.6);
        stride.lids = blink(turn(t, 4.6), 0.93, 0.955);
    }
    paint_svg_live(p, place.0, place.1, key(suit, &stride), || {
        walking(suit, &stride)
    });
}

/// The rail's toggle.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Toggle {
    /// The Agents show.
    pub(crate) on: bool,
    /// How long it has been there: it wags and blinks twice.
    pub(crate) since: f64,
    /// How long the pointer has been over it.
    pub(crate) hover: Option<f64>,
    /// Nothing moves.
    pub(crate) still: bool,
}

impl Toggle {
    fn bust(&self, p: &Painter) -> Bust {
        const WAG: [(f32, f32); 3] = [(0.0, -3.0), (0.5, 13.0), (1.0, -3.0)];
        let mut b = Bust {
            lit: self.on || self.hover.is_some(),
            tilt: 0.0,
            tail: 0.0,
            lids: 1.0,
            happy: self.hover.is_some(),
            spark: (0.0, 0.4, 0.0),
        };
        if self.still {
            return b;
        }
        if let Some(over) = self.hover {
            next_step(p, SMOOTH_FPS);
            let over = stepped(over, SMOOTH_FPS);
            b.tilt = if over < 0.5 {
                bezier(SPRING, turn(over, 0.5))
            } else {
                1.0
            };
            b.tail = frames(turn(over, 0.8), EASE_IN_OUT, &WAG);
            let at = |keys: &[(f32, f32)]| frames(turn(over, 1.5), EASE_IN_OUT, keys);
            b.spark = (
                at(&[(0.0, 0.0), (0.4, 1.0), (0.75, 0.0)]),
                at(&[(0.0, 0.4), (0.4, 1.0), (0.75, 0.6), (1.0, 0.4)]),
                at(&[(0.0, 0.0), (0.4, 45.0), (0.75, 90.0)]),
            );
        } else if self.since < 10.4 {
            next_step(p, STEP_FPS);
            let t = stepped(self.since, STEP_FPS);
            if t < 7.2 {
                b.tail = frames(turn(t, 3.6), EASE_IN_OUT, &WAG);
            }
            b.lids = blink(turn(t, 5.2), 0.94, 0.965);
        }
        b
    }

    /// Draws the bust in the square `r`.
    pub(crate) fn draw(&self, p: &Painter, r: Rect, suit: &Suit) {
        let b = self.bust(p);
        paint_svg_live(p, Id::unique("lucid-toggle"), r, key(suit, &b), || {
            bust(suit, &b)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUIT: Suit = Suit {
        k: Color32::from_rgb(0x22, 0x31, 0x40),
        d: Color32::from_rgb(0x18, 0x23, 0x2e),
        l: Color32::from_rgb(0x3d, 0x5a, 0x73),
        g: Color32::from_rgb(0x41, 0xff, 0x8b),
        g2: Color32::from_rgb(0x1e, 0x8f, 0x52),
    };

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    #[test]
    fn keyframes_and_easing_follow_css() {
        assert!(near(bezier(EASE_IN_OUT, 0.5), 0.5));
        // cubic-bezier(.25, .1, .25, 1) at half time, from a browser.
        assert!(near(bezier(EASE, 0.5), 0.802), "{}", bezier(EASE, 0.5));
        assert!(bezier(SPRING, 0.6) > 1.0, "the spring goes past its end");
        let keys = [(0.0, 0.0), (0.5, -0.6), (1.0, 0.0)];
        assert!(near(frames(0.5, EASE_IN_OUT, &keys), -0.6));
        assert!(near(frames(1.0, EASE_IN_OUT, &keys), 0.0));
    }

    #[test]
    fn a_work_loop_types_blinks_and_rests() {
        let at = |s: f64| Pose::work(s);
        // Both hands tap in the first half of the 2.4 s and rest in the second.
        assert!(near(at(0.06 * 2.4).hands.0, -1.3) && near(at(0.18 * 2.4).hands.1, -1.3));
        assert_eq!(at(0.7 * 2.4).hands, (0.0, 0.0));
        assert!(near(at(0.955 * 4.6).lids, 0.12) && near(at(1.0).lids, 1.0));
        assert!((-8.0..=0.0).contains(&at(1.3).bits[0].1));
    }

    #[test]
    fn someone_at_work_types_on_while_the_eyes_follow_a_tile() {
        for t in [0.3, 1.7] {
            let typing = at(Doing::Work, t);
            let (up, work) = (true, true);
            for doing in [
                Doing::Watch { up, work },
                Doing::Around { since: 0.5, work },
            ] {
                let seen = at(doing, t);
                assert_ne!(seen.gaze, typing.gaze);
                let (gaze, lids) = (typing.gaze, typing.lids);
                assert_eq!(Pose { lids, gaze, ..seen }, typing);
            }
        }
    }

    fn pose_of(who: &Lucid<'_>) -> Pose {
        let p = Painter::new(
            egui::Context::default(),
            egui::LayerId::background(),
            Rect::EVERYTHING,
        );
        pose(&p, who)
    }

    /// A figure at `t` seconds on its clock.
    fn figure(doing: Doing, t: f64) -> Lucid<'static> {
        Lucid {
            id: Id::unique("test"),
            suit: &SUIT,
            doing,
            t,
            still: false,
        }
    }

    fn at(doing: Doing, t: f64) -> Pose {
        pose_of(&figure(doing, t))
    }

    #[test]
    fn a_glance_opens_the_eyes_and_a_watcher_looks_where_the_tile_is() {
        let left = at(Doing::Glance(0.2 * GLANCE_S), 0.0);
        assert!(left.open && near(left.gaze.0, -1.0) && near(left.head.0, -5.0));
        let watch = |up| at(Doing::Watch { up, work: false }, 0.0).gaze.1;
        assert!(watch(true) < 0.0 && watch(false) > 0.0);
        // Reduced motion: the state shows, whatever the clock says.
        let still = |doing, t| {
            pose_of(&Lucid {
                still: true,
                ..figure(doing, t)
            })
        };
        for t in [0.3, 1.7] {
            assert_eq!(still(Doing::Work, t), Pose::WORK_STILL);
            assert_eq!(still(Doing::Glance(t), t), Pose::IDLE);
        }
    }

    #[test]
    fn loop_offsets_are_the_originals() {
        // loopDelay("/a"): (47 * 31 + 97) % 480 / 100.
        assert!((loop_offset("/a") - 1.14).abs() < 1e-9);
        assert!(loop_offset("").abs() < 1e-9);
    }

    #[test]
    fn every_drawing_is_well_formed() {
        // A markup slip would draw nothing at all, silently.
        let stride = Stride {
            leg: 16.0,
            arm: 14.0,
            bob: -0.8,
            tail: 8.0,
            lids: 1.0,
            mirrored: true,
        };
        let face = |happy: bool| Bust {
            lit: !happy,
            tilt: 1.0,
            tail: 13.0,
            lids: 1.0,
            happy,
            spark: (1.0, 1.0, 45.0),
        };
        for svg in [
            brick(&SUIT, &Pose::IDLE),
            brick(&SUIT, &Pose::work(1.0)),
            brick(&SUIT, &Pose::glance(1.0)),
            alone(&SUIT, &Pose::work(1.0)),
            walking(&SUIT, &stride),
            bust(&SUIT, &face(true)),
            bust(&SUIT, &face(false)),
        ] {
            assert!(lucid_ui_kit::paint::svg_draws(&svg), "{svg}");
        }
    }
}
