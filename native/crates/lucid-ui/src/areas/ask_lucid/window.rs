// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The live dock window around the Ask Lucid panel (`createDock` in `desktop/renderer/dock.ts` and
//! the Ask Lucid wiring in `desktop/renderer/app.ts`): docked right, bottom or floating, the mode
//! buttons, resize handles, header drag with the snap preview, Alt+Arrow keys, the minimized pill
//! with its unread dot and working state, the header figure, and the warm-up call on open.
//!
//! The shell floats it over the window (`float_rect`, `float`). Drawn as an area (`show`) the
//! area's own rect stands in for the window viewport and a strip at its top for the title bar.

use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Modifiers, PointerButton, Pos2, Rect,
    Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, vec2,
};
use lucid_ui_kit::look::reduced_motion;
use lucid_ui_kit::paint::{BoxShadow, alpha, box_shadows, mix};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, tooltip};

use super::dock::{
    DOCK_LIMITS, DockMode, DockState, RawDockState, RawRect, STORAGE_KEY, SnapEdge, Viewport,
    clamp_bottom, clamp_float, clamp_right, move_float, normalize_dock_state, parse_dock_state,
    place_float, resize_float, serialize_dock_state, snap_zone,
};
use super::panel::AskLucid;
use crate::areas::fleet::{Theme, theme_palette};
use crate::areas::lucid_art::{Doing, EASE_IN_OUT, Lucid, frames, turn};
use crate::areas::{AreaCtx, EngineCall, PrefsWriteError};

/// The warm-up route the panel posts to when it opens (`bridge.askLucidWarm`, dev.ts:7576).
pub const WARM_PATH: &str = "/api/ask-lucid/warm";
/// The warm-up body: `post("/api/ask-lucid/warm", {})` sends `JSON.stringify({})`.
pub const WARM_BODY: &str = "{}";
/// Height of the strip at the top of the area that stands in for the title bar.
pub const BAR_H: f32 = 40.0;
/// Accessible name of the pill (`Restore ${label}`).
pub const PILL_NAME: &str = "Restore Ask Lucid";
/// How long the figure's done or error flash lasts (s).
const FLASH_S: f64 = 1.6;
/// Width of a docked edge handle.
const EDGE: f32 = 6.0;
/// Size of a header tool button.
const TOOL: f32 = 28.0;
/// Height of the pill.
const PILL_H: f32 = 38.0;
/// Room for the pill's text in any font.
const PILL_ROOM: f32 = 130.0;
/// Pixels a docked header is pulled before it undocks.
const PULL: f32 = 8.0;
/// How often an animated figure or pill repaints.
const FRAME: Duration = Duration::from_millis(66);
/// `.al-fig`.
const FIGURE: f32 = 40.0;
/// What a right dock leaves to its left: the rail, the session list, the agents and the chat.
const BESIDE_RIGHT: f64 = 700.0;
/// Under this header width the tools take a row of their own, over the title.
const TWO_ROWS: f32 = 370.0;
/// Header drag id, relative to the window.
const HEAD_ID: &str = "ask-lucid-dock-head";
/// The eight floating handles (`HANDLES`).
const HANDLES: [&str; 8] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

/// The header figure's state (`MiniState`, ASK-013), drawn as a state indicator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Figure {
    /// Nothing is happening (breathing).
    Idle,
    /// A question is out.
    Working,
    /// An answer landed less than 1.6 s ago.
    Done,
    /// A question failed less than 1.6 s ago.
    Error,
}

impl Figure {
    /// The figure's accessible text.
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Lucid: idle",
            Self::Working => "Lucid: working",
            Self::Done => "Lucid: answered",
            Self::Error => "Lucid: something went wrong",
        }
    }

    /// The figure at `now` for a state that started at `since` (done and error flash for 1.6 s).
    pub(super) fn flash(self, since: f64, now: f64) -> Self {
        // quirk: a newer state's flash is measured from its own start, as the panel's status line is.
        match self {
            Self::Done | Self::Error if now - since >= FLASH_S => Self::Idle,
            s => s,
        }
    }
}

/// What a pointer drag on the dock is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum DragKind {
    /// Moving a floating dock.
    Move,
    /// Pulling a docked header (undocks past 8 px).
    Pull,
    /// The docked edge handle.
    Edge,
    /// A floating handle.
    Handle(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
    kind: DragKind,
    start: Pos2,
    rect: super::dock::Rect,
    w: f64,
    hb: f64,
    zone: Option<SnapEdge>,
}

/// The dock window's own state; lives in [`AskLucid`].
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of the dock's frame loop, as the TS keeps them"
)]
pub struct DockWindow {
    /// The placement, read from egui memory on the first frame.
    state: Option<DockState>,
    open: bool,
    /// The pill's unread dot.
    dot: bool,
    /// The panel is drawn inside the window this frame (the header draws the figure and tools).
    active: bool,
    /// Placement changed by the user and not stored yet.
    dirty: bool,
    drag: Option<Drag>,
    /// The mode laid out this frame (an unplaced float with no room lays out right).
    laid: DockMode,
    vp: Viewport,
    /// The window's top left in screen points.
    origin: Pos2,
    was_working: bool,
    /// The header's height last frame.
    head_h: f32,
    /// The pass the shell last floated it over the window, if it does.
    floated: Option<u64>,
    /// A widget in the dock or on its edge had focus at the end of last frame.
    focus_in: bool,
    /// The question field takes the focus the next time the panel is drawn (set by `open`).
    pub(super) focus_pending: bool,
}

/// `f64` to egui points.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "dock geometry is whole screen pixels, far inside f32"
)]
fn pt(v: f64) -> f32 {
    v as f32
}

fn raw(s: &DockState) -> RawDockState {
    RawDockState {
        mode: Some(s.mode.as_str().to_owned()),
        minimized: s.minimized,
        w: Some(s.w),
        hb: Some(s.hb),
        fx: Some(s.fx),
        fy: Some(s.fy),
        fw: Some(s.fw),
        fh: Some(s.fh),
        fp: Some(s.fp),
    }
}

impl AskLucid {
    /// The dock placement, once the area has been drawn.
    pub fn dock_state(&self) -> Option<DockState> {
        self.window.state
    }

    /// Whether the dock is open (shown or minimized to its pill), as `dock.isOpen()`.
    pub fn is_dock_open(&self) -> bool {
        self.window.open
    }

    /// The pill shows its unread dot.
    pub fn pill_unread(&self) -> bool {
        self.window.dot
    }

    /// Opens the dock (`AskLucidHandle.open`): clears the unread dot and warms a session. What
    /// the title bar chip, Ctrl/Cmd+Shift+L and any `data-ask-lucid` button call.
    pub fn open_dock(&mut self, ctx: &AreaCtx<'_>) {
        self.window.open = true;
        self.window.dot = false;
        // `open` clears the panel's unread flag too; a dock that opens into its pill stays hidden.
        self.open();
        if self.dock_minimized() {
            self.close();
        }
        warm(ctx);
    }

    /// Closes the dock and its pill.
    pub fn close_dock(&mut self) {
        self.window.open = false;
        self.close();
    }

    /// Toggles the dock (`AskLucidHandle.toggle`): closes it when open, even minimized.
    pub fn toggle_dock(&mut self, ctx: &AreaCtx<'_>) {
        if self.window.open {
            self.close_dock();
        } else {
            self.open_dock(ctx);
        }
    }

    fn dock_minimized(&self) -> bool {
        self.window.state.is_some_and(|s| s.minimized)
    }

    fn minimize_dock(&mut self) {
        let w = &mut self.window;
        let Some(s) = w.state.as_mut().filter(|s| w.open && !s.minimized) else {
            return;
        };
        s.minimized = true;
        w.dirty = true;
        self.close();
    }

    fn restore_dock(&mut self) {
        self.window.open = true;
        if let Some(s) = &mut self.window.state {
            s.minimized = false;
        }
        self.window.dirty = true;
        // quirk: `restore` does not clear the unread dot (only open, toggle and a sent question do), so a
        // dot from before shows again on the next minimize.
        self.open();
    }
}

/// Posts the warm-up; its answer is ignored (best effort, as the bridge's `void`).
fn warm(ctx: &AreaCtx<'_>) {
    ctx.engine()
        .call(EngineCall::post(WARM_PATH, WARM_BODY), Box::new(|_| {}));
}

impl DockWindow {
    fn state_mut(&mut self) -> &mut DockState {
        let vp = self.vp;
        self.state
            .get_or_insert_with(|| normalize_dock_state(&RawDockState::default(), vp))
    }

    fn set_mode(&mut self, mode: DockMode) {
        let s = self.state_mut();
        s.mode = mode;
        s.minimized = false;
        self.dirty = true;
    }

    /// Where a pill `width` wide sits in the viewport.
    fn pill_at(&self, width: f32) -> egui::Vec2 {
        let (w, h) = (pt(self.vp.w), pt(self.vp.h));
        if self.laid == DockMode::Bottom {
            vec2((w - width) / 2.0, h - 14.0 - PILL_H)
        } else {
            vec2(w - 18.0 - width, h - 22.0 - PILL_H)
        }
    }

    /// The free area under the title strip, in viewport coordinates.
    fn free(&self) -> super::dock::Rect {
        let top = f64::from(BAR_H);
        super::dock::Rect {
            x: 0.0,
            y: top,
            w: self.vp.w,
            h: (self.vp.h - top).max(0.0),
        }
    }

    /// Lays the dock out for this frame (`apply`): normalizes the state, places an unplaced float,
    /// and returns the window rect in viewport coordinates.
    fn lay_out(&mut self) -> super::dock::Rect {
        let vp = self.vp;
        let free = self.free();
        let s = self.state_mut();
        *s = normalize_dock_state(&raw(s), vp);
        let mut mode = s.mode;
        if s.mode == DockMode::Floating && !s.fp {
            // ponytail: no composer or right rail here, so `free` is the area under the title strip and
            // the content height the TS measures (`fitHeight`) is 0.
            match place_float(free, vp.h, vp, 0.0, 16.0) {
                Some(f) => (s.fx, s.fy, s.fw, s.fh) = (f.x, f.y, f.w, f.h),
                None => mode = DockMode::Right,
            }
        }
        let s = *s;
        self.laid = mode;
        match mode {
            DockMode::Right => {
                let w = right_width(s.w, vp);
                super::dock::Rect {
                    x: vp.w - w,
                    y: free.y,
                    w,
                    h: free.h,
                }
            }
            DockMode::Bottom => super::dock::Rect {
                x: 0.0,
                y: vp.h - s.hb,
                w: vp.w,
                h: s.hb,
            },
            DockMode::Floating => super::dock::Rect {
                x: s.fx,
                y: s.fy,
                w: s.fw,
                h: s.fh,
            },
        }
    }

    fn screen(&self, r: super::dock::Rect) -> Rect {
        Rect::from_min_size(self.origin + vec2(pt(r.x), pt(r.y)), vec2(pt(r.w), pt(r.h)))
    }

    fn local(&self, p: Pos2) -> (f64, f64) {
        (
            f64::from(p.x - self.origin.x),
            f64::from(p.y - self.origin.y),
        )
    }

    /// Alt+Arrow moves a floating dock, Alt+Shift+Arrow resizes it or a docked one (`nudge`).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors dock.ts nudge(dx, dy, resize)"
    )]
    fn nudge(&mut self, dx: f64, dy: f64, resize: bool) -> bool {
        let (vp, laid) = (self.vp, self.laid);
        let s = self.state_mut();
        match laid {
            DockMode::Floating => {
                let r = super::dock::Rect {
                    x: s.fx,
                    y: s.fy,
                    w: s.fw,
                    h: s.fh,
                };
                let f = if resize {
                    clamp_float(
                        RawRect {
                            x: Some(r.x),
                            y: Some(r.y),
                            w: Some(r.w + dx),
                            h: Some(r.h + dy),
                        },
                        vp,
                    )
                } else {
                    move_float(r, dx, dy, vp)
                };
                (s.fx, s.fy, s.fw, s.fh, s.fp) = (f.x, f.y, f.w, f.h, true);
            }
            DockMode::Right if resize => s.w = clamp_right(Some(s.w - dx), vp),
            DockMode::Bottom if resize => s.hb = clamp_bottom(Some(s.hb - dy), vp),
            _ => return false,
        }
        self.dirty = true;
        true
    }

    /// One pointer event of a drag on the header, an edge or a handle.
    fn on_drag(&mut self, kind: DragKind, resp: &Response, rect: super::dock::Rect) {
        let Some(p) = resp.interact_pointer_pos() else {
            return;
        };
        // Only the primary button moves or resizes (`dragged_by`); a right drag does nothing.
        if resp.drag_started_by(PointerButton::Primary) {
            let s = *self.state_mut();
            // egui starts a drag only past its threshold; measure from where the button went down.
            let start = resp.ctx.input(|i| i.pointer.press_origin()).unwrap_or(p);
            self.drag = Some(Drag {
                kind,
                start,
                rect,
                w: s.w,
                hb: s.hb,
                zone: None,
            });
        }
        let Some(mut d) = self.drag else { return };
        if resp.drag_stopped_by(PointerButton::Primary) {
            self.drag = None;
            match (d.kind, d.zone) {
                (DragKind::Move, Some(SnapEdge::Right)) => self.set_mode(DockMode::Right),
                (DragKind::Move, Some(SnapEdge::Bottom)) => self.set_mode(DockMode::Bottom),
                (DragKind::Pull, _) => {}
                _ => self.dirty = true,
            }
            return;
        }
        if !resp.dragged_by(PointerButton::Primary) {
            return;
        }
        let vp = self.vp;
        let (px, py) = self.local(p);
        let (dx, dy) = (f64::from(p.x - d.start.x), f64::from(p.y - d.start.y));
        let laid = self.laid;
        let s = self.state_mut();
        match d.kind {
            DragKind::Pull => {
                if (p - d.start).length() < PULL {
                    return;
                }
                // Undock under the pointer, keeping the grab point inside the header.
                let fw = clamp_float(
                    RawRect {
                        w: Some(s.fw),
                        h: Some(s.fh),
                        x: Some(0.0),
                        y: Some(0.0),
                    },
                    vp,
                );
                let gx = (px - d.rect.x).max(24.0).min(24f64.max(fw.w - 120.0));
                let f = clamp_float(
                    RawRect {
                        x: Some(px - gx),
                        y: Some(py - 18.0),
                        w: Some(fw.w),
                        h: Some(fw.h),
                    },
                    vp,
                );
                (s.mode, s.fp, s.fx, s.fy) = (DockMode::Floating, true, f.x, f.y);
                d = Drag {
                    kind: DragKind::Move,
                    start: p,
                    rect: f,
                    ..d
                };
            }
            DragKind::Move => {
                let f = move_float(d.rect, dx, dy, vp);
                (s.fp, s.fx, s.fy) = (true, f.x, f.y);
                d.zone = snap_zone(px, py, vp, DOCK_LIMITS.snap);
            }
            DragKind::Edge => match laid {
                DockMode::Right => s.w = clamp_right(Some(d.w - dx), vp),
                DockMode::Bottom => s.hb = clamp_bottom(Some(d.hb - dy), vp),
                DockMode::Floating => {}
            },
            DragKind::Handle(dir) => {
                let f = resize_float(d.rect, dir, dx, dy, vp);
                (s.fx, s.fy, s.fw, s.fh, s.fp) = (f.x, f.y, f.w, f.h, true);
            }
        }
        self.drag = Some(d);
    }
}

/// Draws the Ask Lucid area: the title strip with its chip, and the dock window or pill over the
/// rest. This is the area's `ui`.
pub(super) fn show(p: &mut AskLucid, ui: &mut Ui, ctx: &AreaCtx<'_>) {
    let full = ui.max_rect();
    let w = &mut p.window;
    w.origin = full.min;
    w.vp = Viewport {
        w: f64::from(full.width()),
        h: f64::from(full.height()),
    };
    let first = w.state.is_none();
    if first {
        let stored = ctx.prefs().get(STORAGE_KEY);
        w.state = Some(parse_dock_state(stored.as_deref(), w.vp));
    }
    if first {
        // Showing the area is opening Ask Lucid.
        p.open_dock(ctx);
    }

    // Ctrl/Cmd+Shift+L toggles the dock (app.ts keydown, capture phase).
    let toggle = ui.input_mut(|i| {
        !i.modifiers.alt && i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::L)
    });
    // The title bar chip `#tbAskLucid`, here at the right of the area's title strip.
    let bar = Rect::from_min_size(full.min, vec2(full.width(), BAR_H));
    let chip = ui
        .scope_builder(
            UiBuilder::new()
                .max_rect(bar.shrink2(vec2(8.0, 6.0)))
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                tooltip(
                    button(ui, "Ask Lucid"),
                    "Ask Lucid|A side conversation that does not interrupt your session. Lucid can see your fleet agents, the Fleet Orbit and the knowledge graph.",
                )
                .clicked()
            },
        )
        .inner;
    if toggle || chip {
        p.toggle_dock(ctx);
    }
    // The area is the viewport: it fills its rect even with only the pill on it.
    ui.expand_to_include_rect(full);
    draw(p, ui, ctx);
}

/// Where the dock lies over the app's window, whose part under the title bar is `window`: the
/// panel with the half of its handles that sticks out, or the pill. Showing it is opening it.
pub(super) fn float_rect(p: &mut AskLucid, window: Rect, ctx: &AreaCtx<'_>) -> Rect {
    let w = &mut p.window;
    w.origin = window.min - vec2(0.0, BAR_H);
    w.vp = Viewport {
        w: f64::from(window.width()),
        h: f64::from(window.height() + BAR_H),
    };
    if w.state.is_none() {
        let stored = ctx.prefs().get(STORAGE_KEY);
        w.state = Some(parse_dock_state(stored.as_deref(), w.vp));
    }
    if !w.open {
        p.open_dock(ctx);
    }
    let w = &mut p.window;
    let shown = w.lay_out();
    if p.dock_minimized() {
        let size = vec2(PILL_ROOM, PILL_H);
        return Rect::from_min_size(p.window.origin + p.window.pill_at(size.x), size);
    }
    p.window.screen(shown).expand(EDGE / 2.0)
}

/// Draws the dock or its pill where [`float_rect`] put it. True once it is closed.
pub(super) fn float(p: &mut AskLucid, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
    p.window.floated = Some(ui.ctx().cumulative_pass_nr());
    ui.expand_to_include_rect(ui.max_rect());
    draw(p, ui, ctx);
    !p.window.open
}

/// The window stopped drawing the dock without closing it (its title bar button, the shortcut):
/// an answer that lands from here on is unread.
pub(super) fn drop_float(p: &mut AskLucid, pass: u64) {
    if p.window.floated.is_some_and(|at| pass > at + 2) {
        p.window.floated = None;
        p.close_dock();
    }
}

/// How wide the right dock is shown: never so wide that the chat beside it has no room for its
/// message box.
fn right_width(stored: f64, vp: Viewport) -> f64 {
    clamp_right(Some(stored), vp).min((vp.w - BESIDE_RIGHT).max(DOCK_LIMITS.right_min))
}

/// The dock or its pill, and what goes on behind them.
fn draw(p: &mut AskLucid, ui: &mut Ui, ctx: &AreaCtx<'_>) {
    let now = ui.input(|i| i.time);
    let pal = ctx.palette();
    let color = |t: &str, fallback: Color32| pal.color(t).unwrap_or(fallback);
    p.poll(now);
    let working = p.is_working();
    let w = &mut p.window;
    if working && !w.was_working {
        w.dot = false; // a sent question clears it (`dock.setUnread(false)` in `send`)
    }
    w.was_working = working;
    p.window.dot |= p.is_unread();

    let shown = p.window.open && !p.dock_minimized();
    if shown {
        // Fitted to the viewport only while shown, as `dock.ts` does: a closed dock keeps its
        // placement through window resizes.
        let rect = p.window.lay_out();
        window_ui(p, ui, ctx, rect, &color);
    } else if p.window.open {
        pill_ui(p, ui, now, &color);
    }
    // Hidden: confirmed actions and attachment replies still land.
    let busy = !shown && p.poll_hidden(ctx);
    if !shown && (working || busy) {
        // Hidden while a question is out: keep polling so the pill turns unread when it lands.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
    // Not while a drag is under way: the store is a file, so it is written once, on release.
    if p.window.drag.is_none()
        && std::mem::take(&mut p.window.dirty)
        && let Some(s) = p.window.state
        && let Err(e) = ctx.prefs().set(STORAGE_KEY, &serialize_dock_state(&s))
        && e != PrefsWriteError::NoStore
    {
        ctx.toast(ToastOpts::new("Ask Lucid", e.to_string()).tone(ToastTone::Warn));
    }
    p.recs_mut().flush(ui);
}

/// The shown dock: frame, panel, handles, keys and the snap preview.
fn window_ui(
    p: &mut AskLucid,
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    r: super::dock::Rect,
    color: &dyn Fn(&str, Color32) -> Color32,
) {
    let rect = p.window.screen(r);
    let laid = p.window.laid;

    // Esc and Alt+Arrow with focus inside the dock, its edge handle included (`root` keydown).
    let focus_rect = rect.expand(EDGE);
    let focused_in = |ui: &Ui| {
        ui.memory(egui::Memory::focused)
            .and_then(|id| ui.ctx().read_response(id))
            .is_some_and(|f| focus_rect.contains_rect(f.rect))
    };
    // egui drops focus on Esc before this runs, so the focus remembered from last frame counts.
    // An open menu takes it first.
    if p.window.focus_in
        && !egui::Popup::is_any_open(ui.ctx())
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        p.window.focus_in = false;
        p.close_dock();
        return;
    }
    if focused_in(ui) {
        let step = DOCK_LIMITS.step;
        for (key, dx, dy) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            let resize = ui.input_mut(|i| {
                !i.modifiers.command && i.consume_key(Modifiers::ALT | Modifiers::SHIFT, key)
            });
            let moved = !resize
                && ui.input_mut(|i| !i.modifiers.command && i.consume_key(Modifiers::ALT, key));
            if resize || moved {
                p.window.nudge(dx * step, dy * step, resize);
            }
        }
    }

    let frame = Frame::new()
        .fill(color("bg-1", ui.visuals().panel_fill))
        .stroke(Stroke::new(
            1.0,
            color("line", ui.visuals().window_stroke.color),
        ))
        .corner_radius(if laid == DockMode::Floating { 12 } else { 0 })
        .inner_margin(Margin::symmetric(14, 8));
    p.window.active = true;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .id_salt("ask-lucid-dock")
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            frame.show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                p.show(ui, ctx);
            });
        },
    );
    p.set_screen_own(rect);
    p.window.active = false;
    if p.take_close_request() {
        p.close_dock();
    }
    handles_ui(p, ui, rect, r, color);
    snap_ui(p, ui, color);
    p.window.focus_in = focused_in(ui);
}

/// Resize: the docked edge handle (a keyboard-reachable separator) or the eight floating handles.
fn handles_ui(
    p: &mut AskLucid,
    ui: &mut Ui,
    rect: Rect,
    r: super::dock::Rect,
    color: &dyn Fn(&str, Color32) -> Color32,
) {
    let laid = p.window.laid;
    let id = ui.scope_id().with("ask-lucid-dock");
    match laid {
        DockMode::Right | DockMode::Bottom => {
            let edge = if laid == DockMode::Right {
                Rect::from_min_size(rect.min - vec2(EDGE / 2.0, 0.0), vec2(EDGE, rect.height()))
            } else {
                Rect::from_min_size(rect.min - vec2(0.0, EDGE / 2.0), vec2(rect.width(), EDGE))
            };
            let resp = ui.interact(edge, id.with("edge"), Sense::click_and_drag());
            ui.ctx().accesskit_node_builder(resp.id, |n| {
                n.set_role(egui::accesskit::Role::Splitter);
                n.set_label("Resize Ask Lucid");
            });
            let cursor = if laid == DockMode::Right {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::ResizeVertical
            };
            let resp = resp.on_hover_cursor(cursor);
            if resp.hovered() || resp.dragged() || resp.has_focus() {
                ui.painter().rect_filled(
                    edge.shrink2(vec2(1.0, 1.0)),
                    2.0,
                    color("accent", ui.visuals().selection.bg_fill),
                );
            }
            p.window.on_drag(DragKind::Edge, &resp, r);
            if resp.has_focus() {
                // Arrows resize, Shift triples the step (`edge` keydown).
                for (key, dx, dy) in [
                    (Key::ArrowLeft, -1.0, 0.0),
                    (Key::ArrowRight, 1.0, 0.0),
                    (Key::ArrowUp, 0.0, -1.0),
                    (Key::ArrowDown, 0.0, 1.0),
                ] {
                    let (plain, big) = ui.input_mut(|i| {
                        if i.modifiers.alt || i.modifiers.command {
                            return (false, false);
                        }
                        let big = i.consume_key(Modifiers::SHIFT, key);
                        (!big && i.consume_key(Modifiers::NONE, key), big)
                    });
                    if plain || big {
                        let step = DOCK_LIMITS.step * if big { 3.0 } else { 1.0 };
                        p.window.nudge(dx * step, dy * step, true);
                    }
                }
            }
        }
        DockMode::Floating => {
            for dir in HANDLES {
                let h = handle_rect(rect, dir);
                let resp = ui
                    .interact(h, id.with(dir), Sense::drag())
                    .on_hover_cursor(handle_cursor(dir));
                p.window.on_drag(DragKind::Handle(dir), &resp, r);
            }
        }
    }
}

/// The snap preview while a floating drag is within 48 px of the right or bottom edge.
fn snap_ui(p: &AskLucid, ui: &Ui, color: &dyn Fn(&str, Color32) -> Color32) {
    if let Some(Drag {
        zone: Some(zone), ..
    }) = p.window.drag
    {
        let vp = p.window.vp;
        let s = p
            .window
            .state
            .unwrap_or_else(|| normalize_dock_state(&RawDockState::default(), vp));
        let z = match zone {
            SnapEdge::Right => {
                let w = right_width(s.w, vp);
                super::dock::Rect {
                    x: vp.w - w,
                    y: f64::from(BAR_H),
                    w,
                    h: vp.h - f64::from(BAR_H),
                }
            }
            SnapEdge::Bottom => {
                let h = clamp_bottom(Some(s.hb), vp);
                super::dock::Rect {
                    x: 0.0,
                    y: vp.h - h,
                    w: vp.w,
                    h,
                }
            }
        };
        let accent = color("accent", ui.visuals().selection.bg_fill);
        ui.painter().rect(
            p.window.screen(z).shrink(4.0),
            10.0,
            accent.gamma_multiply(0.18),
            Stroke::new(2.0, accent),
            StrokeKind::Inside,
        );
    }
}

fn handle_rect(r: Rect, dir: &str) -> Rect {
    let t = 8.0;
    let x = if dir.contains('w') {
        r.left()..=r.left() + t
    } else if dir.contains('e') {
        r.right() - t..=r.right()
    } else {
        r.left() + t..=r.right() - t
    };
    let y = if dir.contains('n') {
        r.top()..=r.top() + t
    } else if dir.contains('s') {
        r.bottom() - t..=r.bottom()
    } else {
        r.top() + t..=r.bottom() - t
    };
    Rect::from_x_y_ranges(x, y)
}

fn handle_cursor(dir: &str) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    match dir {
        "n" | "s" => C::ResizeVertical,
        "e" | "w" => C::ResizeHorizontal,
        "ne" | "sw" => C::ResizeNeSw,
        _ => C::ResizeNwSe,
    }
}

/// The minimized pill: "Ask Lucid", the unread dot, and a breathing border while working.
fn pill_ui(p: &mut AskLucid, ui: &mut Ui, now: f64, color: &dyn Fn(&str, Color32) -> Color32) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text = ui.painter().layout_no_wrap(
        "Ask Lucid".to_owned(),
        font,
        color("txt", ui.visuals().text_color()),
    );
    let size = vec2(text.size().x + 26.0, PILL_H);
    let rect = Rect::from_min_size(p.window.origin + p.window.pill_at(size.x), size);
    let resp = ui.interact(rect, ui.scope_id().with("ask-lucid-pill"), Sense::click());
    let working = p.is_working();
    let dot = p.window.dot;
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, PILL_NAME));
    ui.ctx().accesskit_node_builder(resp.id, |n| {
        let state = match (working, dot) {
            (true, true) => "Working, unread answer",
            (true, false) => "Working",
            (false, true) => "Unread answer",
            (false, false) => "",
        };
        if !state.is_empty() {
            n.set_description(state);
        }
    });
    let accent = color("accent", ui.visuals().selection.bg_fill);
    let breath = if working {
        let t = (now % 1.6) / 1.6;
        0.3 + 0.35 * pt((t * std::f64::consts::TAU).sin().abs())
    } else {
        0.5
    };
    let stroke = if resp.hovered() {
        color("accent-2", accent)
    } else {
        accent.gamma_multiply(breath)
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(19),
        color("bg-2", ui.visuals().faint_bg_color),
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let tc = color("txt", ui.visuals().text_color());
    painter.galley(rect.center() - text.size() / 2.0, text, tc);
    if dot {
        let pulse = 4.0
            + pt(f64::midpoint(
                (now * std::f64::consts::TAU / 1.6).cos(),
                1.0,
            ));
        painter.circle_filled(
            rect.right_top() + vec2(-3.0, 3.0),
            pulse,
            color("hero", accent),
        );
    }
    if resp.clicked() {
        p.restore_dock();
    }
    if working || dot {
        ui.ctx().request_repaint_after(FRAME);
    }
}

/// What a header tool button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Mode(DockMode),
    Minimize,
    Close,
}

impl Tool {
    fn label(self) -> &'static str {
        match self {
            Self::Mode(DockMode::Right) => "Dock right",
            Self::Mode(DockMode::Bottom) => "Dock bottom",
            Self::Mode(DockMode::Floating) => "Float",
            Self::Minimize => "Minimize",
            Self::Close => "Close Ask Lucid",
        }
    }

    /// The glyph's strokes on a 24 px grid (`MODE_BTNS` paths and the minimize and close paths).
    fn lines(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            Self::Mode(DockMode::Right) => &[
                &[
                    (4.5, 5.5),
                    (19.5, 5.5),
                    (19.5, 18.5),
                    (4.5, 18.5),
                    (4.5, 5.5),
                ],
                &[(14.0, 5.5), (14.0, 18.5)],
            ],
            Self::Mode(DockMode::Bottom) => &[
                &[
                    (4.5, 5.5),
                    (19.5, 5.5),
                    (19.5, 18.5),
                    (4.5, 18.5),
                    (4.5, 5.5),
                ],
                &[(4.5, 13.5), (19.5, 13.5)],
            ],
            Self::Mode(DockMode::Floating) => &[
                &[
                    (8.5, 8.5),
                    (19.5, 8.5),
                    (19.5, 18.5),
                    (8.5, 18.5),
                    (8.5, 8.5),
                ],
                &[(5.0, 15.5), (5.0, 5.0), (15.5, 5.0)],
            ],
            Self::Minimize => &[&[(6.0, 17.5), (18.0, 17.5)]],
            Self::Close => &[&[(7.0, 7.0), (17.0, 17.0)], &[(17.0, 7.0), (7.0, 17.0)]],
        }
    }
}

/// An icon-only header tool with its accessible name and tip.
fn tool(ui: &mut Ui, t: Tool, pressed: Option<bool>) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(TOOL, TOOL), Sense::click());
    let label = t.label();
    resp.widget_info(|| match pressed {
        Some(on) => WidgetInfo::selected(egui::Role::Button, true, on, label),
        None => WidgetInfo::labeled(egui::Role::Button, true, label),
    });
    let v = ui.style().interact_selectable(&resp, pressed == Some(true));
    if resp.hovered() || pressed == Some(true) || resp.has_focus() {
        ui.painter()
            .rect(rect, 6.0, v.weak_bg_fill, v.bg_stroke, StrokeKind::Inside);
    }
    let s = 16.0 / 24.0;
    let o = rect.center() - vec2(8.0, 8.0);
    for line in t.lines() {
        let pts: Vec<Pos2> = line.iter().map(|&(x, y)| o + vec2(x * s, y * s)).collect();
        ui.painter()
            .add(egui::Shape::line(pts, Stroke::new(1.4, v.fg_stroke.color)));
    }
    tooltip(resp, label).clicked()
}

/// The panel header: in the dock, the figure left of `content` (title and status line), the tools
/// at the right, and the header as the drag handle; outside it, `content` alone.
pub(super) fn head(
    p: &mut AskLucid,
    ui: &mut Ui,
    now: f64,
    figure: (Figure, f32),
    content: impl FnOnce(&mut Ui),
) {
    if !p.window.active {
        content(ui);
        return;
    }
    let laid = p.window.laid;
    let mode = p.window.state.map_or(DockMode::Right, |s| s.mode);
    let top = ui.max_rect().min;
    let h = if p.window.head_h > 0.0 {
        p.window.head_h
    } else {
        44.0
    };
    let area = Rect::from_min_size(top, vec2(ui.max_rect().width(), h));
    // Registered first, so the tools drawn after it take their own clicks.
    let drag = ui.interact(area, ui.scope_id().with(HEAD_ID), Sense::click_and_drag());
    drag.widget_info(|| WidgetInfo::labeled(egui::Role::Group, true, "Move Ask Lucid"));
    let mut hit = None;
    let tools = |ui: &mut Ui, hit: &mut Option<Tool>| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for t in [
            Tool::Close,
            Tool::Minimize,
            Tool::Mode(DockMode::Floating),
            Tool::Mode(DockMode::Bottom),
            Tool::Mode(DockMode::Right),
        ] {
            let pressed = match t {
                Tool::Mode(m) => Some(m == mode),
                _ => None,
            };
            if tool(ui, t, pressed) {
                *hit = Some(t);
            }
        }
    };
    let title = |ui: &mut Ui| {
        figure_ui(ui, figure.0, figure.1, now);
        ui.vertical(content);
    };
    let resp = if ui.available_width() < TWO_ROWS {
        ui.vertical(|ui| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), TOOL),
                Layout::right_to_left(Align::Center),
                |ui| tools(ui, &mut hit),
            );
            ui.horizontal(title);
        })
    } else {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                tools(ui, &mut hit);
                ui.add_space(4.0);
                ui.with_layout(Layout::left_to_right(Align::Center), title);
            });
        })
    };
    p.window.head_h = resp.response.rect.height();
    if drag.double_clicked() {
        p.window.set_mode(if mode == DockMode::Floating {
            DockMode::Right
        } else {
            DockMode::Floating
        });
    }
    let kind = if laid == DockMode::Floating {
        DragKind::Move
    } else {
        DragKind::Pull
    };
    let r = p.window.lay_out();
    let kind = p.window.drag.map_or(kind, |d| d.kind);
    p.window.on_drag(kind, &drag, r);
    if drag.dragged_by(PointerButton::Primary) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    match hit {
        Some(Tool::Mode(m)) => p.window.set_mode(m),
        Some(Tool::Minimize) => p.minimize_dock(),
        Some(Tool::Close) => {
            p.close_dock();
        }
        None => {}
    }
}

/// How much of a flash that began at `since` is over, 0 to 1.
pub(super) fn flash_share(since: f64, now: f64) -> f32 {
    turn((now - since).clamp(0.0, FLASH_S - 0.001), FLASH_S)
}

/// The header figure (ASK-013, `.al-fig`): the mini Lucid, typing while a question is out, with a glow that
/// swells green for an answer and red for a failure. `share` is how much of that flash is over, 0 to 1.
fn figure_ui(ui: &mut Ui, figure: Figure, share: f32, now: f64) {
    let (rect, resp) = ui.allocate_exact_size(vec2(FIGURE, FIGURE), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(egui::Role::Image, true, figure.label()));
    let still = reduced_motion(ui.ctx());
    let pal = theme_palette(Theme::Lucid);
    let red = ui.visuals().error_fg_color;
    // `alFigOk`, `alFigErr`: up to a quarter of the way, then back.
    let swell = if still {
        1.0
    } else {
        frames(share, EASE_IN_OUT, &[(0.0, 0.0), (0.25, 1.0), (1.0, 0.0)])
    };
    let (color, blur, opacity) = match figure {
        Figure::Done => (pal.g, 12.0 + 16.0 * swell, 0.35 + 0.65 * swell),
        Figure::Error => (
            mix(red, swell, pal.g),
            12.0 + 8.0 * swell,
            0.35 + 0.65 * swell,
        ),
        Figure::Idle | Figure::Working => (pal.g, 12.0, 0.35),
    };
    let halo = [BoxShadow {
        offset: egui::Vec2::ZERO,
        blur,
        spread: -6.0,
        color: alpha(color, opacity),
        inset: false,
    }];
    box_shadows(ui.painter(), rect.shrink(5.0), FIGURE / 2.0, halo.iter());
    let doing = if figure == Figure::Working {
        Doing::Work
    } else {
        Doing::Idle
    };
    Lucid {
        id: egui::Id::unique("ask-lucid-figure"),
        suit: &pal.suit(),
        doing,
        t: now,
        still,
    }
    .alone(ui.painter(), rect);
    // Only a drawn figure asks for frames, and only while it moves.
    if matches!(figure, Figure::Done | Figure::Error) {
        ui.ctx().request_repaint_after(FRAME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flash_reverts_to_idle_after_1_6_s() {
        assert_eq!(Figure::Done.flash(10.0, 11.5), Figure::Done);
        assert_eq!(Figure::Done.flash(10.0, 11.7), Figure::Idle);
        assert_eq!(Figure::Error.flash(10.0, 11.0), Figure::Error);
        assert_eq!(Figure::Working.flash(0.0, 99.0), Figure::Working);
    }

    #[test]
    fn alt_shift_left_widens_a_right_dock() {
        let mut w = DockWindow {
            vp: Viewport {
                w: 1200.0,
                h: 800.0,
            },
            ..DockWindow::default()
        };
        w.lay_out();
        assert!(w.nudge(-16.0, 0.0, true), "a docked dock resizes");
        assert!((w.state_mut().w - 436.0).abs() < 1e-9, "16 px wider");
        assert!(!w.nudge(-16.0, 0.0, false), "a docked dock does not move");
    }
}
