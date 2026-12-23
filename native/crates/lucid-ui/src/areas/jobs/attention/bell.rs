// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Needs you" bell and its dropdown (`initAttentionBell`, `#tbAttn` in `app.ts`).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Button, Color32, FontId, Id, Key, Layout, Modifiers, Rect, Role, Sense, Stroke,
    TextFormat, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::widgets::{Popover, ToastOpts, ToastTone, tooltip};
use serde_json::{Value as Json, json};

use super::{
    BELL_TIP, EMPTY_TEXT, Item, POLL_SECS, bell_label, count_text, head_text, items_of, row_meta,
    row_tip,
};
use crate::areas::{AreaCtx, AreaId, EngineCall};

/// The dropdown's width (`.cfg-sec` in the popover).
const MENU_W: f32 = 300.0;
/// An item row's height.
const ROW_H: f32 = 30.0;
/// Room the painted bell takes in the chip.
const BELL_W: f32 = 16.0;

/// What an engine reply lands as.
#[derive(Debug)]
enum Ev {
    /// A `/api/attention` reply: the items, or `None` when it could not be read (the bell keeps
    /// its list and says so).
    Items(Option<Vec<Item>>),
    /// The engine was not reached; the offline banner reports that.
    Unreached,
    /// An ack landed.
    Acked(After),
    /// The engine refused to attach the composer to the lane: its reason.
    PromoteRefused(String),
}

/// Shown while the last reply held no readable list.
const UNREADABLE_TEXT: &str = "The list could not be read.";

/// The title-bar "Needs you" bell (P-ATTN.1, ADR-0781).
///
/// Mount: the shell's title bar draws one instance each frame with [`AttentionBell::ui`], right
/// of the other title-bar chips (`#tbAttn` sits before the Skills chip in `app.ts`). The bell
/// draws nothing while no item is open, its dropdown is closed and it does not hold focus, so the
/// title bar can always call it. The chat area tells it which lane the composer is attached to
/// with [`AttentionBell::set_viewing_lane`].
#[derive(Debug, Default)]
pub struct AttentionBell {
    /// Pinned clock in ms; `None` reads the wall clock.
    clock: Option<f64>,
    /// The open items, newest first.
    items: Vec<Item>,
    /// The dropdown is open.
    open: bool,
    /// A list request is in flight (`loading`).
    loading: bool,
    /// egui time of the last poll.
    last_poll: Option<f64>,
    /// Window focus seen last frame (`None` before the first frame).
    was_focused: Option<bool>,
    /// The lane the composer is attached to (`viewingLane`).
    viewing: Option<String>,
    /// Focus to move next frame.
    focus_next: Option<Focus>,
    /// The bell button's id, from the last frame it was drawn.
    bell_id: Option<Id>,
    /// The last reply held no readable list.
    unreadable: bool,
    /// Clear all's id, from the last frame it was drawn: arrows there return to the rows.
    clear_id: Option<Id>,
    /// Replies landed by engine callbacks, drained each frame.
    inbox: Arc<Mutex<Vec<Ev>>>,
}

/// What follows an ack.
#[derive(Clone, Copy, Debug)]
enum After {
    /// Ask for the list again (`ack().then(refresh)`).
    Refresh,
    /// Nothing (the auto-end of the viewed lane).
    Nothing,
}

/// Where focus goes next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    /// The bell (Esc, or a close while focus was inside the dropdown).
    Bell,
    /// The first row, else the dropdown itself (on open).
    FirstRow,
    /// The dropdown itself (after Clear all).
    Menu,
}

/// What the user chose in the dropdown this frame.
enum Pick {
    Open(String),
    ClearAll,
}

impl AttentionBell {
    /// A bell on the wall clock.
    pub fn new() -> Self {
        Self::default()
    }

    /// A bell whose clock is pinned to `now_ms` (tests, snapshots).
    pub fn with_clock(now_ms: f64) -> Self {
        Self {
            clock: Some(now_ms),
            ..Self::default()
        }
    }

    /// The lane the main composer is attached to, `None` for Main. Its open item ends on the next
    /// poll while the window has focus: it is not news there.
    pub fn set_viewing_lane(&mut self, lane_id: Option<String>) {
        self.viewing = lane_id;
    }

    /// The open items as last read from the engine.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    fn now(&self) -> f64 {
        self.clock.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
        })
    }

    fn push(inbox: &Arc<Mutex<Vec<Ev>>>, ev: Ev) {
        inbox
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ev);
    }

    /// Asks the engine for the open items (`refresh`), unless a request is in flight.
    fn refresh(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let inbox = Arc::clone(&self.inbox);
        let repaint = ui.ctx().clone();
        ctx.engine().call(
            EngineCall::get("/api/attention?names=app"),
            Box::new(move |r| {
                let ev = r.map_or(Ev::Unreached, |b| Ev::Items(items_of(&b)));
                Self::push(&inbox, ev);
                repaint.request_repaint();
            }),
        );
    }

    /// Ends one lane's item, or every item (`ack`).
    fn ack(&self, ui: &Ui, ctx: &AreaCtx<'_>, lane: Option<&str>, then: After) {
        let body = match lane {
            Some(id) => json!({ "laneId": id }),
            None => json!({ "all": true }),
        };
        let inbox = Arc::clone(&self.inbox);
        let repaint = ui.ctx().clone();
        ctx.engine().call(
            EngineCall::post("/api/attention/ack", body.to_string()),
            Box::new(move |_| {
                // The next poll shows what the engine still holds, whatever this answered.
                Self::push(&inbox, Ev::Acked(then));
                repaint.request_repaint();
            }),
        );
    }

    /// Closes the menu, opens the agent like a card click (`promoteLane`) and ends its item.
    fn open_item(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, lane: &str) {
        self.open = false;
        self.items.retain(|i| i.lane_id != lane);
        let inbox = Arc::clone(&self.inbox);
        let repaint = ui.ctx().clone();
        ctx.engine().call(
            EngineCall::post("/api/fleet/promote", json!({ "laneId": lane }).to_string()),
            Box::new(move |r| {
                if let Some(why) = promote_refusal(r.ok().as_deref()) {
                    Self::push(&inbox, Ev::PromoteRefused(why));
                    repaint.request_repaint();
                }
            }),
        );
        ctx.open(AreaId::Fleet);
        self.ack(ui, ctx, Some(lane), After::Refresh);
    }

    /// Lands engine replies; reads window focus from `was_focused`, already this frame's.
    fn drain(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let focused = self.was_focused != Some(false);
        let evs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for ev in evs {
            match ev {
                Ev::Unreached => self.loading = false,
                Ev::Items(next) => {
                    self.loading = false;
                    self.unreadable = next.is_none();
                    let Some(next) = next else { continue };
                    self.items = next;
                    if let Some(lane) = self.viewing.clone()
                        && focused
                        && self.items.iter().any(|i| i.lane_id == lane)
                    {
                        self.items.retain(|i| i.lane_id != lane);
                        self.ack(ui, ctx, Some(&lane), After::Nothing);
                    }
                }
                Ev::Acked(After::Refresh) => self.refresh(ui, ctx),
                Ev::Acked(After::Nothing) => {}
                Ev::PromoteRefused(why) => ctx.toast(
                    ToastOpts::new("Can't attach to this agent", why)
                        .tone(ToastTone::Warn)
                        .timeout(8000.0),
                ),
            }
        }
    }

    /// Draws the bell (and its dropdown while open), polls every [`POLL_SECS`] and on window
    /// focus. Draws nothing while hidden.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let focused = ui.input(|i| i.viewport().focused).unwrap_or(true);
        let came_back = focused && self.was_focused == Some(false);
        self.was_focused = Some(focused);
        self.drain(ui, ctx);
        let t = ui.input(|i| i.time);
        if came_back || self.last_poll.is_none_or(|l| t - l >= POLL_SECS) {
            self.last_poll = Some(t);
            self.refresh(ui, ctx);
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(POLL_SECS));

        let n = self.items.len();
        let bell_focused = self
            .bell_id
            .is_some_and(|id| ui.memory(|m| m.has_focus(id)));
        if n == 0
            && !self.unreadable
            && !self.open
            && !bell_focused
            && self.focus_next != Some(Focus::Bell)
        {
            self.bell_id = None;
            return;
        }
        let resp = self.bell_button(ui, ctx, n);
        if self.focus_next == Some(Focus::Bell) {
            resp.request_focus();
            self.focus_next = None;
        }
        if resp.clicked() {
            if self.open {
                // `menu.close()` from the bell: focus stays on (returns to) the bell.
                self.open = false;
                self.focus_next = Some(Focus::Bell);
            } else {
                self.open = true;
                self.focus_next = Some(Focus::FirstRow);
                self.refresh(ui, ctx);
            }
        }
        if !self.open {
            return;
        }
        let mut open = true;
        let now = self.now();
        let mut inside = Vec::new();
        let pick = Popover::new("attn-pop")
            .show(ui.ctx(), resp.rect, &mut open, |ui| {
                self.menu(ui, ctx, now, &mut inside)
            })
            .flatten();
        if !open {
            // S11: Esc, or a close while focus was inside, puts focus back on the bell.
            let f = ui.memory(egui::Memory::focused);
            if f.is_none_or(|f| inside.contains(&f)) {
                self.focus_next = Some(Focus::Bell);
                ui.ctx().request_repaint();
            }
            self.open = false;
        }
        match pick {
            Some(Pick::Open(lane)) => {
                // The row had focus, so closing puts it back on the bell (S11).
                self.focus_next = Some(Focus::Bell);
                ui.ctx().request_repaint();
                self.open_item(ui, ctx, &lane);
            }
            Some(Pick::ClearAll) => {
                self.items.clear();
                self.focus_next = Some(Focus::Menu);
                self.ack(ui, ctx, None, After::Refresh);
            }
            None => {}
        }
    }

    /// The bell chip: glyph, count badge, amber ring while something is open.
    fn bell_button(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, n: usize) -> egui::Response {
        let pal = ctx.palette();
        let amber = pal
            .color("amber")
            .unwrap_or(Color32::from_rgb(0xf5, 0xa5, 0x24));
        let font = FontId::proportional(12.0);
        let mut job = LayoutJob::default();
        let ink = if n > 0 {
            amber
        } else {
            ui.visuals().weak_text_color()
        };
        if n == 0 && self.unreadable {
            job.append("!", BELL_W, TextFormat::simple(font, amber));
        } else if n > 0 {
            // `.attn-count`: an amber pill after the bell, room for the bell kept as leading space.
            let on = pal.color("on-amber").unwrap_or(Color32::BLACK);
            let fmt = TextFormat {
                background: amber,
                ..TextFormat::simple(font, on)
            };
            job.append(&format!(" {} ", count_text(n)), BELL_W, fmt);
        }
        let mut b = Button::new(job).min_size(vec2(28.0, 28.0));
        if n > 0 {
            b = b.stroke(Stroke::new(1.0, amber.gamma_multiply(0.55)));
        }
        let resp = ui.add(b);
        let c = if n > 0 || self.unreadable {
            egui::pos2(resp.rect.left() + 4.0 + BELL_W / 2.0, resp.rect.center().y)
        } else {
            resp.rect.center()
        };
        paint_bell(ui.painter(), c, ink);
        let label = if self.unreadable {
            "Needs you: the list could not be read".to_owned()
        } else {
            bell_label(n)
        };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        let open = self.open;
        ui.ctx().accesskit_node_builder(resp.id, |node| {
            node.set_label(label.as_str());
            node.set_expanded(open);
            node.set_has_popup(egui::accesskit::HasPopup::Menu);
        });
        self.bell_id = Some(resp.id);
        tooltip(resp, BELL_TIP)
    }

    /// The dropdown body (`menuBody`); `inside` collects the ids that count as focus inside it.
    fn menu(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        now: f64,
        inside: &mut Vec<Id>,
    ) -> Option<Pick> {
        ui.set_width(MENU_W);
        let n = self.items.len();
        let head = ui.horizontal(|ui| {
            ui.strong("Needs you");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.weak(head_text(n))
            });
        });
        // The dropdown itself is focusable (`tabindex="-1"`), named like the TS `aria-label`.
        let menu_id = ui.make_persistent_id("attn-menu");
        let menu = ui.interact(
            head.response.rect,
            menu_id,
            Sense::focusable_noninteractive(),
        );
        ui.ctx().accesskit_node_builder(menu_id, |node| {
            node.set_role(Role::Menu);
            node.set_label("Needs you");
        });
        inside.push(menu_id);
        ui.add_space(8.0);
        if self.unreadable {
            ui.weak(UNREADABLE_TEXT);
        }
        if n == 0 {
            ui.add_space(4.0);
            if !self.unreadable {
                ui.weak(EMPTY_TEXT);
            }
            ui.add_space(4.0);
            // Only Clear all focuses the dropdown; opening an empty one leaves focus on the bell.
            if self.focus_next.take() == Some(Focus::Menu) {
                menu.request_focus();
            }
            return None;
        }
        let mut pick = None;
        let rows: Vec<Id> = self.items.iter().map(|i| row_id(ui, &i.lane_id)).collect();
        // ArrowDown/ArrowUp cycle the rows (`(at + step) % rows.length`, `at` -1 when none is focused).
        let focus = ui.memory(egui::Memory::focused);
        let at = focus.and_then(|f| rows.iter().position(|r| *r == f));
        // The keydown listener sits on the dropdown: keys count only while focus is inside it.
        let within =
            at.is_some() || focus.is_some_and(|f| f == menu_id || Some(f) == self.clear_id);
        for (key, step) in [(Key::ArrowDown, 1), (Key::ArrowUp, n - 1)] {
            if within && ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                let from = at.unwrap_or(n - 1);
                ui.memory_mut(|m| {
                    m.request_focus(rows[(from + step) % n]);
                    // egui moves focus on arrows too; ours (with wrap) is the one that counts.
                    m.move_focus(egui::FocusDirection::None);
                });
            }
        }
        for item in &self.items {
            let r = row(ui, ctx, item, now);
            inside.push(r.id);
            if r.clicked() {
                pick = Some(Pick::Open(item.lane_id.clone()));
            }
        }
        match self.focus_next.take() {
            Some(Focus::FirstRow) => ui.memory_mut(|m| m.request_focus(rows[0])),
            Some(Focus::Menu) => menu.request_focus(),
            _ => {}
        }
        ui.add_space(10.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let clear = ui.button("Clear all");
                inside.push(clear.id);
                self.clear_id = Some(clear.id);
                if clear.clicked() {
                    pick = Some(Pick::ClearAll);
                }
            });
        });
        pick
    }
}

/// One item row: kind glyph, agent name, `<kind label> · <age>`, all on one line.
fn row(ui: &mut Ui, ctx: &AreaCtx<'_>, item: &Item, now: f64) -> egui::Response {
    let id = row_id(ui, &item.lane_id);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let resp = ui.interact(rect, id, Sense::click());
    let meta = row_meta(item, now);
    let name = format!("{}, {meta}", item.lane_name);
    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, &name));
    let v = ui.visuals();
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, 6.0, v.widgets.hovered.weak_bg_fill);
    }
    if resp.has_focus() {
        let ring = ctx
            .palette()
            .color("accent-2")
            .unwrap_or(v.selection.stroke.color);
        p.rect_stroke(
            rect.shrink(1.0),
            6.0,
            Stroke::new(2.0, ring),
            egui::StrokeKind::Inside,
        );
    }
    let pal = ctx.palette();
    let tint = pal.color(item.kind.tone()).unwrap_or(v.text_color());
    let font = FontId::proportional(13.0);
    let mid = rect.center().y;
    // The kind icon (`.tick`) as a dot in the kind's tone; the kit's SVG icons have no egui painter.
    p.circle_filled(egui::pos2(rect.left() + 14.0, mid), 4.5, tint);
    let inner = Rect::from_min_max(
        egui::pos2(rect.left() + 30.0, rect.top()),
        egui::pos2(rect.right() - 8.0, rect.bottom()),
    );
    // `.id{max-width:48%}`: the meta keeps its natural width up to half the row, the name takes the rest.
    let meta_g = one_line(ui, &meta, inner.width() * 0.48, &font, v.weak_text_color());
    let name_w = (inner.width() - meta_g.size().x - 10.0).max(0.0);
    let name_g = one_line(ui, &item.lane_name, name_w, &font, v.text_color());
    let p = ui.painter();
    p.galley(
        egui::pos2(inner.left(), mid - name_g.size().y / 2.0),
        name_g,
        v.text_color(),
    );
    let mx = inner.right() - meta_g.size().x;
    p.galley(
        egui::pos2(mx, mid - meta_g.size().y / 2.0),
        meta_g,
        v.weak_text_color(),
    );
    tooltip(resp, &row_tip(item))
}

/// A row's id, stable across frames so focus follows the lane.
fn row_id(ui: &Ui, lane: &str) -> Id {
    ui.make_persistent_id(("attn-row", lane))
}

/// The bell icon (`icon("bell")`): dome, rim and clapper, centered on `c`, about 12 px.
fn paint_bell(p: &egui::Painter, c: egui::Pos2, ink: Color32) {
    let dome = Rect::from_center_size(c + vec2(0.0, -1.0), vec2(9.0, 9.0));
    p.rect_filled(
        dome,
        egui::CornerRadius {
            nw: 5,
            ne: 5,
            sw: 0,
            se: 0,
        },
        ink,
    );
    p.rect_filled(
        Rect::from_center_size(c + vec2(0.0, 3.5), vec2(12.0, 1.6)),
        1.0,
        ink,
    );
    p.circle_filled(c + vec2(0.0, 6.0), 1.6, ink);
}

/// `text` laid out on one line, cut with an ellipsis past `width` (invariant 11).
fn one_line(ui: &Ui, text: &str, width: f32, font: &FontId, color: Color32) -> Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font.clone(), color);
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// The refusal to show when `/api/fleet/promote` did not attach (`promoteLane`): the engine's
/// reason verbatim, else `promoteRefusal("")`. `None` when it attached.
fn promote_refusal(body: Option<&str>) -> Option<String> {
    let data = body
        .and_then(|b| lucid_base::json::parse(b).ok())
        .and_then(|j| j.get("data").cloned());
    let ok = data.as_ref().is_some_and(|d| {
        d.get("ok") == Some(&Json::Bool(true)) && d.get("lane").is_some_and(Json::is_object)
    });
    if ok {
        return None;
    }
    Some(
        data.as_ref()
            .and_then(|d| d.get("reason"))
            .and_then(Json::as_str)
            .map_or_else(
                || "This agent did not report a status, so opening it is refused. Refresh the fleet and try again.".to_owned(),
                str::to_owned,
            ),
    )
}
