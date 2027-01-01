// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Scheduled automations (P-GOAL.5, P-AGENT.14): the Goal panel's "Run now or on a schedule?"
//! step and its "Scheduled automations" list (`renderAutomations` in `desktop/renderer/app.ts`),
//! over `/api/automations` (`desktop/dev.ts`). The cadence math is `desktop/automations.ts`;
//! the timer and the agent gate run in the engine, never here.

use std::sync::{Arc, Mutex, PoisonError};

use crate::areas::settings::form::clicked_once;
use egui::{Id, Rect, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{alpha, mix, paint_icon};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{SMALL, TINY, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value as Json, json};

use super::super::skin::{IconBtn, at, line, line_in, select, sheet, text_area};
use crate::areas::{AreaCtx, EngineCall};

/// A cadence (`Cadence`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cadence {
    /// Every N minutes since the last run.
    Interval(u32),
    /// Once a day at `HH:MM`, local time.
    Daily(String),
}

fn is_hhmm(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && matches!(
            (b[0], b[1]),
            (b'0' | b'1', b'0'..=b'9') | (b'2', b'0'..=b'3')
        )
        && matches!(b[3], b'0'..=b'5')
        && b[4].is_ascii_digit()
}

/// `normalizeCadence`: a valid cadence or `None` (a bad cadence never arms).
pub(super) fn normalize_cadence(c: &Json) -> Option<Cadence> {
    match c.get("kind")?.as_str()? {
        "interval" => {
            // `Number()` of a number or numeric string, floored.
            let n = c.get("everyMin").and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
            })?;
            let n = n.floor();
            if !(1.0..=10_080.0).contains(&n) {
                return None;
            }
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "checked to be in 1..=10080"
            )]
            Some(Cadence::Interval(n as u32))
        }
        "daily" => {
            let s = c.get("hhmm").and_then(Json::as_str).unwrap_or("");
            is_hhmm(s).then(|| Cadence::Daily(s.to_owned()))
        }
        _ => None,
    }
}

/// `cadenceLabel` (memory and engine text).
pub(super) fn cadence_label(c: &Cadence) -> String {
    match c {
        Cadence::Interval(m) if m % 1440 == 0 => {
            format!(
                "every {} day{}",
                m / 1440,
                if *m == 1440 { "" } else { "s" }
            )
        }
        Cadence::Interval(m) if m % 60 == 0 => {
            format!("every {} hour{}", m / 60, if *m == 60 { "" } else { "s" })
        }
        Cadence::Interval(m) => format!("every {m} min"),
        Cadence::Daily(h) => format!("daily at {h}"),
    }
}

/// The list's own short label (`cadLabel` inside `renderAutomations`).
// PORT-QUIRK: the Goal panel list does not use `cadenceLabel`; it says "every 2h", "every 24h"
// and "every 90m" where the engine says "every 2 hours", "every 1 day", "every 90 min".
pub(crate) fn list_label(c: &Cadence) -> String {
    match c {
        Cadence::Daily(h) => format!("daily at {h}"),
        Cadence::Interval(m) if m % 60 == 0 => format!("every {}h", m / 60),
        Cadence::Interval(m) => format!("every {m}m"),
    }
}

/// One saved automation, as the list draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Automation {
    pub(crate) id: String,
    pub(crate) goal: String,
    pub(crate) cadence: Cadence,
    pub(crate) enabled: bool,
    pub(crate) last_result: Option<String>,
    /// `kind: "agent"`: runs a built agent (P-AGENT.14).
    pub(crate) agent: bool,
    /// The user put this schedule in full auto (P-AUTO.FULL2).
    pub(crate) full_auto: bool,
}

/// `GET /api/automations`: `None` unless `{ ok: true, data: [...] }`. Records without an id, a
/// goal or a valid cadence are skipped, as `listAutomations` does.
pub(crate) fn parse_list(body: &str) -> Option<Vec<Automation>> {
    let v: Json = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    let s = |a: &Json, k: &str| a.get(k).and_then(Json::as_str).map(str::to_owned);
    Some(
        v.get("data")?
            .as_array()?
            .iter()
            .filter_map(|a| {
                Some(Automation {
                    id: s(a, "id")?,
                    goal: s(a, "goal")?,
                    cadence: normalize_cadence(a.get("cadence")?)?,
                    enabled: a.get("enabled").and_then(Json::as_bool).unwrap_or(false),
                    last_result: s(a, "lastResult").filter(|r| !r.is_empty()),
                    agent: a.get("kind").and_then(Json::as_str) == Some("agent"),
                    full_auto: a.get("fullAuto").and_then(Json::as_bool) == Some(true),
                })
            })
            .collect(),
    )
}

/// `{ ok: true }` replies.
fn is_ok(body: &str) -> bool {
    serde_json::from_str::<Json>(body)
        .ok()
        .and_then(|v| v.get("ok").and_then(Json::as_bool))
        == Some(true)
}

/// The goal box grows to here, then scrolls.
const GOAL_H: f32 = 96.0;

/// The schedule picker (`#goalCadKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Sched {
    /// "Every...".
    #[default]
    Every,
    /// "Daily at...".
    Daily,
}

/// The interval unit (`#goalCadUnit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Unit {
    /// minutes.
    #[default]
    Minutes,
    /// hours.
    Hours,
}

/// The schedule step's fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) goal: String,
    pub(crate) sched: Sched,
    pub(crate) every: String,
    pub(crate) unit: Unit,
    pub(crate) hhmm: String,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            goal: String::new(),
            sched: Sched::Every,
            every: "60".into(),
            unit: Unit::Minutes,
            hhmm: "09:00".into(),
        }
    }
}

impl Form {
    /// `readCadence` over the form's text (`Number(v) || 60`, at least 1; hours times 60).
    pub(crate) fn cadence(&self) -> Json {
        if self.sched == Sched::Daily {
            let h = if self.hhmm.is_empty() {
                "09:00"
            } else {
                &self.hhmm
            };
            return json!({ "kind": "daily", "hhmm": h });
        }
        let n = self
            .every
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| *n != 0.0 && n.is_finite())
            .unwrap_or(60.0)
            .max(1.0);
        let m = if self.unit == Unit::Hours {
            n * 60.0
        } else {
            n
        };
        json!({ "kind": "interval", "everyMin": m })
    }
}

/// The list read's state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Loaded {
    /// The read is out.
    #[default]
    Loading,
    /// The read failed.
    Failed,
    /// The engine's list.
    List(Vec<Automation>),
}

/// `.goal-lbl`, `.goal-modal-sub` and `.goal-modal-h`.
const LABEL: TypeStyle = TypeStyle::new(13.0).weight(600.0);
const SUB: TypeStyle = TypeStyle::new(13.0).line(1.5);
const TITLE: TypeStyle = TypeStyle::new(16.5).weight(650.0);
/// The browser's own height of a select in `.prov-key`.
const SELECT_H: f32 = 35.6;

#[derive(Debug, Default)]
struct Inbox {
    /// A list read answered.
    list: Option<Loaded>,
    /// Creates that answered since the last frame, saved or not, in arrival order.
    saved: Vec<bool>,
    /// A write landed: read the list again.
    reload: bool,
    /// A create was sent and has not answered: Save is off until it does.
    saving: bool,
    /// The newest list read asked; an older reply landing late is dropped.
    // Deliberate: the TS `void renderAutomations` lets an out-of-order reply win.
    seq: u64,
}

/// The panel's state, a field of the fleet area.
#[derive(Debug, Default)]
pub(in crate::areas::fleet) struct Automations {
    open: bool,
    /// The button that opened it, for focus return.
    opener: Option<Id>,
    focus_in: bool,
    /// Closed last frame: focus goes back to the opener this frame.
    refocus: bool,
    list: Loaded,
    form: Form,
    inbox: Arc<Mutex<Inbox>>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Automations {
    /// Its row in the Fleet's More menu; the panel gives the focus back to `opener`. True when picked.
    pub(in crate::areas::fleet) fn menu_item(&mut self, ui: &mut Ui, opener: Id) -> bool {
        let r = crate::areas::fleet::dock::menu_row(ui, "clock", "Automations", false);
        let tip = "Scheduled automations|Saved /goal specs and agent runs on a cadence, only while the app is open. Each starts disabled.";
        let picked = tooltip(r, tip).clicked();
        if picked {
            self.open = true;
            self.opener = Some(opener);
            self.focus_in = true;
            self.list = Loaded::Loading;
            let mut i = lock(&self.inbox);
            i.list = None;
            i.reload = true;
        }
        picked
    }

    fn reload(&self, ctx: &AreaCtx<'_>, repaint: egui::Context) {
        let inbox = Arc::clone(&self.inbox);
        let seq = {
            let mut i = lock(&self.inbox);
            i.seq += 1;
            i.seq
        };
        ctx.engine().call(
            EngineCall::get("/api/automations"),
            Box::new(move |r| {
                let mut i = lock(&inbox);
                if i.seq == seq {
                    i.list = Some(
                        r.ok()
                            .as_deref()
                            .and_then(parse_list)
                            .map_or(Loaded::Failed, Loaded::List),
                    );
                }
                drop(i);
                repaint.request_repaint();
            }),
        );
    }

    /// POSTs `body` to `path`; a create (`/api/automations`) also reports saved or not.
    fn post(&self, ctx: &AreaCtx<'_>, repaint: egui::Context, path: &str, body: &Json) {
        let inbox = Arc::clone(&self.inbox);
        let create = path == "/api/automations";
        if create {
            lock(&inbox).saving = true;
        }
        ctx.engine().call(
            EngineCall::post(path, body.to_string()),
            Box::new(move |r| {
                let mut i = lock(&inbox);
                if create {
                    i.saving = false;
                    i.saved.push(r.as_deref().is_ok_and(is_ok));
                }
                i.reload = true;
                repaint.request_repaint();
            }),
        );
    }

    /// The panel shows.
    pub(in crate::areas::fleet) fn is_open(&self) -> bool {
        self.open
    }

    /// Draws the panel when open: a modal Esc or a press outside closes, focus returning to the
    /// button.
    pub(in crate::areas::fleet) fn show(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        // A create's answer toasts even when the panel closed meanwhile, as in the TS.
        let saved = std::mem::take(&mut lock(&self.inbox).saved);
        for ok in saved {
            if ok {
                ctx.toast(
                    ToastOpts::new(
                        "Automation saved",
                        "It's disabled until you enable it below.",
                    )
                    .timeout(2600.0),
                );
            } else {
                ctx.toast(
                    ToastOpts::new("Could not save", "Check the goal and schedule.")
                        .tone(ToastTone::Warn)
                        .timeout(2600.0),
                );
            }
        }
        if !self.open {
            if std::mem::take(&mut self.refocus)
                && let Some(id) = self.opener
            {
                ui.ctx().memory_mut(|m| m.request_focus(id));
            }
            return;
        }
        let egui_ctx = ui.ctx().clone();
        let (reload, list) = {
            let mut i = lock(&self.inbox);
            (std::mem::take(&mut i.reload), i.list.take())
        };
        if let Some(l) = list {
            self.list = l;
        }
        if reload {
            self.reload(ctx, egui_ctx.clone());
        }
        let l = look(ui.ctx());
        let mut close = false;
        let id = Id::unique("fleet-automations");
        let name = "Automations";
        let asked = sheet(ui, id, name, &l.goal_card, (560.0, 0.88), |ui| {
            let size = vec2(ui.available_width(), 30.0);
            let (row, _) = ui.allocate_exact_size(size, Sense::hover());
            line_in(ui, row, TITLE, "Run now or on a schedule?", l.txt);
            let btn = IconBtn {
                part: &l.sheet_close,
                icon: ("close", 16.0),
                name: "Close",
                tip: "Close (Esc)",
                ink: None,
            };
            let spot = row.with_min_x(row.right() - 30.0);
            close = at(ui, spot, "close", |ui| btn.show(ui)).clicked();
            ui.add_space(4.0);
            let sub = "Save a goal as an automation that runs on a cadence while the app is open.";
            SUB.label(ui, sub, l.txt_2);
            ui.add_space(10.0);
            self.form(ui, ctx, &egui_ctx);
            ui.add_space(16.0);
            heading(ui, "clock", "Scheduled automations");
            ui.add_space(5.0);
            self.rows(ui, ctx, &egui_ctx);
        });
        if close || asked {
            self.open = false;
            self.refocus = true;
            egui_ctx.request_repaint();
        }
    }

    fn form(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, egui_ctx: &egui::Context) {
        let l = look(ui.ctx());
        // A long goal scrolls inside its box, so Save stays in the window; pasted line breaks reach
        // the engine.
        let hint = "Goal for the loop to pursue";
        let goal = text_area(ui, &mut self.form.goal, "Goal", hint, (3, GOAL_H));
        if std::mem::take(&mut self.focus_in) {
            goal.request_focus();
        }
        ui.add_space(12.0);
        heading(ui, "clock", "Schedule");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let label = |ui: &Ui, id: Id, name: &str| {
                ui.ctx().accesskit_node_builder(id, |n| n.set_label(name));
            };
            let shown = if self.form.sched == Sched::Daily {
                "Daily at\u{2026}"
            } else {
                "Every\u{2026}"
            };
            let part = &l.input;
            let kind = select(ui, "fleet-auto-kind", part, (120.0, SELECT_H), shown, |ui| {
                ui.selectable_value(&mut self.form.sched, Sched::Every, "Every\u{2026}");
                ui.selectable_value(&mut self.form.sched, Sched::Daily, "Daily at\u{2026}");
            });
            label(ui, kind.response.id, "Schedule");
            if self.form.sched == Sched::Daily {
                ui.add(TextInput::new(&mut self.form.hhmm, "Time (HH:MM)").width(76.0));
            } else {
                ui.add(TextInput::new(&mut self.form.every, "Every how many").width(64.0));
                let shown = if self.form.unit == Unit::Hours {
                    "hours"
                } else {
                    "minutes"
                };
                let unit = select(ui, "fleet-auto-unit", part, (120.0, SELECT_H), shown, |ui| {
                    ui.selectable_value(&mut self.form.unit, Unit::Minutes, "minutes");
                    ui.selectable_value(&mut self.form.unit, Unit::Hours, "hours");
                });
                label(ui, unit.response.id, "Unit");
            }
            let save = Button::new("Save automation")
                .icon("check")
                .kind(ButtonKind::Ok);
            ui.add_space((ui.available_width() - save.measure(ui)).max(0.0));
            let saving = lock(&self.inbox).saving;
            if ui.add_enabled(!saving, save).clicked() {
                let goal = self.form.goal.trim();
                if goal.is_empty() {
                    ctx.toast(
                        ToastOpts::new("Add a goal", "An automation needs a goal to pursue.")
                            .tone(ToastTone::Warn)
                            .timeout(2400.0),
                    );
                } else {
                    let cadence = self.form.cadence();
                    let body = json!({ "goal": goal, "condition": goal, "maxIters": 6, "cadence": cadence });
                    self.post(ctx, egui_ctx.clone(), "/api/automations", &body);
                }
            }
        });
    }

    fn rows(&self, ui: &mut Ui, ctx: &AreaCtx<'_>, egui_ctx: &egui::Context) {
        let l = look(ui.ctx());
        let quiet = |ui: &mut Ui, t: &str| {
            line(ui, SMALL, t, l.txt_4, t);
        };
        let list = match &self.list {
            Loaded::Loading => return quiet(ui, "Loading automations\u{2026}"),
            Loaded::Failed => {
                return quiet(
                    ui,
                    "Could not read the automations. The engine did not answer.",
                );
            }
            // Deliberate: the TS shows nothing for an empty list.
            Loaded::List(l) if l.is_empty() => {
                return quiet(
                    ui,
                    "No automations yet. A saved one stays disabled until you enable it.",
                );
            }
            Loaded::List(l) => l,
        };
        for (i, a) in list.iter().enumerate() {
            if i > 0 {
                // The CSS has 5; the kit audit wants 6 between the buttons of two rows and gets it.
                ui.add_space(5.0);
            }
            ui.push_id(&a.id, |ui| self.row(ui, a, ctx, egui_ctx));
        }
    }

    /// `.goal-auto`: the switch, what it does and when, Delete.
    fn row(&self, ui: &mut Ui, a: &Automation, ctx: &AreaCtx<'_>, egui_ctx: &egui::Context) {
        const GOAL: TypeStyle = SMALL;
        const META: TypeStyle = TINY.mono();
        let l = look(ui.ctx());
        let part = &l.automation;
        let text_h = GOAL.line_px() + 2.0 + META.line_px();
        let size = vec2(ui.available_width(), part.outer_height(text_h));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let face = if a.enabled {
            &part.selected
        } else {
            &part.rest
        };
        face.paint(ui.painter(), rect);
        let room = rect - part.margin();
        let room = room.shrink2(vec2(1.0, 0.0));
        let spot =
            Rect::from_center_size(pos2(room.left() + 15.0, room.center().y), vec2(30.0, 17.0));
        if switch(ui, spot, a.enabled).clicked() {
            let body = json!({ "id": a.id, "enabled": !a.enabled });
            self.post(ctx, egui_ctx.clone(), "/api/automations/enable", &body);
        }
        let spot = Rect::from_center_size(
            pos2(room.right() - 13.0, room.center().y),
            Vec2::splat(26.0),
        );
        let btn = IconBtn {
            part: &l.automation_delete,
            icon: ("trash", 12.0),
            name: "Delete",
            tip: "Delete",
            ink: None,
        };
        if clicked_once(&at(ui, spot, "delete", |ui| btn.show(ui))) {
            let body = json!({ "id": a.id });
            self.post(ctx, egui_ctx.clone(), "/api/automations/delete", &body);
        }
        // PORT-QUIRK: the TS cuts the goal at 80 chars (`slice(0, 80)`); kept, with an ellipsis so
        // the cut reads as one (Invariant 11).
        let mut goal: String = a.goal.chars().take(80).collect();
        if a.goal.chars().nth(80).is_some() {
            goal.push('\u{2026}');
        }
        // Deliberate: the TS row has no kind mark; an agent run's goal reads "Run agent: ..."
        // already, so the prefix only names the kind (FLEET-940).
        let goal = if a.agent {
            format!("Agent run \u{b7} {goal}")
        } else {
            goal
        };
        let words = Rect::from_min_max(
            pos2(room.left() + 39.0, room.center().y - text_h / 2.0),
            pos2(spot.left() - 9.0, room.center().y + text_h / 2.0),
        );
        let first = words.with_max_y(words.top() + GOAL.line_px());
        line_in(ui, first, GOAL, &goal, l.txt).on_hover_text(&a.goal);
        let mut meta = list_label(&a.cadence);
        match &a.last_result {
            Some(r) => {
                meta.push_str(" \u{b7} last: ");
                meta.extend(r.chars().take(60));
                // Deliberate: the TS `slice(0, 60)` cuts mid-word silently; an ellipsis says there
                // is more (the tip has it all).
                if r.chars().nth(60).is_some() {
                    meta.push('\u{2026}');
                }
            }
            None => meta.push_str(" \u{b7} not run yet"),
        }
        // Deliberate: the TS has no tip here; this one carries the engine's cadence words and the
        // whole last result (a gate's "suspended: ...").
        let last = a.last_result.as_deref();
        let last = last.map(|r| format!("\nlast: {r}")).unwrap_or_default();
        let tip = format!("{}{last}", cadence_label(&a.cadence));
        let second = words.with_min_y(words.bottom() - META.line_px());
        let glyph = Rect::from_center_size(
            pos2(second.left() + 5.0, second.center().y),
            Vec2::splat(10.0),
        );
        paint_icon(ui.painter(), glyph, "refresh", l.txt_4);
        let second = second.with_min_x(second.left() + 15.0);
        line_in(ui, second, META, &meta, l.txt_4).on_hover_text(tip);
    }
}

/// `.goal-lbl` with its glyph.
fn heading(ui: &mut Ui, icon: &str, text: &str) {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), LABEL.line_px());
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let glyph = Rect::from_center_size(pos2(rect.left() + 6.0, rect.center().y), Vec2::splat(12.0));
    paint_icon(ui.painter(), glyph, icon, l.accent_2);
    line_in(
        ui,
        rect.with_min_x(rect.left() + 17.0),
        LABEL,
        text,
        l.txt_2,
    );
}

/// `.ga-toggle`: whether the automation runs.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn switch(ui: &mut Ui, rect: Rect, on: bool) -> egui::Response {
    let l = look(ui.ctx());
    let r = ui.interact(rect, ui.scope_id().with("switch"), Sense::click());
    let name = if on { "Disable" } else { "Enable" };
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
    let (fill, edge, knob) = if on {
        (alpha(l.green, 0.30), mix(l.green, 0.50, l.line), l.green)
    } else {
        (l.bg_3, l.line, l.txt_4)
    };
    let p = ui.painter();
    p.rect(rect, 9.0, fill, Stroke::new(1.0, edge), StrokeKind::Inside);
    let x = if on {
        rect.right() - 8.5
    } else {
        rect.left() + 8.5
    };
    p.circle_filled(pos2(x, rect.center().y), 6.5, knob);
    if r.has_focus() {
        let ring = Stroke::new(2.0, l.accent_2);
        p.rect_stroke(rect.expand(2.0), 11.0, ring, StrokeKind::Outside);
    }
    tooltip(r.on_hover_cursor(egui::CursorIcon::PointingHand), name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(v: &Json) -> Option<Cadence> {
        normalize_cadence(v)
    }

    #[test]
    fn normalize_accepts_valid_rejects_malformed() {
        assert_eq!(
            c(&json!({"kind":"interval","everyMin":30})),
            Some(Cadence::Interval(30))
        );
        assert_eq!(
            c(&json!({"kind":"daily","hhmm":"23:59"})),
            Some(Cadence::Daily("23:59".into()))
        );
        assert_eq!(c(&json!({"kind":"interval","everyMin":-5})), None);
        assert_eq!(c(&json!({"kind":"interval","everyMin":0})), None);
        assert_eq!(c(&json!({"kind":"daily","hhmm":"9:00"})), None);
        assert_eq!(c(&json!({"kind":"daily","hhmm":"25:00"})), None);
        assert_eq!(c(&json!({"kind":"weekly"})), None);
        assert_eq!(c(&Json::Null), None);
        assert_eq!(
            c(&json!({"kind":"interval","everyMin":10_080.5})),
            Some(Cadence::Interval(10_080))
        );
        assert_eq!(c(&json!({"kind":"interval","everyMin":10_081})), None);
    }

    #[test]
    fn labels() {
        assert_eq!(cadence_label(&Cadence::Interval(30)), "every 30 min");
        assert_eq!(cadence_label(&Cadence::Interval(120)), "every 2 hours");
        assert_eq!(cadence_label(&Cadence::Interval(60)), "every 1 hour");
        assert_eq!(cadence_label(&Cadence::Interval(1440)), "every 1 day");
        assert_eq!(cadence_label(&Cadence::Interval(2880)), "every 2 days");
        assert_eq!(
            cadence_label(&Cadence::Daily("09:00".into())),
            "daily at 09:00"
        );
        assert_eq!(list_label(&Cadence::Interval(120)), "every 2h");
        assert_eq!(list_label(&Cadence::Interval(90)), "every 90m");
        assert_eq!(
            list_label(&Cadence::Daily("08:30".into())),
            "daily at 08:30"
        );
    }

    fn rc(sched: Sched, every: &str, unit: Unit) -> Json {
        Form {
            sched,
            every: every.into(),
            unit,
            hhmm: String::new(),
            goal: String::new(),
        }
        .cadence()
    }

    #[test]
    fn read_cadence_matches_the_form() {
        assert_eq!(
            rc(
                Sched::Every,
                "",
                if false { Unit::Hours } else { Unit::Minutes }
            ),
            json!({"kind":"interval","everyMin":60.0})
        );
        assert_eq!(
            rc(
                Sched::Every,
                "0",
                if false { Unit::Hours } else { Unit::Minutes }
            ),
            json!({"kind":"interval","everyMin":60.0})
        );
        assert_eq!(
            rc(
                Sched::Every,
                "-5",
                if false { Unit::Hours } else { Unit::Minutes }
            ),
            json!({"kind":"interval","everyMin":1.0})
        );
        assert_eq!(
            rc(
                Sched::Every,
                "2",
                if true { Unit::Hours } else { Unit::Minutes }
            ),
            json!({"kind":"interval","everyMin":120.0})
        );
        assert_eq!(
            rc(Sched::Daily, "", Unit::Minutes),
            json!({"kind":"daily","hhmm":"09:00"})
        );
    }

    #[test]
    fn parse_list_skips_bad_records() {
        let body = r#"{"ok":true,"data":[
            {"id":"a","goal":"g","cadence":{"kind":"interval","everyMin":60},"enabled":true,"lastResult":"met"},
            {"id":"b","goal":"Run agent: crm","cadence":{"kind":"daily","hhmm":"08:30"},"kind":"agent"},
            {"id":"c","goal":"bad","cadence":{"kind":"weekly"}},
            {"goal":"no id","cadence":{"kind":"interval","everyMin":5}}]}"#;
        let l = parse_list(body).expect("list");
        assert_eq!(l.len(), 2);
        assert!(l[0].enabled && l[0].last_result.as_deref() == Some("met"));
        assert!(l[1].agent && !l[1].enabled);
        assert_eq!(parse_list(r#"{"ok":false}"#), None);
        assert!(is_ok(r#"{"ok":true,"data":{}}"#));
        assert!(!is_ok(r#"{"ok":false,"error":"invalid cadence"}"#));
    }
}
