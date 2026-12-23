// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The metric tiles of the collapsed inspector (`renderMetricsRail`, `.tile`).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, CornerRadius, CursorIcon, FontId, Galley, Pos2, Rect, Response, Role, Sense, Shape,
    Stroke, StrokeKind, TextFormat, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::reduced_motion;
use lucid_ui_kit::paint::{BoxShadow, Gradient, alpha, box_shadows, fill_rect, mix};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::format::fmt_num;
use lucid_ui_kit::widgets::tooltip;
use serde_json::Value;

use super::draw::color;
use super::memory::count;
use super::{Do, Panels};

/// `.tile`: 9 + 15 + 3 + 11 + 8 and its border.
const HEIGHT: f32 = 48.0;
/// How long a changed tile shines (`tileNumBloom`).
const BLOOM_S: f64 = 1.5;
/// One turn of the attention sweep, and its beat: slow enough to cost little.
const SWEEP_S: f64 = 3.2;
const SWEEP_STEP: Duration = Duration::from_millis(66);

/// One metric tile.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tile {
    value: String,
    label: &'static str,
    tip: String,
    /// `.tile.g`, `.tile.c`, ...: the tile's own accent.
    tint: &'static str,
    /// `.tile.attn`: it needs a look.
    alert: bool,
    /// Egui time the value last changed.
    changed: Option<f64>,
}

/// What each tile read last, to see it change.
#[derive(Debug, Default)]
pub(super) struct Seen(HashMap<&'static str, (String, Option<f64>)>);

impl Seen {
    fn mark(&mut self, t: &mut Tile, now: f64) {
        // The first paint is no change, and neither is a first reading.
        match self.0.get_mut(t.label) {
            Some((was, at)) => {
                if *was != t.value {
                    *at = (was != "?").then_some(now);
                    was.clone_from(&t.value);
                }
                t.changed = *at;
            }
            None => {
                self.0.insert(t.label, (t.value.clone(), None));
            }
        }
    }
}

fn tile(value: String, label: &'static str, tint: &'static str, tip: &str) -> Tile {
    Tile {
        value,
        label,
        tint,
        tip: tip.to_owned(),
        ..Tile::default()
    }
}

fn row_count(row: &Value) -> Option<f64> {
    let n = row.get("n")?;
    n.as_f64().or_else(|| n.as_str()?.parse().ok())
}

impl Panels {
    /// The tiles, from the session, the security snapshot and the last line count. A figure the
    /// engine did not give reads "?", never zero.
    pub(crate) fn tiles(&mut self, security: Option<&Value>, now: f64) -> Vec<Tile> {
        let session = self.memory.value.as_ref().map(|m| &m.session);
        let unknown = || "?".to_owned();
        // No session yet is zero; no answer is unknown.
        let (hit, current, turns) = match session {
            Some(Ok(Some(s))) => (
                Some(s.cache.hit),
                Some(count(s.current)),
                Some(count(s.turns)),
            ),
            Some(Ok(None)) => (Some(0.0), Some(0.0), Some(0.0)),
            Some(Err(())) | None => (None, None, None),
        };
        let average = current
            .zip(turns)
            .map(|(c, t)| if t > 0.0 { (c / t).round() } else { 0.0 });
        let rows = |k: &str| security.and_then(|d| d[k].as_array());
        let findings = rows("findings").map(|r| r.iter().filter_map(row_count).sum::<f64>());
        let held = rows("quarantine").map(Vec::len);
        let lines = self.lines_tile();
        let mut tiles = vec![
            tile(
                hit.map_or_else(unknown, |h| format!("{:.0}%", h * 100.0)),
                "savings",
                "green",
                "How much the prompt cache saves you. The AI re-reads the same background every turn; that repeated part is billed at about one-tenth the price - roughly 90% off. This is how much of this turn was that cheap repeat, so a higher number means a smaller bill.",
            ),
            tile(
                average.map_or_else(unknown, fmt_num),
                "avg/turn",
                "cyan",
                "Average tokens per turn",
            ),
            tile(
                current.map_or_else(unknown, fmt_num),
                "context",
                "blue",
                "Context tokens in use this turn",
            ),
            tile(
                turns.map_or_else(unknown, fmt_num),
                "turns",
                "blue-2",
                "Agent turns in this session",
            ),
            lines,
            Tile {
                alert: findings.is_some_and(|f| f > 0.0),
                ..tile(
                    findings.map_or_else(unknown, fmt_num),
                    "findings",
                    "accent-2",
                    "Scanner findings so far",
                )
            },
            Tile {
                alert: held.is_some_and(|h| h > 0),
                ..tile(
                    held.map_or_else(unknown, |h| h.to_string()),
                    "quarantined",
                    "red",
                    "Artifacts currently quarantined",
                )
            },
        ];
        for t in &mut tiles {
            self.seen.mark(t, now);
        }
        tiles
    }

    /// The last line count, or the offer of one.
    fn lines_tile(&self) -> Tile {
        let mut lines = tile(
            "count".to_owned(),
            "lines",
            "green",
            "Workspace lines this month. LUCID does not run git until you ask, so nothing is counted yet. Click to count with git.",
        );
        if self.counting {
            "...".clone_into(&mut lines.value);
            "Counting this month's workspace lines with git. This runs only because you asked."
                .clone_into(&mut lines.tip);
        } else if let Some(ca) = self
            .code
            .value
            .as_ref()
            .filter(|c| c.totals.files > 0 || c.counted_at.is_some())
        {
            let counted = ca
                .counted_at
                .as_deref()
                .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                .map(|t| format!(" Counted {}.", super::ago(self.now_ms - super::millis(t))))
                .unwrap_or_default();
            lines.value = format!("+{}", fmt_num(count(ca.totals.added)));
            lines.tip = format!(
                "Workspace activity this month ({}): {} lines added, {} deleted across {} files. This is REPO activity (all commits), not AI-authored lines.{counted} Click to recount with git.",
                ca.month,
                fmt_num(count(ca.totals.added)),
                fmt_num(count(ca.totals.deleted)),
                fmt_num(count(ca.totals.files)),
            );
        }
        lines
    }

    /// Draws the tiles; a click on "lines" asks git to count.
    pub(crate) fn tiles_ui(ui: &mut Ui, p: &Palette, tiles: &[Tile]) -> Option<Do> {
        let mut act = None;
        for t in tiles {
            if draw(ui, p, t).clicked() && t.label == "lines" && t.value != "..." {
                act = Some(Do::CountLines);
            }
        }
        act
    }
}

fn galley(ui: &Ui, s: &str, font: FontId, ink: Color32, spacing: f32) -> Arc<Galley> {
    let mut format = TextFormat::simple(font, ink);
    format.extra_letter_spacing = spacing;
    let mut job = LayoutJob::single_section(s.to_owned(), format);
    job.wrap = TextWrapping::truncate_at_width(120.0);
    ui.painter().layout_job(job)
}

fn number(ui: &Ui, t: &Tile, ink: Color32) -> Arc<Galley> {
    galley(ui, &t.value, FontId::monospace(15.0), ink, -0.3)
}

fn caption(ui: &Ui, t: &Tile, ink: Color32) -> Arc<Galley> {
    galley(
        ui,
        &t.label.to_uppercase(),
        FontId::proportional(7.5),
        ink,
        0.4,
    )
}

/// The widest line of the tiles, for the rail's width.
pub(crate) fn widest(ui: &Ui, tiles: &[Tile]) -> f32 {
    let plain = Color32::PLACEHOLDER;
    tiles
        .iter()
        .map(|t| {
            number(ui, t, plain)
                .size()
                .x
                .max(caption(ui, t, plain).size().x)
        })
        .fold(0.0, f32::max)
}

/// The point `at` (0 to 1) of the way round `r`, clockwise from the top left.
fn around(r: Rect, at: f32) -> Pos2 {
    let (w, h) = (r.width(), r.height());
    let mut d = at.rem_euclid(1.0) * 2.0 * (w + h);
    for (from, step, len) in [
        (r.left_top(), vec2(1.0, 0.0), w),
        (r.right_top(), vec2(0.0, 1.0), h),
        (r.right_bottom(), vec2(-1.0, 0.0), w),
    ] {
        if d <= len {
            return from + step * d;
        }
        d -= len;
    }
    r.left_bottom() - vec2(0.0, d)
}

/// `.tile`: the number over its label.
fn draw(ui: &mut Ui, p: &Palette, t: &Tile) -> Response {
    let sense = if t.label == "lines" {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), sense);
    let role = if t.label == "lines" {
        Role::Button
    } else {
        Role::Label
    };
    resp.widget_info(|| WidgetInfo::labeled(role, true, format!("{}: {}", t.label, t.value)));
    let now = ui.input(|i| i.time);
    let still = reduced_motion(ui.ctx());
    let bloom = t
        .changed
        .map(|at| (now - at) / BLOOM_S)
        .filter(|age| *age < 1.0 && !still);
    let tint = color(p, t.tint);
    let painter = ui.painter();
    let glow = |c: Color32, y: f32, blur: f32| BoxShadow {
        offset: vec2(0.0, y),
        blur,
        spread: -blur,
        color: c,
        inset: false,
    };
    let mut shadows = vec![glow(alpha(color(p, "sh-rgb"), 0.5), 2.0, 6.0)];
    if t.alert {
        shadows.push(glow(alpha(tint, 0.65), 0.0, 14.0));
    }
    box_shadows(painter, rect, 12.0, shadows.iter());
    fill_rect(
        painter,
        rect,
        12.0,
        &Gradient::linear(180.0, color(p, "bg-3"), color(p, "bg-2")).into(),
    );
    let line = color(p, "line");
    let edge = if t.alert {
        mix(tint, 0.42, line)
    } else if let Some(age) = bloom {
        mix(tint, super::draw::narrow(1.0 - age), line)
    } else if resp.hovered() {
        mix(tint, 0.34, line)
    } else {
        line
    };
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let lit = t.alert || bloom.is_some();
    let ink = if lit { tint } else { color(p, "txt") };
    let value = number(ui, t, ink);
    let label = caption(ui, t, color(p, "txt-3"));
    let at = |w: f32, y: f32| pos2(rect.center().x - w / 2.0, y);
    let painter = ui.painter();
    painter.galley(
        at(value.size().x, rect.top() + 18.0 - value.size().y / 2.0),
        value,
        Color32::PLACEHOLDER,
    );
    painter.galley(
        at(label.size().x, rect.bottom() - 14.0 - label.size().y / 2.0),
        label,
        Color32::PLACEHOLDER,
    );
    if resp.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(2.0, color(p, "accent-2")),
            StrokeKind::Outside,
        );
    }
    if bloom.is_some() {
        ui.ctx().request_repaint();
    }
    // The sweep runs only for a tile that needs a look, in a window the user is at.
    if t.alert && !still && ui.input(|i| i.focused) {
        let head = super::draw::narrow((now / SWEEP_S).fract());
        let track = rect.shrink(1.0);
        let points = (0..=8_u8)
            .map(|i| around(track, head - 0.18 * (1.0 - f32::from(i) / 8.0)))
            .collect();
        ui.painter()
            .add(Shape::line(points, Stroke::new(1.4, tint)));
        ui.ctx().request_repaint_after(SWEEP_STEP);
    }
    let resp = if t.label == "lines" {
        resp.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        resp
    };
    tooltip(resp, &format!("{}|{}", t.label, t.tip))
}
