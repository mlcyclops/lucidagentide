// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Spin-up walkers (`desktop/renderer/agent_spinup.ts`): while a Fleet lane is `starting`, a
//! small standing Lucid walks along the top edge of its card's composer under a speech bubble
//! that cycles status lines with an elapsed timer, turns honest after 30 s and 90 s, says
//! "NAME is ready" with a hop and fades. Nothing here takes the pointer.

use std::collections::HashMap;
use std::time::Duration;

use egui::{Color32, Rect, Stroke, Ui, pos2, vec2};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::paint::{BoxShadow, Gradient, alpha, box_shadows, fill_rect, mix, paint_icon};
use lucid_ui_kit::type_scale::TypeStyle;

use crate::areas::fleet::agents::{AgentPalette, walker_art};
use crate::areas::fleet::wire::Lane;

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
/// `FEET`: how far down the art his feet are.
const FEET: f32 = 44.0 / 48.0;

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
    /// His Agent's colors.
    pal: AgentPalette,
}

/// The walkers over starting lane cards, keyed by lane id (`syncLanes`).
#[derive(Debug, Default)]
pub(crate) struct Spinups {
    walkers: HashMap<String, Walker>,
}

impl Spinups {
    /// Brings the walkers in line with the lanes at `now` (ms).
    pub(crate) fn sync(
        &mut self,
        lanes: &[Lane],
        now: f64,
        palette: &dyn Fn(&str) -> AgentPalette,
    ) {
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
                pal: palette(&l.cwd),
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

    /// Draws the lane's walker at `now` (ms), if it has one: on the edge of the composer, `floor`, over the card.
    pub(crate) fn draw(&self, ui: &mut Ui, lane: &str, card: Rect, floor: f32, now: f64) {
        let Some(w) = self.walkers.get(lane) else {
            return;
        };
        ui.ctx().request_repaint_after(Duration::from_millis(100));
        let shown = w.shown(now);
        let mut painter = ui.painter_at(card);
        painter.set_opacity(shown.opacity);
        // Reduced motion (egui's animation time off) stands him still, as perf tier minimal does.
        let calm = ui.style().animation_time <= 0.0;
        let track = card.width();
        let bubble_w = bubble_width_for(f64::from(track));
        let tr = walk_track(
            f64::from(track),
            bubble_w,
            f64::from(WALKER_H * 40.0 / 48.0),
            WALK_SPEED,
        );
        // Ready: he stops where he is.
        let walked = match w.phase {
            Phase::Ready(at) => at,
            _ => now,
        };
        let along = if calm || tr.run <= 0.0 {
            tr.inset + tr.run / 2.0
        } else {
            let phase = ((walked - w.started) / 1000.0 / tr.dur).rem_euclid(1.0);
            tr.inset + tr.run * (1.0 - (2.0 * phase - 1.0).abs())
        };
        // `spwLegL`: a stride of .62 s; `spwFace`: he faces the way he goes; `spwBob`.
        let still = calm || tr.run <= 0.0 || shown.timer.is_none();
        let beat = now / 1000.0 / 0.62 * std::f64::consts::TAU;
        let (swing, bob) = if still {
            (0.0, 0.0)
        } else {
            (px(beat.cos()), px((2.0 * beat).cos().abs() - 1.0) * 0.8)
        };
        let back = ((walked - w.started) / 1000.0 / tr.dur).rem_euclid(1.0) > 0.5;
        let feet = pos2(card.left() + px(along), floor - shown.hop);
        let size = vec2(WALKER_H * 40.0 / 48.0, WALKER_H);
        let at = pos2(feet.x - size.x / 2.0, feet.y - WALKER_H * FEET + bob);
        walker_art(
            &painter,
            Rect::from_min_size(at, size),
            &w.pal,
            swing,
            back || still,
        );
        if shown.text.is_empty() {
            return;
        }
        let l = look(ui.ctx());
        let tip = feet - vec2(0.0, WALKER_H * FEET + 8.0);
        bubble(&painter, l, &w.pal, (card, tip, px(bubble_w)), &shown);
        // Screen readers hear the first line and the ready line only (aria-live polite, else off).
        ui.ctx()
            .accesskit_node_builder(ui.make_persistent_id(("spinup", lane)), |n| {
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

/// `.spw-bubble`: the glass above the walker, kept inside the card: the line and the timer, or the check.
/// `tip` is the bubble's bottom edge over his head.
fn bubble(
    painter: &egui::Painter,
    l: &Look,
    pal: &AgentPalette,
    (card, tip, most): (Rect, egui::Pos2, f32),
    s: &Shown,
) {
    const TEXT: TypeStyle = TypeStyle::new(12.0).weight(600.0).line(1.35);
    const TIME: TypeStyle = TypeStyle::new(10.5).weight(600.0).line(1.4);
    let ctx = painter.ctx();
    let time = s
        .timer
        .as_ref()
        .map(|t| TIME.one_line(ctx, t, l.txt_3, f32::INFINITY));
    let end = time.as_ref().map_or(13.0, |t| t.size().x + 12.0);
    let line = TEXT.one_line(ctx, &s.text, l.txt, most - 11.0 - 6.0 - 7.0 - end - 2.0);
    let size = vec2(
        line.size().x + 11.0 + 6.0 + 7.0 + end + 2.0,
        TEXT.line_px() + 12.0,
    );
    let left = (tip.x - size.x / 2.0).clamp(
        card.left() + 6.0,
        (card.right() - 6.0 - size.x).max(card.left() + 6.0),
    );
    let rect = Rect::from_min_size(pos2(left, tip.y - size.y), size);
    let edge = Stroke::new(1.0, mix(pal.g, 0.55, l.line));
    let glow = [
        BoxShadow {
            offset: vec2(0.0, 8.0),
            blur: 20.0,
            spread: -10.0,
            color: alpha(Color32::BLACK, 0.75),
            inset: false,
        },
        BoxShadow {
            offset: egui::Vec2::ZERO,
            blur: 16.0,
            spread: -3.0,
            color: alpha(pal.g, 0.5),
            inset: false,
        },
    ];
    box_shadows(painter, rect, 12.0, glow.iter());
    // The tail: a corner of the same edge under the box, over his head.
    let foot = |dx: f32, dy: f32| pos2(tip.x + dx, rect.bottom() - 1.0 + dy);
    let tail = [foot(-6.0, 0.0), foot(0.0, 6.0), foot(6.0, 0.0)];
    let ground = l.bg_2;
    let top = mix(pal.g, 0.12, l.bg_3);
    let fill = Gradient::linear(165.0, top, ground);
    fill_rect(painter, rect, 12.0, &fill.into());
    painter.rect_stroke(rect, 12.0, edge, egui::StrokeKind::Inside);
    painter.add(egui::Shape::convex_polygon(
        tail.to_vec(),
        ground,
        Stroke::NONE,
    ));
    painter.add(egui::Shape::line(tail.to_vec(), edge));
    let at = pos2(rect.left() + 12.0, rect.center().y - line.size().y / 2.0);
    painter.galley(at, line, l.txt);
    let spot = Rect::from_min_max(
        pos2(rect.right() - 7.0 - end, rect.top() + 6.0),
        rect.max - vec2(7.0, 6.0),
    );
    if let Some(t) = time {
        let pill = Rect::from_center_size(spot.center(), vec2(end, TIME.line_px() + 2.0));
        painter.rect_filled(pill, 7.0, mix(pal.g, 0.10, l.bg_3));
        painter.galley(pill.center() - t.size() / 2.0, t, l.txt_3);
    } else {
        let mark = Rect::from_center_size(spot.center(), egui::Vec2::splat(13.0));
        paint_icon(painter, mark, "check", pal.g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::fleet::agents::{Theme, theme_palette};

    fn pal() -> AgentPalette {
        theme_palette(Theme::Lucid)
    }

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
        s.sync(
            &[lane("a", "starting"), lane("b", "starting")],
            0.0,
            &|_| pal(),
        );
        assert_eq!(
            s.walkers["a"].name, "ada",
            "an unnamed lane walks under its folder name"
        );
        // Ready before MIN_SHOW_MS: still starting; error: a quiet fade at once.
        s.sync(&[lane("a", "idle"), lane("b", "error")], 500.0, &|_| pal());
        assert_eq!(s.walkers["a"].phase, Phase::Start);
        assert_eq!(s.walkers["b"].phase, Phase::Out(500.0));
        s.sync(&[lane("a", "idle"), lane("b", "error")], 1200.0, &|_| pal());
        assert_eq!(s.walkers["a"].phase, Phase::Ready(1200.0));
        assert!(!s.walkers.contains_key("b"), "faded");
        // Starting again brings it back, its first start kept.
        s.sync(&[lane("a", "starting")], 1300.0, &|_| pal());
        assert_eq!(
            (s.walkers["a"].phase, s.walkers["a"].started),
            (Phase::Start, 0.0)
        );
        s.sync(&[lane("a", "idle")], 2000.0, &|_| pal());
        s.sync(&[lane("a", "idle")], 2000.0 + READY_MS + FADE_MS, &|_| {
            pal()
        });
        assert!(s.walkers.is_empty());
        let mut bare = lane("d", "starting");
        bare.cwd = String::new();
        s.sync(&[bare], 0.0, &|_| pal());
        assert_eq!(
            s.walkers["d"].lines.len(),
            15,
            "no name, no folder: still has lines"
        );
        s.walkers.clear();
        s.sync(&[lane("c", "starting")], 0.0, &|_| pal());
        s.sync(&[], 10.0, &|_| pal());
        assert!(s.walkers.is_empty(), "a gone card drops its walker");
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
