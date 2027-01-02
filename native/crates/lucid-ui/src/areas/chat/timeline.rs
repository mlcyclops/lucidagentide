// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Timeline dock (`desktop/renderer/timeline_dock.ts`): every session on this machine, grouped
//! by day, with a read-only transcript pane. A review surface: nothing here prompts, resumes or
//! deletes. Data loads on open and on Refresh; there is no poll.

use std::mem;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{
    Align, Color32, Context, CornerRadius, Id, Key, Label, Layout, Rect, RichText, Sense, Shape,
    TextEdit, TextWrapMode, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::{button, clipboard_menu, icon_button, one_line_label, tooltip};

use super::timeline_model::{
    self as model, Clock, Entry, FILTER_HINT, Kind, LOADING, PICK, Page, READING, SelfTest,
    Transcript, UNAVAILABLE, UNREADABLE,
};
use crate::areas::{AreaCtx, EngineCall};

/// The toggle's tip and accessible name (app.ts ctTimeline).
pub const TOGGLE_TIP: &str = "Timeline - review any session";
/// The dock body width at and above which list and transcript sit side by side.
pub const TWO_PANE_MIN: f32 = 620.0;

/// The renderer's `localStorage` keys (`timeline_dock.ts`).
const PREF_RECT: &str = "lucid.timelineDock.v1";
const PREF_OPEN: &str = "lucid.timelineDock.open";
const PREF_SELF_TEST: &str = "lucid.timelineDock.selfTest";

const ROW_H: f32 = 24.0;
const COL_TIME: f32 = 64.0;
const COL_KIND: f32 = 64.0;
const COL_SLOT: f32 = 120.0;
const COL_TURNS: f32 = 36.0;
const GUTTER: f32 = 56.0;

/// An engine answer, tagged with the read it belongs to.
#[derive(Debug)]
enum Reply {
    List(u64, Option<Page>),
    Detail(u64, Option<Transcript>),
}

/// Where the list read stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListState {
    Loading,
    Unavailable,
    Loaded,
}

/// The detail pane.
#[derive(Debug)]
enum Detail {
    Loading,
    Failed,
    Loaded(Transcript),
}

/// The dock's state. Owned by the chat area; [`TimelineDock::toggle`] opens and closes it.
#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent facts")]
pub struct TimelineDock {
    open: bool,
    state: ListState,
    entries: Vec<Entry>,
    total: u64,
    self_test: u64,
    view: SelfTest,
    filter: String,
    open_id: Option<String>,
    detail: Detail,
    inbox: Arc<Mutex<Vec<Reply>>>,
    list_seq: u64,
    detail_seq: u64,
    clock: Option<Clock>,
    /// Ids of the dock's focusable rows and field, last draw: Esc closes when focus is here.
    focus_ids: Vec<Id>,
    /// The focused widget at the end of the last draw (egui drops focus on Esc before we look).
    last_focus: Option<Id>,
    /// Where focus goes back to on close.
    return_focus: Option<Id>,
    /// The dock window's rect, last draw: Esc with nothing focused closes only while hovered.
    rect: Option<Rect>,
    /// Focus rests on the dock itself (the TS `showDock` after Esc leaves the filter): the next
    /// Esc closes. egui has no focusable window, so this stands in until focus or a click moves.
    on_dock: bool,
    /// The kept open state and place were read.
    restored: bool,
    /// The place kept last, to write only a change.
    saved: Option<Rect>,
    /// The user is moving or resizing the window: only that is kept, never a fit to a small app window.
    placing: bool,
}

impl Default for TimelineDock {
    fn default() -> Self {
        Self {
            open: false,
            state: ListState::Loading,
            entries: Vec::new(),
            total: 0,
            self_test: 0,
            view: SelfTest::Hidden,
            filter: String::new(),
            open_id: None,
            detail: Detail::Loading,
            inbox: Arc::default(),
            list_seq: 0,
            detail_seq: 0,
            clock: None,
            focus_ids: Vec::new(),
            last_focus: None,
            return_focus: None,
            rect: None,
            on_dock: false,
            restored: false,
            saved: None,
            placing: false,
        }
    }
}

/// Keeps a UI preference. A store that cannot keep it costs only the restore.
fn keep(ctx: &AreaCtx<'_>, key: &str, value: &str) {
    let _ = ctx.prefs().set(key, value);
}

/// The place in the renderer's dock state (`{"shape":{x,y,w,h}}`).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "screen points"
)]
fn parse_rect(s: &str) -> Option<Rect> {
    let v: serde_json::Value = serde_json::from_str(s).ok()?;
    let n = |k: &str| v["shape"][k].as_f64().map(|n| n as f32);
    Some(Rect::from_min_size(
        pos2(n("x")?, n("y")?),
        vec2(n("w")?, n("h")?),
    ))
}

/// The local UTC offset now, in minutes (jiff reads the system zone; no process is started).
fn local_offset_min() -> i32 {
    jiff::tz::TimeZone::system()
        .to_offset(jiff::Timestamp::now())
        .seconds()
        / 60
}

fn kind_color(ui: &Ui, ctx: &AreaCtx<'_>, e: &Entry) -> Color32 {
    let token = match (e.self_test, e.kind) {
        (true, _) | (false, Kind::Ingest) => "txt-4",
        (false, Kind::Lane) => "cyan",
        (false, _) => "accent-2",
    };
    ctx.palette()
        .color(token)
        .unwrap_or(ui.visuals().weak_text_color())
}

impl TimelineDock {
    /// Whether the dock shows.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Pins the clock the labels use (tests and evidence); unset, the wall clock is read.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = Some(clock);
    }

    fn clock(&self) -> Clock {
        self.clock.unwrap_or_else(|| Clock {
            now_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX)),
            offset_min: local_offset_min(),
        })
    }

    /// Opens the dock (reading the list) or closes it. `from` is the toggle, where focus returns.
    pub fn toggle(&mut self, from: Id, ctx: &AreaCtx<'_>) {
        self.restore(ctx);
        if self.open {
            self.close();
        } else {
            self.open = true;
            self.return_focus = Some(from);
            self.refresh(ctx);
        }
        keep(ctx, PREF_OPEN, if self.open { "1" } else { "0" });
    }

    /// Reopens a dock left open, where it was (a boot restore leaves focus alone).
    fn restore(&mut self, ctx: &AreaCtx<'_>) {
        if std::mem::replace(&mut self.restored, true) {
            return;
        }
        if ctx.prefs().get(PREF_SELF_TEST).as_deref() == Some("1") {
            self.view = SelfTest::Shown;
        }
        self.saved = ctx.prefs().get(PREF_RECT).and_then(|s| parse_rect(&s));
        if ctx.prefs().get(PREF_OPEN).as_deref() == Some("1") {
            self.open = true;
            self.refresh(ctx);
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.open_id = None;
        self.filter.clear();
        self.focus_ids.clear();
        self.rect = None;
        self.on_dock = false;
    }

    fn refresh(&mut self, ctx: &AreaCtx<'_>) {
        self.list_seq += 1;
        // A re-scan keeps the rows already shown; only an empty list says it is reading.
        if self.entries.is_empty() {
            self.state = ListState::Loading;
        }
        let (inbox, seq) = (Arc::clone(&self.inbox), self.list_seq);
        ctx.engine().call(
            EngineCall::get(model::list_path(self.view)),
            Box::new(move |r| {
                let page = r.ok().as_deref().and_then(Page::parse);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Reply::List(seq, page));
            }),
        );
    }

    fn select(&mut self, id: &str, ctx: &AreaCtx<'_>) {
        self.detail_seq += 1;
        if self.open_id.as_deref() == Some(id) {
            self.open_id = None;
            return;
        }
        self.open_id = Some(id.to_owned());
        self.detail = Detail::Loading;
        let (inbox, seq) = (Arc::clone(&self.inbox), self.detail_seq);
        ctx.engine().call(
            EngineCall::post("/api/timeline/session", model::session_body(id)),
            Box::new(move |r| {
                let t = r.ok().as_deref().and_then(Transcript::parse);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(Reply::Detail(seq, t));
            }),
        );
    }

    fn drain(&mut self) {
        let replies = mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for r in replies {
            match r {
                Reply::List(seq, _) if seq != self.list_seq => {}
                Reply::Detail(seq, _) if seq != self.detail_seq => {}
                Reply::List(_, None) => {
                    // An old list must not pass for a fresh one (timeline_dock.ts).
                    self.entries.clear();
                    self.state = ListState::Unavailable;
                }
                Reply::List(_, Some(p)) => {
                    self.entries = p.entries;
                    self.total = p.total;
                    self.self_test = p.self_test;
                    self.state = ListState::Loaded;
                }
                Reply::Detail(_, t) => {
                    self.detail = t.map_or(Detail::Failed, Detail::Loaded);
                }
            }
        }
    }

    /// Esc: from the filter, clears it and leaves the field; from elsewhere in the dock, or with
    /// nothing focused while the pointer is over the dock, closes the dock and hands focus back
    /// to the toggle. Otherwise the key is left for whoever else wants it (a shell overlay).
    fn escape(&mut self, ectx: &Context, filter_id: Id) {
        // Esc closes the topmost: a menu over the dock (the filter's) before the filter or the dock.
        if egui::Popup::is_any_open(ectx) {
            return;
        }
        let focus = self.last_focus;
        let ours = match focus {
            Some(f) => f == filter_id || self.focus_ids.contains(&f),
            None => {
                self.on_dock
                    || self
                        .rect
                        .zip(ectx.pointer_hover_pos())
                        .is_some_and(|(r, p)| r.contains(p))
            }
        };
        if !ours || !ectx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            return;
        }
        if focus == Some(filter_id) {
            // egui clears focus on Esc when the pass begins, so the field is already left and
            // focus rests on the dock.
            self.filter.clear();
            self.on_dock = true;
        } else {
            self.close();
            if let Some(id) = self.return_focus {
                ectx.memory_mut(|m| m.request_focus(id));
            }
        }
    }

    /// Draws the dock window when open.
    pub fn ui(&mut self, ectx: &Context, ctx: &AreaCtx<'_>) {
        self.restore(ctx);
        self.drain();
        if !self.open {
            return;
        }
        let filter_id = Id::unique("chat-timeline-filter");
        self.escape(ectx, filter_id);
        if !self.open {
            keep(ctx, PREF_OPEN, "0");
            return;
        }
        let screen = ectx.content_rect();
        let (vw, vh) = (screen.width(), screen.height());
        let w = (vw - 24.0).clamp(320.0, 880.0);
        let h = (vh - 140.0).max(360.0);
        let kept = self.saved.unwrap_or_else(|| {
            Rect::from_min_size(pos2((vw - w - 16.0).max(12.0), 60.0), vec2(w, h))
        });
        let shown = egui::Window::new("Timeline")
            .id(Id::unique("chat-timeline-dock"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .movable(true)
            .constrain(true)
            .default_pos(kept.min)
            .default_size(kept.size())
            .min_size(vec2(320.0, 240.0))
            .show(ectx, |ui| self.body(ui, ctx, filter_id));
        let was = std::mem::replace(&mut self.rect, shown.map(|r| r.response.rect));
        let down = ectx.input(|i| i.pointer.any_down());
        self.placing |= down && was.is_some() && was != self.rect;
        // The close button closes from inside the window.
        if !self.open {
            keep(ctx, PREF_OPEN, "0");
        }
        // Written once a drag or a resize ends, not on every frame of it.
        if let Some(r) = self.rect
            && !down
            && std::mem::take(&mut self.placing)
        {
            self.saved = Some(r);
            let shape = serde_json::json!({ "shape": {
                "x": r.min.x, "y": r.min.y, "w": r.width(), "h": r.height()
            }, "minimized": false, "side": "float", "collapsed": {} });
            keep(ctx, PREF_RECT, &shape.to_string());
        }
        self.last_focus = ectx.memory(egui::Memory::focused);
        if self.last_focus.is_some() || ectx.input(|i| i.pointer.any_pressed()) {
            self.on_dock = false;
        }
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, filter_id: Id) {
        let mut focus_ids = vec![filter_id];
        self.head(ui, ctx);
        ui.separator();
        let mut filter = ui.add(
            TextEdit::singleline(&mut self.filter)
                .id(filter_id)
                .hint_text(FILTER_HINT)
                .desired_width(f32::INFINITY),
        );
        clipboard_menu(&mut filter, &mut self.filter);
        ui.add_space(4.0);
        let avail = ui.available_size();
        if avail.x >= TWO_PANE_MIN {
            let lw = (avail.x * 0.5).floor();
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(vec2(lw, avail.y), Layout::top_down(Align::Min), |ui| {
                    self.list(ui, ctx, &mut focus_ids);
                });
                ui.separator();
                ui.allocate_ui_with_layout(
                    ui.available_size(),
                    Layout::top_down(Align::Min),
                    |ui| self.detail(ui, ctx),
                );
            });
        } else {
            let lh = (avail.y * 0.5).floor();
            ui.allocate_ui_with_layout(vec2(avail.x, lh), Layout::top_down(Align::Min), |ui| {
                self.list(ui, ctx, &mut focus_ids);
            });
            ui.separator();
            ui.allocate_ui_with_layout(ui.available_size(), Layout::top_down(Align::Min), |ui| {
                self.detail(ui, ctx);
            });
        }
        self.focus_ids = focus_ids;
    }

    fn head(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Timeline").strong());
            if self.state == ListState::Loaded {
                tooltip(
                    one_line_label(ui, &model::count_label(self.total)),
                    "Sessions on this machine|Master chats, fleet lane sessions, and import throwaways - every workspace, newest first.",
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, "\u{d7}", "Close the timeline|Close (Esc)").clicked() {
                    self.close();
                    if let Some(id) = self.return_focus {
                        ui.memory_mut(|m| m.request_focus(id));
                    }
                }
                if tooltip(button(ui, "Refresh"), "Re-scan the session history").clicked() {
                    self.refresh(ctx);
                }
                if let Some((text, tip)) = model::junk_chip(self.self_test, self.view) {
                    let chip = egui::Button::new(text).selected(self.view == SelfTest::Shown);
                    if tooltip(ui.add(chip), tip).clicked() {
                        self.view = match self.view {
                            SelfTest::Hidden => SelfTest::Shown,
                            SelfTest::Shown => SelfTest::Hidden,
                        };
                        // The selected row may be filtered away by the flip.
                        self.open_id = None;
                        self.detail_seq += 1;
                        self.refresh(ctx);
                        let kept = if self.view == SelfTest::Shown { "1" } else { "0" };
                        keep(ctx, PREF_SELF_TEST, kept);
                    }
                }
            });
        });
    }

    fn list(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, focus_ids: &mut Vec<Id>) {
        let needle = model::needle(&self.filter);
        let rows = model::visible(&self.entries, &needle);
        egui::ScrollArea::both()
            .id_salt("chat-timeline-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if rows.is_empty() {
                    let why = match self.state {
                        ListState::Loading => LOADING.to_owned(),
                        ListState::Unavailable => UNAVAILABLE.to_owned(),
                        ListState::Loaded => model::empty_why(&needle, self.self_test, self.view),
                    };
                    ui.add(Label::new(RichText::new(why).weak()).wrap());
                    return;
                }
                let mut clicked = None;
                for day in model::group_days(&self.entries, &rows, self.clock()) {
                    self.day_head(ui, ctx, &day);
                    for &i in &day.rows {
                        let (id, hit) = self.row(ui, ctx, i);
                        focus_ids.push(id);
                        // Rows keep the audit's 6 px between touch targets.
                        ui.add_space(2.0);
                        if hit {
                            clicked = Some(i);
                        }
                    }
                }
                if let Some(line) =
                    model::more_line(&needle, rows.len(), self.entries.len(), self.total)
                {
                    ui.add(Label::new(RichText::new(line).weak()).wrap());
                }
                arrow_walk(ui, &focus_ids[1..]);
                if let Some(i) = clicked {
                    let id = self.entries[i].session_id.clone();
                    self.select(&id, ctx);
                }
            });
    }

    fn day_head(&self, ui: &mut Ui, ctx: &AreaCtx<'_>, day: &model::Day) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&day.label).strong());
            ui.label(RichText::new(day.rows.len().to_string()).weak());
            let mix = model::day_mix(&self.entries, &day.rows);
            let (rect, resp) = ui.allocate_exact_size(vec2(80.0, 6.0), Sense::hover());
            let n: usize = mix.iter().map(|(_, c)| c).sum();
            let mut x = rect.left();
            for (k, c) in &mix {
                let seg = rect.width() * count_f32(*c) / count_f32(n.max(1));
                let token = match k {
                    Kind::Lane => "cyan",
                    Kind::Ingest => "txt-4",
                    _ => "accent-2",
                };
                let color = ctx.palette().color(token).unwrap_or(Color32::GRAY);
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(x, rect.top()), vec2(seg, rect.height())),
                    CornerRadius::ZERO,
                    color,
                );
                x += seg;
            }
            tooltip(resp, &model::mix_tip(&mix));
        });
    }

    /// One row; returns its id and whether it was pressed (click, Enter or Space).
    fn row(&self, ui: &mut Ui, ctx: &AreaCtx<'_>, i: usize) -> (Id, bool) {
        let e = &self.entries[i];
        let selected = self.open_id.as_deref() == Some(e.session_id.as_str());
        let bg = ui.painter().add(Shape::Noop);
        let clock = self.clock();
        let resp = ui
            .scope_builder(
                UiBuilder::new()
                    .max_rect(Rect::from_min_size(
                        ui.cursor().min,
                        vec2(ui.clip_rect().max.x - ui.cursor().min.x, ROW_H),
                    ))
                    .scope_id(ui.scope_id().with(("chat-timeline-row", &e.session_id)))
                    .sense(Sense::click())
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    // A selectable label would take the row's click.
                    ui.style_mut().interaction.selectable_labels = false;
                    ui.set_min_height(ROW_H);
                    ui.add_space(6.0);
                    fixed(ui, COL_TIME, |ui| {
                        one_line_label(ui, &clock.row_time(e.updated_at));
                    });
                    fixed(ui, COL_KIND, |ui| {
                        let t = RichText::new(e.badge())
                            .small()
                            .color(kind_color(ui, ctx, e));
                        ui.add(Label::new(t).truncate());
                    });
                    fixed(ui, COL_SLOT, |ui| {
                        tooltip(one_line_label(ui, e.slot()), &e.slot_tip());
                    });
                    fixed(ui, COL_TURNS, |ui| {
                        tooltip(one_line_label(ui, &e.turns_label()), "Completed turns");
                    });
                    // Titles start at one x and keep their full width; the pane scrolls sideways.
                    ui.add(Label::new(&e.title).wrap_mode(TextWrapMode::Extend));
                    ui.add(
                        Label::new(RichText::new(&e.model).weak().small())
                            .wrap_mode(TextWrapMode::Extend),
                    );
                },
            )
            .response;
        let name = format!("Read the transcript of {}", e.title);
        resp.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, selected, &name));
        let fill = if selected {
            ui.visuals().selection.bg_fill
        } else if resp.hovered() || resp.has_focus() {
            ui.visuals().widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        let rect = resp.rect;
        let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        let mut bar_color = kind_color(ui, ctx, e);
        if e.self_test {
            bar_color = bar_color.gamma_multiply(0.35);
        }
        ui.painter().set(
            bg,
            Shape::Vec(vec![
                Shape::rect_filled(rect, CornerRadius::same(7), fill),
                Shape::rect_filled(bar, CornerRadius::ZERO, bar_color),
            ]),
        );
        (resp.id, resp.clicked())
    }

    fn detail(&self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        egui::ScrollArea::vertical()
            .id_salt("chat-timeline-detail")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(id) = self.open_id.as_deref() else {
                    ui.add(Label::new(RichText::new(PICK).weak()).wrap());
                    return;
                };
                if let Some(e) = self.entries.iter().find(|e| e.session_id == id) {
                    self.detail_head(ui, ctx, e);
                    ui.separator();
                }
                match &self.detail {
                    Detail::Loading => {
                        ui.add(Label::new(RichText::new(READING).weak()).wrap());
                    }
                    Detail::Failed => {
                        ui.add(Label::new(RichText::new(UNREADABLE).weak()).wrap());
                    }
                    Detail::Loaded(t) => {
                        if let Some(c) = t.clipped() {
                            ui.add(Label::new(RichText::new(c).weak()).wrap());
                        }
                        for m in &t.messages {
                            ui.horizontal_top(|ui| {
                                fixed(ui, GUTTER, |ui| {
                                    let l = RichText::new(m.label().to_uppercase())
                                        .monospace()
                                        .small()
                                        .weak();
                                    ui.add(Label::new(l).truncate());
                                });
                                ui.add(Label::new(&m.text).wrap());
                            });
                            ui.add_space(4.0);
                        }
                    }
                }
            });
    }

    fn detail_head(&self, ui: &mut Ui, ctx: &AreaCtx<'_>, e: &Entry) {
        ui.horizontal(|ui| {
            let t = RichText::new(e.badge())
                .small()
                .color(kind_color(ui, ctx, e));
            ui.label(t);
            one_line_label(ui, &self.clock().when(e.updated_at));
        });
        ui.add(Label::new(RichText::new(&e.title).strong()).wrap());
        if let Some(l) = e.lane_line() {
            ui.add(Label::new(l).wrap());
        }
        ui.add(Label::new(e.folder_line()).wrap());
        ui.add(Label::new(e.model_line()).wrap());
    }
}

/// The toolbar's clock icon button ("clock" in the kit's icon table, painted: the bundled fonts
/// have no clock glyph). Named by [`TOGGLE_TIP`].
pub fn toggle_button(ui: &mut Ui) -> egui::Response {
    ui.add(IconButton::new("clock", TOGGLE_TIP).kind(IconButtonKind::Tool))
}

/// A row count as a width factor (counts are at most a page).
fn count_f32(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

/// A fixed-width cell in a left-to-right row.
fn fixed(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(w, ROW_H), Layout::left_to_right(Align::Center), |ui| {
        ui.set_width(w);
        add(ui);
    });
}

/// `ArrowUp` / `ArrowDown` move focus between rows.
fn arrow_walk(ui: &Ui, rows: &[Id]) {
    let Some(at) = ui
        .memory(egui::Memory::focused)
        .and_then(|f| rows.iter().position(|r| *r == f))
    else {
        return;
    };
    let step = ui.input_mut(|i| {
        if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
            Some(at + 1)
        } else if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
            at.checked_sub(1)
        } else {
            None
        }
    });
    if let Some(&next) = step.and_then(|n| rows.get(n)) {
        // Rows, not egui's spatial walk (which would leave the list for the filter).
        ui.memory_mut(|m| {
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(next);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Id, Key, TimelineDock};
    use egui::{Context, Event, Modifiers, RawInput, Rect, pos2};

    fn esc_pass(ctx: &Context, dock: &mut TimelineDock, pointer: Option<egui::Pos2>) -> bool {
        let mut events = vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }];
        if let Some(p) = pointer {
            events.insert(0, Event::PointerMoved(p));
        }
        ctx.begin_pass(RawInput {
            events,
            ..RawInput::default()
        });
        dock.escape(ctx, Id::unique("filter"));
        let left = ctx.input(|i| i.key_pressed(Key::Escape));
        ctx.end_pass().textures_delta.clear();
        left
    }

    #[test]
    fn esc_unfocused_closes_only_when_hovered() {
        let ctx = Context::default();
        let mut dock = TimelineDock {
            open: true,
            rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0))),
            ..TimelineDock::default()
        };
        // Pointer elsewhere, nothing focused: the Esc belongs to someone else.
        assert!(esc_pass(&ctx, &mut dock, Some(pos2(500.0, 500.0))));
        assert!(dock.open);
        // Pointer over the dock: Esc is consumed and closes it.
        assert!(!esc_pass(&ctx, &mut dock, Some(pos2(50.0, 50.0))));
        assert!(!dock.open);
    }
}
