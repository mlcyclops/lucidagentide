// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The toast stack (`desktop/renderer/ui.ts` `showToast`, P-TOAST.2): newest on top, older ones
//! tucked behind it, opening into a column while hovered; each toast counts down, fades and goes,
//! and a fading toast the pointer reaches stays until dismissed. Layout and life rules are
//! [`super::toast_stack`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{
    Area, Color32, Context, Frame, Id, LayerId, Order, Pos2, Rect, RichText, Stroke, StrokeKind,
    pos2, vec2,
};

use super::controls::{CONTROL_H, icon_button};
use super::toast_stack::{
    CLOSE_MS, Life, MAX_PEEK, PEEK, Phase, collapsed_slots, expanded_slots, overflow,
};
use crate::look::enabled;
use crate::parts::toast as kit;
use crate::theme::Palette;

/// Width of a toast card.
const WIDTH: f32 = 360.0;
/// Distance from the window's top and right edges.
const EDGE: f32 = 12.0;
/// The height a toast takes before it was drawn once.
const UNMEASURED: f32 = 70.0;

/// A toast's tone: its accent color and its role (warn and danger are alerts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of ui.ts ToastTone")]
pub enum ToastTone {
    /// A confirmation (the default).
    #[default]
    Ok,
    /// Information.
    Info,
    /// A warning.
    Warn,
    /// A failure.
    Danger,
}

impl ToastTone {
    fn token(self) -> &'static str {
        match self {
            Self::Ok => "green",
            Self::Info => "accent",
            Self::Warn => "amber",
            Self::Danger => "red",
        }
    }
}

/// A button under a toast's text (`ui.ts` `ToastAction`). Pressing it closes the toast. Clones
/// share the press, so whoever pushed the toast keeps one and asks it [`ToastAction::take_press`].
#[derive(Clone, Debug, Default)]
pub struct ToastAction {
    label: String,
    danger: bool,
    pressed: Arc<AtomicBool>,
}

impl ToastAction {
    /// A button reading `label`.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// Color it as destructive.
    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Its text.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Press it, as a click on it does.
    pub fn press(&self) {
        self.pressed.store(true, Ordering::Release);
    }

    /// Whether it was pressed since the last ask.
    pub fn take_press(&self) -> bool {
        self.pressed.swap(false, Ordering::AcqRel)
    }

    /// Whether [`ToastAction::danger`] marked it.
    pub(crate) fn is_danger(&self) -> bool {
        self.danger
    }

    /// Whether a toast, queued or on screen, still holds a clone of this action.
    pub fn is_offered(&self) -> bool {
        Arc::strong_count(&self.pressed) > 1
    }
}

impl PartialEq for ToastAction {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.pressed, &other.pressed)
    }
}

/// What a toast says.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ToastOpts {
    /// Bold first line.
    pub title: String,
    /// Body.
    pub desc: String,
    /// Small print under the body.
    pub meta: Option<String>,
    /// Milliseconds before it fades; `None` (or <= 0) stays until dismissed.
    pub timeout_ms: Option<f64>,
    /// Its tone.
    pub tone: ToastTone,
    /// A toast replaces the earlier one with the same key.
    pub key: Option<&'static str>,
    /// Buttons under the text, left to right.
    pub actions: Vec<ToastAction>,
}

impl ToastOpts {
    /// A toast with a title and body, no timeout, tone [`ToastTone::Ok`].
    pub fn new(title: impl Into<String>, desc: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            desc: desc.into(),
            ..Self::default()
        }
    }

    /// Fade after `ms` milliseconds.
    #[must_use]
    pub fn timeout(mut self, ms: f64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }

    /// Set the replace key.
    #[must_use]
    pub fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }

    /// Add a button after the earlier ones.
    #[must_use]
    pub fn action(mut self, action: ToastAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Set the tone.
    #[must_use]
    pub fn tone(mut self, tone: ToastTone) -> Self {
        self.tone = tone;
        self
    }
}

#[derive(Debug)]
struct Toast {
    id: u64,
    opts: ToastOpts,
    life: Life,
    /// It was in the stack on an earlier frame.
    seen: bool,
    /// Milliseconds left of the dismiss fade.
    closing_left: f64,
    /// Measured last frame.
    rect: Rect,
}

/// The rows no toast may lie over: (pass, the rows of that pass, the rows of the pass before).
type Keep = (u64, Vec<Rect>, Vec<Rect>);

/// Room between a kept row and the toasts moved below it.
/// How soon held toasts are looked at again.
const HOLD_LOOK: std::time::Duration = std::time::Duration::from_millis(100);
const KEPT_GAP: f32 = 8.0;

fn keep_id() -> Id {
    Id::unique("lucid-toast-keep-clear")
}

/// A dialog's or panel's header row, or a control row that must stay in reach: toasts move below it.
/// Call it every frame the row shows.
pub fn keep_clear(ctx: &Context, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let kept = d.get_temp_mut_or_default::<Keep>(keep_id());
        if kept.0 != pass {
            let last = std::mem::take(&mut kept.1);
            kept.2 = if kept.0 + 1 == pass { last } else { Vec::new() };
            kept.0 = pass;
        }
        kept.1.push(rect);
    });
}

fn hold_id() -> Id {
    Id::unique("lucid-toasts-held")
}

/// Toasts wait, unshown and unaged, while this is called every frame: for what must be read before
/// anything else, such as the first-run dialogs.
pub fn hold(ctx: &Context) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(hold_id(), pass));
}

/// Whether [`hold`] was called in this pass or the one before (its dialog may be drawn after the
/// toasts).
fn held_off(ctx: &Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<u64>(hold_id()))
        .is_some_and(|at| at + 1 >= pass)
}

/// The rows kept clear in this pass or the one before (some are drawn after the toasts).
fn kept(ctx: &Context) -> Vec<Rect> {
    let pass = ctx.cumulative_pass_nr();
    let mut rows = ctx
        .data(|d| d.get_temp::<Keep>(keep_id()))
        .map(|(at, mut now, last)| {
            if at == pass {
                now.extend(last);
            } else if at + 1 != pass {
                now.clear();
            }
            now
        })
        .unwrap_or_default();
    rows.sort_by(|a, b| a.top().total_cmp(&b.top()));
    rows
}

/// The first place at or below `toasts` that lies on none of `rows` (sorted by top), and never past
/// `floor`, the lowest top that keeps the toasts in the window.
fn below(mut toasts: Rect, rows: &[Rect], floor: f32) -> f32 {
    for row in rows {
        if row.intersects(toasts) {
            toasts = toasts.translate(vec2(0.0, row.bottom() + KEPT_GAP - toasts.top()));
        }
    }
    toasts.top().min(floor)
}

/// The app's toast stack; push toasts any time and call [`ToastStack::show`] every frame.
#[derive(Debug, Default)]
pub struct ToastStack {
    /// Oldest first.
    toasts: Vec<Toast>,
    next_id: u64,
    last_time: Option<f64>,
    /// The pointer was on it in the last frame.
    held: bool,
    /// Room at the right edge the toasts keep clear of.
    right_inset: f32,
    /// Where the newest toast's top edge was drawn.
    top: f32,
}

impl ToastStack {
    /// Keeps the toasts left of a panel `width` wide at the right edge of the window; 0 for none.
    pub fn set_right_inset(&mut self, width: f32) {
        self.right_inset = width;
    }

    /// Show a toast; returns its id for [`ToastStack::dismiss`]. Past the cap the oldest goes.
    pub fn push(&mut self, opts: ToastOpts) -> u64 {
        if let Some(key) = opts.key {
            self.dismiss_key(key);
        }
        let id = self.next_id;
        self.next_id += 1;
        let life = Life::start(opts.timeout_ms);
        self.toasts.push(Toast {
            id,
            opts,
            life,
            seen: false,
            closing_left: CLOSE_MS,
            rect: Rect::NOTHING,
        });
        let alive = self
            .toasts
            .iter()
            .filter(|t| t.life.phase != Phase::Closing)
            .count();
        for t in self
            .toasts
            .iter_mut()
            .filter(|t| t.life.phase != Phase::Closing)
            .take(overflow(alive))
        {
            t.life = t.life.close();
        }
        id
    }

    /// Dismiss every toast shown under `key`.
    pub fn dismiss_key(&mut self, key: &str) {
        for t in self.toasts.iter_mut().filter(|t| t.opts.key == Some(key)) {
            t.life = t.life.close();
        }
    }

    /// Dismiss a toast (it fades out over `CLOSE_MS`).
    pub fn dismiss(&mut self, id: u64) {
        if let Some(t) = self.toasts.iter_mut().find(|t| t.id == id) {
            t.life = t.life.close();
        }
    }

    /// Toasts not yet removed (closing ones included).
    pub fn len(&self) -> usize {
        self.toasts.len()
    }

    /// No toasts.
    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    /// The layer ids of the toasts in the stack (screen readers of the window leave them out).
    pub fn layer_ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.toasts.iter().map(|t| toast_id(t.id))
    }

    /// Advance the clock and draw the stack in the window's top-right corner, colored from `palette`.
    pub fn show(&mut self, ctx: &Context, palette: &Palette) {
        let now = ctx.input(|i| i.time) * 1000.0;
        let dt = self.last_time.map_or(0.0, |t| now - t);
        self.last_time = Some(now);
        if held_off(ctx) {
            if !self.toasts.is_empty() {
                ctx.request_repaint_after(HOLD_LOOK);
            }
            return;
        }
        // An idle window is not drawn: the time before a toast came is not part of its life.
        let first_dt = dt.min(ctx.input(|i| f64::from(i.predicted_dt)) * 1000.0);
        let still_held = self.age(ctx, dt, first_dt);

        let screen = ctx.content_rect();
        let on = enabled(ctx);
        let take = if on {
            kit::WIDTH + kit::RIGHT
        } else {
            WIDTH + EDGE
        };
        let left = (screen.right() - self.right_inset - take).max(screen.left() + EDGE);
        let open: Vec<usize> = (0..self.toasts.len())
            .rev()
            .filter(|&i| self.toasts[i].life.phase != Phase::Closing)
            .collect();
        let heights: Vec<f32> = open
            .iter()
            .map(|&i| self.toasts[i].rect.height().max(0.0))
            .collect();
        let y = self.place(ctx, left, take - EDGE, &heights);
        let origin = pos2(left, y);
        let slots = if self.held {
            expanded_slots(&heights, screen.bottom() - origin.y - EDGE)
        } else {
            collapsed_slots(&heights)
        };
        let mut dismissed = Vec::new();
        // Oldest first, so the newest paints on top.
        for (&i, slot) in open.iter().zip(&slots).rev() {
            if slot.hidden {
                continue;
            }
            let t = &mut self.toasts[i];
            let fade = match t.life.phase {
                Phase::Fading => t.life.fade / super::toast_stack::FADE_MS,
                Phase::Live | Phase::Sticky | Phase::Closing | Phase::Gone => 1.0,
            };
            let opacity = slot.opacity * as_f32(fade);
            let at = origin + vec2(0.0, slot.y);
            if slot.scale < 1.0 && t.rect.is_positive() {
                // Tucked behind the front toast: only its scaled, clipped card edge shows.
                let size = t.rect.size();
                let w = size.x * slot.scale;
                let card = Rect::from_min_size(
                    at + vec2((size.x - w) / 2.0, 0.0),
                    vec2(w, (size.y - slot.clip.max(0.0)) * slot.scale),
                );
                if on {
                    let p = ctx.layer_painter(LayerId::new(Order::Tooltip, toast_id(t.id)));
                    kit::tucked(&p, card, t.opts.tone, opacity);
                    t.rect = Rect::from_min_size(at, size);
                    continue;
                }
                let accent = palette.color(t.opts.tone.token()).unwrap_or(Color32::GRAY);
                let visuals = &ctx.global_style().visuals;
                ctx.layer_painter(LayerId::new(Order::Tooltip, toast_id(t.id)))
                    .rect(
                        card,
                        visuals.window_corner_radius,
                        visuals.window_fill.gamma_multiply(opacity),
                        Stroke::new(1.0, accent.gamma_multiply(opacity)),
                        StrokeKind::Inside,
                    );
                t.rect = Rect::from_min_size(at, size);
                continue;
            }
            let (rect, closed) = draw(ctx, palette, t, at, opacity);
            t.rect = rect;
            if closed {
                dismissed.push(t.id);
            }
        }
        for id in dismissed {
            self.dismiss(id);
        }
        if self.moves(still_held) {
            ctx.request_repaint();
        }
    }

    /// Moves every toast's life on by `dt` ms, a new one's by `first_dt`, and drops those that are over.
    /// Returns whether the pointer has held the stack since the last frame.
    fn age(&mut self, ctx: &Context, dt: f64, first_dt: f64) -> bool {
        let pointer = ctx.pointer_hover_pos();
        let over = |r: Rect| pointer.is_some_and(|p| r.contains(p));
        // The stack is held open while the pointer is on any toast.
        let held = self
            .toasts
            .iter()
            .any(|t| t.life.phase != Phase::Closing && over(t.rect));
        // While it is held nothing moves and nothing is drawn; that time is not part of a life either.
        let was_held = std::mem::replace(&mut self.held, held);
        let dt = if was_held { first_dt } else { dt };
        for t in &mut self.toasts {
            if over(t.rect) {
                t.life = t.life.touch();
            }
            let dt = if t.seen { dt } else { first_dt };
            t.seen = true;
            t.life = t.life.advance(dt, held);
            if t.life.phase == Phase::Closing {
                t.closing_left -= dt;
            }
        }
        self.toasts
            .retain(|t| t.life.phase != Phase::Gone && t.closing_left > 0.0);
        held && was_held
    }

    /// The top of a stack `width` wide at `left`: below the window's top and any kept row. Not moved
    /// while the pointer is on it: the stack would slide from under it.
    fn place(&mut self, ctx: &Context, left: f32, width: f32, heights: &[f32]) -> f32 {
        let screen = ctx.content_rect();
        // The room the collapsed stack takes; a toast not yet measured counts as a short one.
        let tall = heights.first().map_or(0.0, |h| h.max(UNMEASURED))
            + PEEK * as_f32_len(heights.len().saturating_sub(1).min(MAX_PEEK));
        let top = screen.top() + kit::TOP;
        self.top = if self.held {
            self.top.max(top)
        } else {
            let room = Rect::from_min_size(pos2(left, top), vec2(width, tall));
            below(room, &kept(ctx), (screen.bottom() - EDGE - tall).max(top))
        };
        self.top
    }

    /// Whether the next frame looks different; `still` when the stack is held open.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "one fact about this frame"
    )]
    fn moves(&self, still: bool) -> bool {
        self.toasts
            .iter()
            .any(|t| (t.life.ticking() && !still) || t.life.phase == Phase::Closing)
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "an opacity in 0..=1"
)]
fn as_f32(x: f64) -> f32 {
    x as f32
}

/// A count of peeking toasts, at most [`MAX_PEEK`].
fn as_f32_len(n: usize) -> f32 {
    u8::try_from(n).map_or(0.0, f32::from)
}

/// The layer id of toast `id` (its Area and its tucked card share it).
fn toast_id(id: u64) -> Id {
    Id::unique(("lucid-toast", id))
}

/// The accesskit side of a toast: warn and danger are alerts, the rest polite status updates (ui.ts:546).
fn announce(ui: &egui::Ui, opts: &ToastOpts) {
    let alert = matches!(opts.tone, ToastTone::Warn | ToastTone::Danger);
    ui.ctx().accesskit_node_builder(ui.unique_id(), |n| {
        if alert {
            n.set_role(egui::accesskit::Role::Alert);
            n.set_live(egui::accesskit::Live::Assertive);
        } else {
            n.set_role(egui::accesskit::Role::Status);
            n.set_live(egui::accesskit::Live::Polite);
        }
        n.set_label(opts.title.as_str());
    });
}

/// Draw one toast; returns its rect and whether its dismiss button was clicked.
fn draw(ctx: &Context, palette: &Palette, t: &Toast, at: Pos2, opacity: f32) -> (Rect, bool) {
    if enabled(ctx) {
        let left =
            (t.life.ticking() && t.life.phase == Phase::Live).then(|| as_f32(t.life.fraction()));
        return Area::new(toast_id(t.id))
            .order(Order::Tooltip)
            .fixed_pos(at)
            .show(ctx, |ui| {
                ui.multiply_opacity(opacity);
                announce(ui, &t.opts);
                let (rect, pressed) = kit::draw(ui, &t.opts, left);
                (rect, pressed.closed)
            })
            .inner;
    }
    let accent = palette.color(t.opts.tone.token()).unwrap_or(Color32::GRAY);
    let mut closed = false;
    let area = Area::new(toast_id(t.id))
        // Above floats and the Editor drawer (`.toast` sits over every panel).
        .order(Order::Tooltip)
        .fixed_pos(at)
        .show(ctx, |ui| {
            ui.multiply_opacity(opacity);
            let frame = Frame::popup(ui.style()).stroke(Stroke::new(1.0, accent));
            let inner_w = WIDTH - frame.total_margin().sum().x;
            frame.show(ui, |ui| {
                ui.set_width(inner_w);
                announce(ui, &t.opts);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&t.opts.title).strong().color(accent));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        closed |= icon_button(ui, "x", "Dismiss notification").clicked();
                    });
                });
                ui.label(&t.opts.desc);
                if let Some(meta) = &t.opts.meta {
                    ui.label(RichText::new(meta).small().weak());
                }
                if !t.opts.actions.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for action in &t.opts.actions {
                            let mut label = RichText::new(&action.label);
                            if action.danger {
                                label = label.color(palette.color("red").unwrap_or(Color32::RED));
                            }
                            let button = egui::Button::new(label).min_size(vec2(0.0, CONTROL_H));
                            if ui.add(button).clicked() {
                                action.press();
                                closed = true;
                                ui.ctx().request_repaint();
                            }
                        }
                    });
                }
                if t.life.ticking() && t.life.phase == Phase::Live {
                    let (r, _) = ui
                        .allocate_exact_size(vec2(ui.available_width(), 2.0), egui::Sense::hover());
                    let w = r.width() * as_f32(t.life.fraction());
                    ui.painter().line_segment(
                        [r.left_center(), r.left_center() + vec2(w, 0.0)],
                        Stroke::new(2.0, accent),
                    );
                }
            });
        });
    (area.response.rect, closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyed_toast_replaces_the_one_before_it() {
        let mut s = ToastStack::default();
        s.push(ToastOpts::new("a", "").key("k"));
        s.push(ToastOpts::new("other", ""));
        s.push(ToastOpts::new("b", "").key("k"));
        let open: Vec<&str> = s
            .toasts
            .iter()
            .filter(|t| t.life.phase != Phase::Closing)
            .map(|t| t.opts.title.as_str())
            .collect();
        assert_eq!(open, ["other", "b"]);
    }

    /// Draws `s` once at `time` seconds.
    fn frame(ctx: &Context, s: &mut ToastStack, time: f64) {
        frame_with(ctx, s, time, Vec::new());
    }

    /// The same with `events`; returns how long the window may rest after it.
    fn frame_with(
        ctx: &Context,
        s: &mut ToastStack,
        time: f64,
        events: Vec<egui::Event>,
    ) -> std::time::Duration {
        let palette = crate::theme::palette("lucid-dark").expect("theme");
        let input = egui::RawInput {
            time: Some(time),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| s.show(ui.ctx(), palette));
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }

    /// The pointer on a toast holds it open; the window need not draw it again and again for that.
    #[test]
    fn a_held_toast_lets_the_window_rest_and_goes_on_after_it() {
        let ctx = Context::default();
        let mut s = ToastStack::default();
        s.push(ToastOpts::new("Saved", "").timeout(3000.0));
        for t in 0..10 {
            frame(&ctx, &mut s, f64::from(t) * 0.02);
        }
        let on = egui::Event::PointerMoved(s.toasts[0].rect.center());
        frame_with(&ctx, &mut s, 0.2, vec![on]);
        let mut rest = std::time::Duration::ZERO;
        for t in 0..40 {
            rest = frame_with(&ctx, &mut s, 0.22 + f64::from(t) * 0.02, Vec::new());
        }
        assert!(rest.as_secs() > 60, "{rest:?}");
        // A minute later the pointer leaves: the toast still has the time it had.
        frame_with(&ctx, &mut s, 61.0, vec![egui::Event::PointerGone]);
        assert!(s.toasts[0].life.left > 2500.0, "{:?}", s.toasts[0].life);
        let rest = frame_with(&ctx, &mut s, 61.02, Vec::new());
        assert!(rest.is_zero(), "it counts down again: {rest:?}");
    }

    #[test]
    fn a_toast_after_an_idle_minute_lives_its_whole_time() {
        let ctx = Context::default();
        let mut s = ToastStack::default();
        frame(&ctx, &mut s, 0.0);
        s.push(ToastOpts::new("Saved", "").timeout(3000.0));
        frame(&ctx, &mut s, 60.0);
        assert_eq!(s.toasts.first().map(|t| t.life.phase), Some(Phase::Live));
        assert!(s.toasts[0].life.left > 2900.0, "{:?}", s.toasts[0].life);
        // From then on it ages with the clock.
        frame(&ctx, &mut s, 62.0);
        assert!(s.toasts[0].life.left < 1000.0, "{:?}", s.toasts[0].life);
    }
}
