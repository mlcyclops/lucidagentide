// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Spin-up walkers (`desktop/renderer/agent_spinup.ts`): while a Fleet lane is `starting`, a
//! small standing Lucid walks along the top edge of its card's composer under a speech bubble
//! that cycles status lines with an elapsed timer, turns honest after 30 s and 90 s, says
//! "NAME is ready" with a hop and fades. Nothing here takes the pointer.

use std::collections::HashMap;
use std::time::Duration;

use egui::{Align2, CornerRadius, FontId, Rect, Stroke, Ui, pos2, vec2};
use lucid_ui_kit::theme::Palette;

use crate::areas::fleet::agents::suit_of;
use crate::areas::fleet::wire::Lane;
use crate::areas::lucid_art::{WALKER_RATIO, Walk, loop_offset, walker};

/// `CYCLE_MS`: one status line this long.
pub const CYCLE_MS: f64 = 2600.0;
/// `SLOW_MS`: after this the cycle interleaves "taking longer than usual".
pub const SLOW_MS: f64 = 30_000.0;
/// `STUCK_MS`: after this the honest line says the machine looks busy.
pub const STUCK_MS: f64 = 90_000.0;
/// `MIN_SHOW_MS`: a fast start still shows the walker this long.
pub const MIN_SHOW_MS: f64 = 1200.0;
/// `READY_MS`: the ready line stays this long.
pub const READY_MS: f64 = 1400.0;
/// `FADE_MS`: the fade-out.
pub const FADE_MS: f64 = 360.0;
/// `WALK_SPEED`, px per second.
pub const WALK_SPEED: f64 = 32.0;
/// `MIN_DUR_S`: a there-and-back walk never runs faster than this.
pub const MIN_DUR_S: f64 = 3.0;
/// `NAME_MAX`, in UTF-16 units as JS counts them.
pub const NAME_MAX: usize = 28;
const BUBBLE_MAX: f64 = 400.0;
const BUBBLE_MIN: f64 = 160.0;
const EDGE: f64 = 6.0;
/// `COMPOSER_H`: walker height over a composer; width follows the art's 40 x 48 box.
const WALKER_H: f32 = 44.0;
/// Px between the walker's feet and the top of the composer he walks on.
const FLOOR_PAD: f32 = 1.0;

/// `clampName`: trimmed, whitespace runs folded, never empty, at most [`NAME_MAX`] UTF-16 units.
pub fn clamp_name(name: &str) -> String {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let n = if n.is_empty() { "Agent".to_owned() } else { n };
    let units: Vec<u16> = n.encode_utf16().collect();
    if units.len() <= NAME_MAX {
        return n;
    }
    // PORT-QUIRK: JS slices UTF-16 units, so a cut can split a surrogate pair (lossy here).
    let head = String::from_utf16_lossy(&units[..NAME_MAX - 1]);
    format!("{}\u{2026}", head.trim_end())
}

const PLAYFUL: [&str; 12] = [
    "{} is getting dressed, hang on",
    "{} is tying the headband",
    "{} is stretching before the first task",
    "{} is reading the folder map",
    "{} is warming up the keyboard",
    "{} is packing the tool belt",
    "{} is finding a good desk",
    "{} is waking up the model",
    "{} is checking in with the security gate",
    "{} is grabbing a coffee, back in a sec",
    "{} is lacing up",
    "Almost there, {} is on the way",
];

/// FNV-1a over UTF-16 units (`seedOf`).
fn seed_of(s: &str) -> u32 {
    s.encode_utf16().fold(2_166_136_261_u32, |h, c| {
        (h ^ u32::from(c)).wrapping_mul(16_777_619)
    })
}

/// mulberry32 (`rng`), bit for bit with the JS `Math.imul` form.
fn rng(seed: u32) -> impl FnMut() -> f64 {
    let mut a = if seed == 0 { 1 } else { seed };
    move || {
        a = a.wrapping_add(0x6d2b_79f5);
        let mut t = (a ^ (a >> 15)).wrapping_mul(0x1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(0x3d | t)) ^ t;
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// `spinupLines`: the getting-ready line, the playful lines shuffled by the name, then the two
/// honest lines.
pub fn spinup_lines(name: &str) -> Vec<String> {
    let n = clamp_name(name);
    let mut lines: Vec<String> = PLAYFUL.iter().map(|f| f.replace("{}", &n)).collect();
    let mut r = rng(seed_of(&n));
    for i in (1..lines.len()).rev() {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "Math.floor(r() * (i + 1)) on a tiny index"
        )]
        let j = (r() * (i + 1) as f64).floor() as usize;
        lines.swap(i, j);
    }
    let mut out = Vec::with_capacity(15);
    out.push(format!("{n} is getting ready for some work"));
    out.extend(lines);
    out.push(format!("{n} is taking longer than usual, still on it"));
    out.push(format!("{n} is still starting: the machine looks busy"));
    out
}

/// `pickLine`: the line for cycle slot `i` after `elapsed_ms`.
pub fn pick_line(lines: &[String], i: u64, elapsed_ms: f64) -> &str {
    let first = lines.first().map_or("", String::as_str);
    if lines.len() < 4 || i == 0 {
        return first;
    }
    let last = lines.len() - 1;
    if i.is_multiple_of(3) && elapsed_ms >= STUCK_MS {
        return &lines[last];
    }
    if i.is_multiple_of(3) && elapsed_ms >= SLOW_MS {
        return &lines[last - 1];
    }
    let playful = u64::try_from(lines.len() - 3).unwrap_or(1);
    let k = usize::try_from(1 + (i - 1) % playful).unwrap_or(1);
    &lines[k]
}

/// `readyLine`.
pub fn ready_line(name: &str) -> String {
    format!("{} is ready", clamp_name(name))
}

/// `fmtElapsed`: "0:07", "1:32".
pub fn fmt_elapsed(ms: f64) -> String {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "saturating whole seconds; NaN maps to 0"
    )]
    let s = (if ms.is_finite() { ms } else { 0.0 } / 1000.0)
        .floor()
        .max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// JS `Math.round`: halves go up.
fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// `bubbleWidthFor`: 70% of the track, between 160 and 400.
pub fn bubble_width_for(track: f64) -> f64 {
    let w = if track.is_finite() { track } else { 0.0 };
    js_round(w * 0.7).clamp(BUBBLE_MIN, BUBBLE_MAX)
}

/// One walk (`walkTrack`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track {
    /// The walker's center stays this far from either end.
    pub inset: f64,
    /// Px of travel each way, never negative.
    pub run: f64,
    /// Seconds for one there-and-back cycle.
    pub dur: f64,
}

/// `walkTrack`.
pub fn walk_track(track: f64, bubble: f64, walker: f64, speed: f64) -> Track {
    let fin = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let inset = fin(bubble).max(fin(walker)) / 2.0 + EDGE;
    let run = js_round(fin(track) - 2.0 * inset).max(0.0);
    let v = if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        WALK_SPEED
    };
    let dur = (js_round(2.0 * run / v * 100.0) / 100.0).max(MIN_DUR_S);
    Track { inset, run, dur }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    Start,
    /// Ready since this time (ms): the ready line, a hop, then the fade.
    Ready(f64),
    /// Failed or stopped since this time (ms): a quiet fade.
    Out(f64),
}

#[derive(Debug, Clone)]
struct Walker {
    name: String,
    lines: Vec<String>,
    started: f64,
    phase: Phase,
}

/// The walkers over starting lane cards, keyed by lane id (`syncLanes`).
#[derive(Debug, Default)]
pub(crate) struct Spinups {
    walkers: HashMap<String, Walker>,
    /// They stand still: reduced motion, or the performance tier "minimal" (`calm`).
    pub(crate) calm: bool,
}

impl Spinups {
    /// Brings the walkers in line with the lanes at `now` (ms).
    pub(crate) fn sync(&mut self, lanes: &[Lane], now: f64) {
        for l in lanes.iter().filter(|l| l.status == "starting") {
            let name = if l.name.is_empty() {
                super::super::wire::base_name(&l.cwd)
            } else {
                &l.name
            };
            let w = self.walkers.entry(l.id.clone()).or_insert_with(|| Walker {
                name: String::new(),
                lines: Vec::new(),
                started: now,
                phase: Phase::Start,
            });
            if w.lines.is_empty() || w.name != name {
                name.clone_into(&mut w.name);
                w.lines = spinup_lines(name);
            }
            // Starting again: a fading walker comes back, its first start kept.
            w.phase = Phase::Start;
        }
        self.walkers.retain(|id, w| {
            let Some(l) = lanes.iter().find(|l| &l.id == id) else {
                return false;
            };
            if w.phase == Phase::Start && l.status != "starting" {
                let ok = l.status != "error" && l.status != "stopped";
                if !ok {
                    w.phase = Phase::Out(now);
                } else if now - w.started >= MIN_SHOW_MS {
                    w.phase = Phase::Ready(now);
                }
            }
            match w.phase {
                Phase::Start => true,
                Phase::Ready(t) => now - t < READY_MS + FADE_MS,
                Phase::Out(t) => now - t < FADE_MS,
            }
        });
    }

    /// Draws the lane's walker over its card `card` at `now` (ms), if it has one.
    /// He wears the colors of its folder's Agent.
    pub(crate) fn draw(&self, ui: &mut Ui, p: &Palette, lane: &Lane, card: Rect, now: f64) {
        let Some(w) = self.walkers.get(&lane.id) else {
            return;
        };
        let suit = suit_of(ui.ctx(), &lane.cwd);
        // Calm, only his end is worth a frame; his lines go on with the area's own polls.
        let next = match w.phase {
            _ if !self.calm => Some(100.0),
            Phase::Start => None,
            Phase::Ready(at) => Some(at + READY_MS + FADE_MS - now),
            Phase::Out(at) => Some(at + FADE_MS - now),
        };
        if let Some(ms) = next {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(ms.max(0.0) / 1000.0));
        }
        let shown = w.shown(now);
        let mut painter = ui.painter_at(card);
        painter.set_opacity(shown.opacity);
        let track = card.width();
        let bubble_w = bubble_width_for(f64::from(track));
        let tr = walk_track(
            f64::from(track),
            bubble_w,
            f64::from(WALKER_H * WALKER_RATIO),
            WALK_SPEED,
        );
        // `.spw-calm` and `.spw-still`: mid-track, never turning around.
        let walks = !self.calm && tr.run > 0.0;
        let phase = ((now - w.started) / 1000.0 / tr.dur).rem_euclid(1.0);
        let along = if walks {
            tr.inset + tr.run * (1.0 - (2.0 * phase - 1.0).abs())
        } else {
            tr.inset + tr.run / 2.0
        };
        // `spwFace`: out to the right, back to the left; ready, he stands and hops.
        let right = walks && phase < 0.5;
        let marching = !self.calm && w.phase == Phase::Start;
        let hop = if self.calm { 0.0 } else { shown.hop };
        let feet = pos2(card.left() + px(along), card.bottom() - FLOOR_PAD - hop);
        let body = Rect::from_min_size(
            feet - vec2(WALKER_H * WALKER_RATIO / 2.0, WALKER_H),
            vec2(WALKER_H * WALKER_RATIO, WALKER_H),
        );
        let id = egui::Id::unique(("spinup-art", &lane.id));
        let clock = now / 1000.0 + loop_offset(&lane.cwd);
        let walk = Walk { marching, right };
        walker(&painter, (id, body), &suit, clock, walk);
        if shown.text.is_empty() {
            return;
        }
        bubble(&painter, p, card, feet, px(bubble_w), &shown);
        // Screen readers hear the first line and the ready line only (aria-live polite, else off).
        ui.ctx()
            .accesskit_node_builder(ui.make_persistent_id(("spinup", &lane.id)), |n| {
                n.set_role(egui::accesskit::Role::Status);
                n.set_label(shown.text.as_str());
                n.set_live(shown.live);
            });
    }
}

/// A px value from the f64 track math.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "small px values"
)]
fn px(v: f64) -> f32 {
    v as f32
}

/// What a walker shows at one moment.
#[derive(Debug)]
struct Shown {
    text: String,
    /// The elapsed timer while starting; `None` shows the ready check.
    timer: Option<String>,
    opacity: f32,
    hop: f32,
    live: egui::accesskit::Live,
}

impl Walker {
    fn shown(&self, now: f64) -> Shown {
        use egui::accesskit::Live;
        match self.phase {
            Phase::Start => {
                let elapsed = now - self.started;
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a whole, positive cycle slot"
                )]
                let slot = (elapsed.max(0.0) / CYCLE_MS).floor() as u64;
                Shown {
                    text: pick_line(&self.lines, slot, elapsed).to_owned(),
                    timer: Some(fmt_elapsed(elapsed)),
                    opacity: 1.0,
                    hop: 0.0,
                    live: if slot == 0 { Live::Polite } else { Live::Off },
                }
            }
            Phase::Ready(at) => {
                let since = now - at;
                let fade = ((since - READY_MS) / FADE_MS).clamp(0.0, 1.0);
                let hop = if since < 320.0 {
                    (since / 320.0 * std::f64::consts::PI).sin() * 7.0
                } else {
                    0.0
                };
                Shown {
                    text: ready_line(&self.name),
                    timer: None,
                    opacity: px(1.0 - fade),
                    hop: px(hop),
                    live: Live::Polite,
                }
            }
            Phase::Out(at) => Shown {
                text: String::new(),
                timer: None,
                opacity: px(1.0 - ((now - at) / FADE_MS).clamp(0.0, 1.0)),
                hop: 0.0,
                live: Live::Off,
            },
        }
    }
}

/// The glass bubble above the walker, kept inside the card: the line (wrapped, never cut) and
/// the timer, or the ready check.
fn bubble(
    painter: &egui::Painter,
    p: &Palette,
    card: Rect,
    feet: egui::Pos2,
    width: f32,
    s: &Shown,
) {
    let col = |t: &str| p.color(t).unwrap_or_default();
    let font = FontId::proportional(11.5);
    let galley = painter.layout(s.text.clone(), font.clone(), col("txt"), width - 56.0);
    let height = galley.size().y + 12.0;
    let left = (feet.x - width / 2.0).clamp(
        card.left() + 4.0,
        (card.right() - 4.0 - width).max(card.left() + 4.0),
    );
    let rect = Rect::from_min_size(
        pos2(left, feet.y - WALKER_H - height - 4.0),
        vec2(width, height),
    );
    painter.rect(
        rect,
        CornerRadius::same(9),
        col("bg-3"),
        Stroke::new(1.0, col("line")),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(9.0, 6.0), galley, col("txt"));
    match &s.timer {
        Some(t) => painter.text(
            rect.right_top() + vec2(-8.0, 6.0),
            Align2::RIGHT_TOP,
            t,
            FontId::monospace(10.5),
            col("txt-3"),
        ),
        None => painter.text(
            rect.right_top() + vec2(-9.0, 5.0),
            Align2::RIGHT_TOP,
            "\u{2713}",
            font,
            col("green-txt"),
        ),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/fleet/activate/golden.json"
        ))
        .expect("golden")
    }

    #[test]
    fn lines_match_golden() {
        let g = golden();
        for c in g["lines"].as_array().expect("lines") {
            let name = c["name"].as_str().expect("name");
            assert_eq!(clamp_name(name), c["clamped"].as_str().expect("clamped"));
            let want: Vec<String> = serde_json::from_value(c["lines"].clone()).expect("lines");
            assert_eq!(spinup_lines(name), want, "{name}");
        }
    }

    #[test]
    fn picks_match_golden() {
        let g = golden();
        let lines = spinup_lines("Ada");
        for c in g["picks"].as_array().expect("picks") {
            let i = c[0].as_u64().expect("i");
            let el = c[1].as_f64().expect("el");
            assert_eq!(
                pick_line(&lines, i, el),
                c[2].as_str().expect("line"),
                "slot {i} at {el}"
            );
        }
        assert_eq!(pick_line(&["only".to_owned()], 5, 0.0), "only");
        assert_eq!(pick_line(&[], 5, 0.0), "");
    }

    #[test]
    fn tracks_match_golden() {
        let g = golden();
        for c in g["tracks"].as_array().expect("tracks") {
            let a: Vec<f64> = serde_json::from_value(c["args"].clone()).expect("args");
            let t = walk_track(a[0], a[1], a[2], a[3]);
            let o = &c["out"];
            assert_eq!(
                (t.inset, t.run, t.dur),
                (
                    o["inset"].as_f64().unwrap_or(-1.0),
                    o["run"].as_f64().unwrap_or(-1.0),
                    o["dur"].as_f64().unwrap_or(-1.0)
                ),
                "{a:?}"
            );
        }
        let t = walk_track(f64::NAN, f64::NAN, f64::NAN, f64::NAN);
        assert_eq!((t.inset, t.run, t.dur), (6.0, 0.0, MIN_DUR_S));
    }

    fn lane(id: &str, status: &str) -> Lane {
        Lane {
            id: id.into(),
            name: String::new(),
            cwd: "/p/ada".into(),
            repo_key: String::new(),
            repo_hue: 0,
            chip: String::new(),
            status: status.into(),
            shown: status.into(),
            turns: 0,
            respawns: 0,
            approval: None,
            acts: crate::areas::fleet::actions::LaneActs::default(),
            card: crate::areas::fleet::lane::LaneWire::default(),
        }
    }

    #[test]
    fn walker_lifecycle_like_sync_lanes() {
        let mut s = Spinups::default();
        s.sync(&[lane("a", "starting"), lane("b", "starting")], 0.0);
        assert_eq!(
            s.walkers["a"].name, "ada",
            "an unnamed lane walks under its folder name"
        );
        // Ready before MIN_SHOW_MS: still starting; error: a quiet fade at once.
        s.sync(&[lane("a", "idle"), lane("b", "error")], 500.0);
        assert_eq!(s.walkers["a"].phase, Phase::Start);
        assert_eq!(s.walkers["b"].phase, Phase::Out(500.0));
        s.sync(&[lane("a", "idle"), lane("b", "error")], 1200.0);
        assert_eq!(s.walkers["a"].phase, Phase::Ready(1200.0));
        assert!(!s.walkers.contains_key("b"), "faded");
        // Starting again brings it back, its first start kept.
        s.sync(&[lane("a", "starting")], 1300.0);
        assert_eq!(
            (s.walkers["a"].phase, s.walkers["a"].started),
            (Phase::Start, 0.0)
        );
        s.sync(&[lane("a", "idle")], 2000.0);
        s.sync(&[lane("a", "idle")], 2000.0 + READY_MS + FADE_MS);
        assert!(s.walkers.is_empty());
        let mut bare = lane("d", "starting");
        bare.cwd = String::new();
        s.sync(&[bare], 0.0);
        assert_eq!(
            s.walkers["d"].lines.len(),
            15,
            "no name, no folder: still has lines"
        );
        s.walkers.clear();
        s.sync(&[lane("c", "starting")], 0.0);
        s.sync(&[], 10.0);
        assert!(s.walkers.is_empty(), "a gone card drops its walker");
    }

    /// What one frame showed of the walker of lane `a`.
    struct Frame {
        /// Where his picture is.
        at: Vec<Rect>,
        /// His picture is another one than the frame before.
        redrawn: bool,
        /// When the next frame is due.
        next: Duration,
    }

    fn frame(ctx: &egui::Context, s: &Spinups, now: f64) -> Frame {
        let palette = lucid_ui_kit::theme::palette("lucid-dark").expect("theme");
        let card = Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 300.0));
        let input = egui::RawInput {
            screen_rect: Some(card.expand(100.0)),
            ..egui::RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            s.draw(ui, palette, &lane("a", "starting"), card, now);
        });
        // Text is drawn from egui's own texture, a figure from one of its own.
        let font = egui::TextureId::default();
        let at = out
            .shapes
            .iter()
            .filter(|c| matches!(&c.shape, egui::Shape::Mesh(m) if m.texture_id != font))
            .map(|c| c.shape.visual_bounding_rect())
            .collect();
        let redrawn = out.textures_delta.set.keys().any(|id| *id != font);
        out.textures_delta.clear();
        let next = out.viewport_output.values().map(|v| v.repaint_delay).min();
        Frame {
            at,
            redrawn,
            next: next.expect("a viewport"),
        }
    }

    #[test]
    fn a_calm_walker_stands_and_asks_for_no_frame() {
        let ctx = egui::Context::default();
        let mut s = Spinups {
            calm: true,
            ..Spinups::default()
        };
        s.sync(&[lane("a", "starting")], 0.0);
        // egui itself asks for more frames at first.
        for _ in 0..3 {
            frame(&ctx, &s, 0.0);
        }
        let first = frame(&ctx, &s, 0.0);
        assert_eq!(first.at.len(), 1);
        // A walk there and back takes 11.75 s on this card.
        for now in [700.0, 2500.0, 6500.0, 11_000.0] {
            let f = frame(&ctx, &s, now);
            assert_eq!(f.at, first.at, "at {now}");
            assert!(!f.redrawn, "another pose at {now}");
            assert_eq!(f.next, Duration::MAX, "at {now}");
        }
        s.calm = false;
        let walking = frame(&ctx, &s, 2500.0);
        assert_ne!(walking.at, first.at);
        assert!(walking.redrawn && walking.next < Duration::from_secs(1));
    }

    #[test]
    fn text_helpers_like_ts() {
        assert_eq!(fmt_elapsed(0.0), "0:00");
        assert_eq!(fmt_elapsed(7400.0), "0:07");
        assert_eq!(fmt_elapsed(92_000.0), "1:32");
        assert_eq!(fmt_elapsed(-5.0), "0:00");
        assert_eq!(fmt_elapsed(f64::NAN), "0:00");
        assert_eq!(bubble_width_for(300.0), 210.0);
        assert_eq!(bubble_width_for(1000.0), 400.0);
        assert_eq!(bubble_width_for(100.0), 160.0);
        assert_eq!(ready_line("Ada"), "Ada is ready");
        let n = clamp_name(&"x".repeat(40));
        assert_eq!(n.encode_utf16().count(), NAME_MAX);
        assert_eq!(clamp_name("   "), "Agent");
    }
}
