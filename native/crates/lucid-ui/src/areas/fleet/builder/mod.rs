// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Builder (`desktop/renderer/agent_builder.ts` and its `app.ts` wiring) and the
//! "Schedule this Agent" form an Agent's module opens (`agent_schedule.ts`, `agents_rail.ts` schedHtml).
//! The Builder is a panel at the window's right edge, opened from the Fleet header. `flow` holds the LUCID Agent role rules (`agent_flow.ts`).
//!
//! Every read and write goes through the engine exactly as the renderer's bridge sends it; the
//! engine re-validates and decides trust, this screen only shows what it answered.

pub mod flow;
mod graph;
pub(super) mod sched;
mod schedule;
pub mod spec;

use std::sync::{Arc, Mutex, PoisonError};

use egui::{
    Color32, Key, Margin, Modifiers, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind,
    Ui, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::{Part, look};
use lucid_ui_kit::paint::{hairline, mix, paint_icon};
use lucid_ui_kit::parts::{Chosen, TextInput, surface};
use lucid_ui_kit::type_scale::{CAPTION, MICRO, NOTE, SMALL, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::{AreaCtx, AreaId, EngineCall};
use super::skin::{self, IconBtn, area_in, line, line_in, part_button, part_button_width};
use spec::{list, text};

/// Which engine reply landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key2 {
    List,
    Load,
    Save,
    /// The save a schedule waits for (`sched_pending`).
    ScheduleSave,
    Traces,
    Trace,
    History,
    Restore,
    Templates,
    TemplateUse,
    /// A run or approval reply, tagged with the run it belongs to (`run_seq`).
    Run(u64),
    Export,
    Share,
    N8n,
    N8nPush,
    Automation,
    Approve,
    Whitelist,
    Jobs,
    JobCreate,
    JobChange,
}

type Inbox = Arc<Mutex<Vec<(Key2, Result<Value, String>)>>>;

/// The `data` of an `{ok, data}` reply, or the engine's error text.
fn envelope(r: Result<String, super::super::EngineError>) -> Result<Value, String> {
    let body = r.map_err(|e| e.to_string())?;
    let mut v: Value = serde_json::from_str(&body)
        .map_err(|_| "The engine sent an unreadable reply.".to_owned())?;
    // The run routes answer a refusal as `{ok: false, data: {blocked, reason, error}}` and the
    // bridge keeps that `data` (`post()`), so a refused reply with a `data` object and no
    // top-level `error` is the engine's answer, not a failure.
    let e = text(&v, "error");
    let refusal_with_data = v.get("data").is_some_and(Value::is_object) && e.is_empty();
    if v.get("ok").and_then(Value::as_bool) == Some(true) || refusal_with_data {
        return Ok(v.get_mut("data").map_or(Value::Null, Value::take));
    }
    Err(if e.is_empty() {
        "The engine refused."
    } else {
        e
    }
    .to_owned())
}

/// The right-hand flyout (`#abSide`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Side {
    #[default]
    None,
    Node(String),
    Tools,
    Runs,
    Trace,
    Schedule,
    History,
    Templates,
    Secrets,
    Run,
}

/// Connect mode (`abConnectMode`): off, or picking the first then the next step.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Connect {
    #[default]
    Off,
    PickFirst,
    From(String),
}

/// Whether the panel shows (`#agentBuilder` hidden or not).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Shown {
    #[default]
    Closed,
    Open,
    /// Closed this frame; the header button takes focus back next frame.
    Closing,
}

/// The builder Schedule flyout's cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Cadence {
    #[default]
    Interval,
    Daily,
}

/// The Builder's state, kept on the Fleet area.
#[derive(Debug, Default)]
pub(super) struct Builder {
    /// The panel shows instead of the grid.
    shown: Shown,
    asked: bool,
    spec: Option<Value>,
    load_error: Option<String>,
    trust: Option<(String, String)>,
    errors: Vec<String>,
    side: Side,
    connect: Connect,
    more_open: bool,
    nonce: u64,
    busy: Vec<Key2>,
    side_data: Option<Result<Value, String>>,
    run_task: String,
    run_out: Option<Result<Value, String>>,
    sched_task: String,
    sched_cadence: Cadence,
    sched_value: String,
    graph: graph::Graph,
    inbox: Inbox,
    repaint: Option<egui::Context>,
    /// The spec as of the last frame, to notice edits (`touch`).
    baseline: Option<Value>,
    /// Which run a result must belong to; moves on every agent switch.
    run_seq: u64,
    /// An automation to create once the save before it succeeds.
    sched_pending: Option<Value>,
    /// A text field had focus last frame.
    text_focus: bool,
    /// The Timeout field's text while it is edited: (step id, text).
    timeout_edit: Option<(String, String)>,
}

fn lock(i: &Inbox) -> std::sync::MutexGuard<'_, Vec<(Key2, Result<Value, String>)>> {
    i.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

fn toast(ctx: &AreaCtx<'_>, tone: ToastTone, title: &str, desc: impl Into<String>) {
    ctx.toast(ToastOpts::new(title, desc).tone(tone));
}

impl Builder {
    /// Its row in the Fleet's More menu (`#agentBuilder` in the old rail). True when picked.
    pub(super) fn menu_item(&mut self, ui: &mut Ui) -> bool {
        let r = super::dock::menu_row(ui, "spark", "Agent Builder", false);
        let tip =
            "Agent Builder|Build a reusable agent workflow, schedule an Agent, run and share it";
        let picked = tooltip(r, tip).clicked();
        if picked {
            self.shown = Shown::Open;
        }
        picked
    }

    /// Gives the focus back to `opener` once the panel closed.
    pub(super) fn return_focus(&mut self, opener: &egui::Response) {
        if self.shown == Shown::Closing {
            opener.request_focus();
            self.shown = Shown::Closed;
        }
    }

    /// The panel shows instead of the grid.
    pub(super) fn is_open(&self) -> bool {
        self.shown == Shown::Open
    }

    fn call(&mut self, ctx: &AreaCtx<'_>, key: Key2, call: EngineCall) {
        self.busy.push(key);
        let inbox = Arc::clone(&self.inbox);
        let repaint = self.repaint.clone();
        ctx.engine().call(
            call,
            Box::new(move |r| {
                lock(&inbox).push((key, envelope(r)));
                if let Some(c) = repaint {
                    c.request_repaint();
                }
            }),
        );
    }

    fn post(&mut self, ctx: &AreaCtx<'_>, key: Key2, path: &str, body: &Value) {
        self.call(ctx, key, EngineCall::post(path, body.to_string()));
    }

    /// A failed save drops the schedule that waited for it, and only for it.
    fn drop_schedule(&mut self, save: Key2) {
        if save == Key2::ScheduleSave {
            self.sched_pending = None;
        }
    }

    fn id(&mut self, pre: &str) -> String {
        self.nonce += 1;
        format!("{pre}_{:x}{:x}", now_ms(), self.nonce)
    }

    fn spec_id(&self) -> String {
        self.spec
            .as_ref()
            .map(|s| text(s, "spec_id").to_owned())
            .unwrap_or_default()
    }

    /// Moves landed replies into the shown state, toasting outcomes as `app.ts` does.
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let landed: Vec<_> = lock(&self.inbox).drain(..).collect();
        for (key, r) in landed {
            if let Some(i) = self.busy.iter().position(|k| *k == key) {
                self.busy.remove(i);
            }
            self.land_one(ctx, key, r);
        }
    }

    fn land_one(&mut self, ctx: &AreaCtx<'_>, key: Key2, r: Result<Value, String>) {
        match key {
            // The schedule form's own (`sched::Panel`).
            Key2::Jobs | Key2::JobCreate | Key2::JobChange => {}
            Key2::List
            | Key2::Load
            | Key2::Restore
            | Key2::TemplateUse
            | Key2::Traces
            | Key2::Trace
            | Key2::History
            | Key2::Templates
            | Key2::Run(_)
            | Key2::Approve => self.land_state(ctx, key, r),
            _ => self.land_toast(ctx, key, r),
        }
    }

    /// Replies that change what the panel shows.
    fn land_state(&mut self, ctx: &AreaCtx<'_>, key: Key2, r: Result<Value, String>) {
        use ToastTone::{Danger, Ok as Good};
        match key {
            Key2::List => match r {
                Ok(d) => match list(&d, "specs").first() {
                    Some(first) => {
                        let label = text(first, "trust_label");
                        if !label.is_empty() && label != "trusted" {
                            let why = Some(text(first, "trust_reason"))
                                .filter(|w| !w.is_empty())
                                .unwrap_or("imported agent, review before running");
                            self.trust = Some((label.to_owned(), why.to_owned()));
                        }
                        let id = text(first, "spec_id").to_owned();
                        self.call(
                            ctx,
                            Key2::Load,
                            EngineCall::get(format!("/api/agent?id={}", enc(&id))),
                        );
                    }
                    None => self.fresh(),
                },
                Err(e) => self.load_error = Some(e),
            },
            Key2::Load => match r.map(|d| d.get("spec").cloned().filter(Value::is_object)) {
                Ok(Some(s)) => {
                    if self.trust.as_ref().is_some()
                        && self.spec_id() != text(&s, "spec_id")
                        && self.spec.is_some()
                    {
                        self.trust = None;
                    }
                    self.set_spec(s);
                }
                Ok(None) => self.fresh(),
                Err(e) => self.load_error = Some(e),
            },
            Key2::Traces | Key2::Trace | Key2::History | Key2::Templates => {
                self.side_data = Some(r);
            }
            Key2::Restore => match r.map(|d| d.get("spec").cloned().filter(Value::is_object)) {
                Ok(Some(s)) => {
                    self.set_spec(s);
                    toast(
                        ctx,
                        Good,
                        "Revision restored",
                        "Saved as a new revision; nothing is lost.",
                    );
                    self.open_side(ctx, Side::History);
                }
                Ok(None) | Err(_) => toast(
                    ctx,
                    Danger,
                    "Restore failed",
                    "That revision could not be restored.",
                ),
            },
            Key2::TemplateUse => match r {
                Ok(d) => {
                    if let Some(s) = d.get("spec").cloned().filter(Value::is_object) {
                        self.set_spec(s);
                    }
                    // `gatedAgentImport` answers `trustLabel` and `reason`; no label is untrusted.
                    let label = Some(text(&d, "trustLabel"))
                        .filter(|l| !l.is_empty())
                        .unwrap_or("untrusted");
                    self.trust = (label != "trusted")
                        .then(|| (label.to_owned(), text(&d, "reason").to_owned()));
                    self.side = Side::None;
                    toast(ctx, Good, "Template loaded", "Review it before running.");
                }
                Err(e) => toast(ctx, Danger, "Template failed", e),
            },
            // A reply for an earlier run, or for an agent no longer shown, is dropped.
            Key2::Run(seq) if seq == self.run_seq => self.run_out = Some(r),
            Key2::Approve => match r {
                Ok(_) => {
                    self.trust = None;
                    toast(
                        ctx,
                        Good,
                        "Agent approved",
                        "Marked trusted after your review.",
                    );
                }
                Err(e) => toast(ctx, Danger, "Couldn't approve", e),
            },
            _ => {}
        }
    }

    /// Replies that only report an outcome.
    fn land_toast(&mut self, ctx: &AreaCtx<'_>, key: Key2, r: Result<Value, String>) {
        use ToastTone::{Danger, Ok as Good};
        let name = self
            .spec
            .as_ref()
            .map(|s| text(s, "name").to_owned())
            .unwrap_or_default();
        match key {
            Key2::Save | Key2::ScheduleSave => match r {
                Ok(d) if d.get("saved").and_then(Value::as_bool) == Some(true) => {
                    toast(ctx, Good, "Agent saved", format!("\"{name}\""));
                    if key == Key2::ScheduleSave
                        && let Some(body) = self.sched_pending.take()
                    {
                        self.post(ctx, Key2::Automation, "/api/automations", &body);
                    }
                }
                Ok(d) => {
                    self.drop_schedule(key);
                    let why = list(&d, "errors").first().and_then(Value::as_str);
                    toast(
                        ctx,
                        Danger,
                        "Save failed",
                        why.unwrap_or("The server refused the spec."),
                    );
                }
                Err(e) => {
                    self.drop_schedule(key);
                    toast(ctx, Danger, "Save failed", e);
                }
            },
            Key2::Export => export_toast(ctx, r),
            Key2::Share | Key2::N8n => {
                let what = if key == Key2::Share {
                    "Share"
                } else {
                    "n8n export"
                };
                match r {
                    // Deliberate: the bundle is not written to a picked file here (no save dialog
                    // in the area); the engine's reply is reported as is.
                    Ok(_) => toast(
                        ctx,
                        Good,
                        &format!("{what} ready"),
                        "The engine packaged it. Saving to a file arrives with the desktop file dialog.",
                    ),
                    Err(e) => toast(ctx, Danger, &format!("{what} failed"), e),
                }
            }
            Key2::N8nPush => match r {
                Ok(_) => toast(ctx, Good, "Pushed to n8n", format!("\"{name}\"")),
                Err(e) => toast(ctx, Danger, "Push to n8n failed", e),
            },
            Key2::Automation => match r {
                Ok(d) => {
                    let cad = d.get("cadence").cloned().unwrap_or_default();
                    let when = if text(&cad, "kind") == "interval" {
                        format!(
                            "every {} min",
                            cad.get("everyMin").and_then(Value::as_i64).unwrap_or(0)
                        )
                    } else {
                        format!("daily at {}", text(&cad, "hhmm"))
                    };
                    toast(
                        ctx,
                        Good,
                        "Schedule created (disarmed)",
                        format!("\"{name}\" {when}. Arm it in the Goal panel's Automations."),
                    );
                }
                Err(_) => toast(
                    ctx,
                    Danger,
                    "Couldn't create the schedule",
                    if self.sched_cadence == Cadence::Daily {
                        "Use HH:MM (24h), e.g. 09:30."
                    } else {
                        "Interval must be a number of minutes, 1 or more."
                    },
                ),
            },
            Key2::Whitelist => match r {
                Ok(d) => toast(
                    ctx,
                    Good,
                    "Connection approved",
                    format!(
                        "{} added to this workspace's network whitelist.",
                        text(&d, "pattern")
                    ),
                ),
                Err(_) => toast(
                    ctx,
                    Danger,
                    "Couldn't approve",
                    "The host pattern was rejected.",
                ),
            },
            _ => {}
        }
    }

    /// Shows another agent: an earlier run's result no longer applies to it.
    fn set_spec(&mut self, s: Value) {
        self.run_seq += 1;
        self.run_out = None;
        self.baseline = Some(s.clone());
        self.spec = Some(s);
    }

    /// `markAbDirty`: an edit since last frame moves `updated_at`, which names the revision a
    /// save writes, so two saves with an edit between keep both versions.
    fn touch(&mut self) {
        let Some(sp) = self.spec.as_mut() else { return };
        if self.baseline.as_ref() == Some(sp) {
            return;
        }
        let before = sp.get("updated_at").and_then(Value::as_i64).unwrap_or(0);
        sp["updated_at"] = json!(now_ms().max(before + 1));
        self.baseline = Some(sp.clone());
    }

    fn fresh(&mut self) {
        self.nonce += 1;
        let s = spec::new_spec("New agent", now_ms(), self.nonce);
        self.set_spec(s);
    }

    fn open_side(&mut self, ctx: &AreaCtx<'_>, side: Side) {
        if self.side == side && side != Side::History {
            self.side = Side::None;
            return;
        }
        self.side_data = None;
        let id = enc(&self.spec_id());
        match side {
            Side::Runs => self.call(
                ctx,
                Key2::Traces,
                EngineCall::get(format!("/api/agent/traces?spec={id}")),
            ),
            Side::History => self.call(
                ctx,
                Key2::History,
                EngineCall::get(format!("/api/agent/history?id={id}")),
            ),
            Side::Templates => self.call(
                ctx,
                Key2::Templates,
                EngineCall::get("/api/agent/templates"),
            ),
            Side::Run => {
                if let Some(e) = self.errors_now() {
                    toast(ctx, ToastTone::Danger, "Can't run yet", e);
                    return;
                }
            }
            Side::Schedule => {
                let desc = self
                    .spec
                    .as_ref()
                    .map(|s| text(s, "description").trim().to_owned())
                    .unwrap_or_default();
                self.sched_task = if desc.is_empty() {
                    "Run the workflow.".into()
                } else {
                    format!("Run the workflow: {desc}")
                };
                "60".clone_into(&mut self.sched_value);
            }
            _ => {}
        }
        self.side = side;
    }

    /// Refreshes the errors banner; the first error, if any.
    fn errors_now(&mut self) -> Option<String> {
        self.errors = self
            .spec
            .as_ref()
            .map(spec::save_errors)
            .unwrap_or_default();
        self.errors.first().cloned()
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, act: Act) {
        let Some(s) = self.spec.clone() else { return };
        let body = json!({ "spec": s });
        match act {
            Act::Add(kind) => {
                let id = self.id("n");
                if let Some(sp) = self.spec.as_mut() {
                    let id = spec::add_node(sp, kind, id);
                    self.side = Side::Node(id);
                }
            }
            Act::Connect => {
                self.connect = if self.connect == Connect::Off {
                    Connect::PickFirst
                } else {
                    Connect::Off
                };
            }
            Act::Validate => {
                if self.errors_now().is_none() {
                    toast(ctx, ToastTone::Ok, "Workflow is valid", "No issues to fix.");
                }
            }
            Act::Save | Act::Export => match self.errors_now() {
                Some(e) => toast(
                    ctx,
                    ToastTone::Danger,
                    if act == Act::Save {
                        "Can't save yet"
                    } else {
                        "Can't export yet"
                    },
                    e,
                ),
                None if act == Act::Save => self.post(ctx, Key2::Save, "/api/agent", &body),
                None => self.post(
                    ctx,
                    Key2::Export,
                    "/api/agent/export",
                    &json!({ "spec": s, "target": "electron" }),
                ),
            },
            Act::Share => self.post(ctx, Key2::Share, "/api/agent/share", &body),
            Act::N8n => self.post(ctx, Key2::N8n, "/api/agent/n8n-export", &body),
            Act::N8nPush => self.post(ctx, Key2::N8nPush, "/api/agent/n8n-push", &body),
            Act::Side(side) => self.open_side(ctx, side),
        }
    }

    /// Draws the panel (`.ab-panel`) over the window's right side; Esc (with no flyout open) or its close
    /// button puts it away.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.repaint = Some(ui.ctx().clone());
        self.touch();
        self.land(ctx);
        if !self.asked {
            self.asked = true;
            self.call(ctx, Key2::List, EngineCall::get("/api/agent"));
        }
        // A dropdown closes itself on Esc, and a focused text field takes Esc to drop focus, so
        // neither may also close a layer here.
        let esc = !egui::Popup::is_any_open(ui.ctx())
            && !self.text_focus
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        // egui drops focus at the start of the frame Esc arrives in, so read last frame's.
        self.text_focus = ui.ctx().text_edit_focused();
        if esc {
            if self.more_open {
                self.more_open = false;
            } else if self.side != Side::None {
                self.side = Side::None;
            } else {
                self.shown = Shown::Closing;
                return;
            }
        }
        let rect = panel_rect(ui.ctx().content_rect());
        egui::Area::new(egui::Id::unique("agent-builder"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ui.ctx(), |ui| {
                let l = look(ui.ctx());
                ui.set_min_size(rect.size());
                ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                // Nothing under the panel takes a press meant for it.
                ui.interact(rect, ui.scope_id().with("ground"), Sense::click());
                ui.painter().rect_filled(rect, 0.0, l.bg_1);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let head = rect.with_max_y(rect.top() + HEAD_H);
                self.head(ui, ctx, head);
                let body = rect.with_min_y(head.bottom());
                let body = egui::UiBuilder::new().id_salt("ab-body").max_rect(body);
                ui.scope_builder(body, |ui| self.body(ui, ctx));
                let line = rect.with_max_x(rect.left() + 1.0);
                ui.painter().rect_filled(line, 0.0, l.line_soft);
            });
    }

    /// `.set-head`: the title and the toolbar.
    fn head(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, head: Rect) {
        const TITLE: TypeStyle = TypeStyle::new(14.0).weight(600.0);
        let l = look(ui.ctx());
        hairline(
            ui.painter(),
            head.with_min_y(head.bottom() - 1.0),
            l.line_soft,
        );
        let inner = head.shrink2(vec2(16.0, 0.0));
        let title = line_in(ui, inner, TITLE, "Agent Builder", l.txt);
        if self.spec.is_some() {
            let tools = inner.with_min_x(title.rect.right() + 12.0);
            self.toolbar(ui, ctx, tools);
        }
    }

    /// Everything under the head: the banners, the canvas, the flyout.
    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        if self.spec.is_none() {
            egui::Frame::new()
                .inner_margin(Margin::same(16))
                .show(ui, |ui| match &self.load_error {
                    Some(e) => {
                        let why = format!("Couldn't load your agents: {e}");
                        NOTE.label(ui, &why, l.red_txt);
                        ui.add_space(10.0);
                        if button(ui, &l.builder_button, "Start a new agent").clicked() {
                            self.fresh();
                        }
                    }
                    None => {
                        NOTE.label(ui, "Loading your agents...", l.txt_3);
                    }
                });
            return;
        }
        self.banners(ui, ctx);
        let main = ui.available_rect_before_wrap();
        let canvas = if self.side == Side::None {
            main
        } else {
            let side = main.with_min_x(main.right() - SIDE_W);
            let line = side.with_max_x(side.left() + 1.0);
            ui.painter().rect_filled(line, 0.0, l.line);
            let b = egui::UiBuilder::new()
                .id_salt("ab-side")
                .max_rect(side.with_min_x(line.right()));
            ui.scope_builder(b, |ui| {
                ScrollArea::vertical()
                    .id_salt("ab-side")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        lucid_ui_kit::clip::report_clip(ui);
                        egui::Frame::new()
                            .inner_margin(Margin::same(12))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing = vec2(8.0, 10.0);
                                self.side_ui(ui, ctx);
                            });
                    });
            });
            main.with_max_x(side.left())
        };
        let b = egui::UiBuilder::new().id_salt("ab-canvas").max_rect(canvas);
        ui.scope_builder(b, |ui| self.canvas(ui, canvas));
    }

    /// The trust banner and the errors banner.
    fn banners(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        const LABEL: TypeStyle = MICRO.weight(700.0).spacing(0.63).upper();
        let l = look(ui.ctx());
        if let Some((label, why)) = self.trust.clone() {
            let (tone, ink, dim) = match label.as_str() {
                "quarantined" => (l.red, l.red_txt, l.red_dim),
                "suspicious" => (l.amber, l.amber_txt, l.amber_dim),
                _ => (l.blue, l.blue_txt, l.blue_dim),
            };
            let held = label == "quarantined";
            banner(ui, dim, mix(tone, 0.45, l.line), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 9.0;
                    let ask = "Approve after review";
                    let w = part_button_width(ui, &l.builder_button, ask, None);
                    line(ui, LABEL, &label, ink, "");
                    let room = ui.available_width() - if held { 0.0 } else { w + 9.0 };
                    let size = vec2(room.max(40.0), NOTE.line_px());
                    let (at, _) = ui.allocate_exact_size(size, Sense::hover());
                    line_in(ui, at, NOTE, &why, l.txt_2).on_hover_text(&why);
                    if !held {
                        let b = tooltip(button(ui, &l.builder_button, ask), "Approve|Mark this agent trusted so it can run. Only approve after reviewing every step, tool, connection, and credential it declares.");
                        if b.clicked() {
                            let id = self.spec_id();
                            self.post(ctx, Key2::Approve, "/api/agent/trust", &json!({ "id": id }));
                        }
                    }
                });
            });
        }
        if !self.errors.is_empty() {
            let n = self.errors.len();
            let msg = format!(
                "{n} issue{} to fix before saving: {}",
                if n > 1 { "s" } else { "" },
                self.errors.join("; ")
            );
            let (fill, edge) = (mix(l.red, 0.16, l.bg_1), mix(l.red, 0.45, l.line));
            banner(ui, fill, edge, |ui| {
                line(ui, NOTE, &msg, l.red_txt, &msg);
            });
        }
    }

    /// The Tools flyout (`toolChipsHtml`).
    fn tools_side(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        chip(ui, "Tool allow-list", None);
        note(
            ui,
            "The agent may ONLY call tools on this list. Every other tool call is denied at run time by its compiled allow-list and LUCID's security gate. Remove a tool to block it.",
        );
        let Some(sp) = self.spec.as_mut() else { return };
        let tools: Vec<String> = spec::tools(sp).into_iter().map(str::to_owned).collect();
        if tools.is_empty() {
            note(
                ui,
                "No tools allow-listed. This agent cannot call any tools.",
            );
        }
        let mut cut = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
            ui.horizontal_wrapped(|ui| {
                for t in &tools {
                    let uses = list(sp, "nodes")
                        .iter()
                        .filter(|n| text(n, "kind") == "tool" && text(n, "tool") == t)
                        .count();
                    if tool_chip(ui, t, uses) {
                        cut = Some(t.clone());
                    }
                }
            });
        });
        if let Some(t) = cut {
            let n = spec::remove_tool(sp, &t);
            let desc = if n > 0 {
                format!(
                    "Removed from the allow-list. {n} step{} still reference it. Fix or delete {} (or re-add the tool) before saving.",
                    if n > 1 { "s" } else { "" },
                    if n > 1 { "them" } else { "it" }
                )
            } else {
                "Removed from the allow-list. This agent can no longer call it.".into()
            };
            let tone = if n > 0 {
                ToastTone::Warn
            } else {
                ToastTone::Ok
            };
            toast(ctx, tone, &format!("{t} blocked"), desc);
        }
        let addable: Vec<&(&str, &str)> = spec::TOOL_CATALOG
            .iter()
            .filter(|x| !tools.iter().any(|t| t == x.0))
            .collect();
        if !addable.is_empty() {
            // Deliberate: MCP tools (`/api/agent/tools`) are not listed yet; omp tools only.
            let shown = "Add a tool to the allow-list...";
            let cb = select(ui, "ab-tool-add", shown, |ui| {
                MICRO.label(ui, "omp tools", l.txt_3);
                for (name, desc) in addable {
                    if tooltip(ui.selectable_label(false, *name), desc).clicked() {
                        spec::add_tool(sp, name);
                    }
                }
            });
            named(ui, &cb, "Add a tool to the allow-list");
        }
    }

    /// The run reply: output, refusal, error or the approval card (`renderAbRunReply`).
    fn run_result(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        let Some(out) = self.run_out.clone() else {
            return;
        };
        let failed = |ui: &mut Ui, why: String| {
            NOTE.line(1.5).label(ui, &why, l.red_txt);
        };
        match out {
            Ok(d) if d.get("paused").is_some_and(Value::is_object) => {
                let pz = &d["paused"];
                surface(ui, &l.builder_ask, &l.builder_ask.rest, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 9.0;
                    let head = format!("Waiting for your approval: {}", text(pz, "label"));
                    line(ui, NOTE.weight(600.0), &head, l.txt, &head);
                    let so_far = text(pz, "outputSoFar").trim();
                    if !so_far.is_empty() {
                        output(ui, so_far, 200.0);
                    }
                    let run_id = text(pz, "runId").to_owned();
                    ui.horizontal(|ui| {
                        for (label, approve, tip) in [
                            (
                                "Approve and continue",
                                true,
                                "Approve|Continue the workflow past this checkpoint",
                            ),
                            (
                                "Deny and stop",
                                false,
                                "Deny|Stop the workflow here. The remaining steps never run",
                            ),
                        ] {
                            let part = if approve {
                                &l.builder_ok
                            } else {
                                &l.builder_button
                            };
                            if tooltip(button(ui, part, label), tip).clicked() {
                                // The card goes at once: the engine reuses the run id for the
                                // next checkpoint, so a second press would answer an unseen one.
                                self.run_out = None;
                                self.post(
                                    ctx,
                                    Key2::Run(self.run_seq),
                                    "/api/agent/run/approve",
                                    &json!({ "runId": run_id, "approve": approve }),
                                );
                            }
                        }
                    });
                });
            }
            Ok(d) if d.get("blocked").and_then(Value::as_bool) == Some(true) => {
                failed(ui, format!("Blocked: {}", text(&d, "reason")));
            }
            Ok(d) if !text(&d, "error").is_empty() => {
                failed(ui, format!("Error: {}", text(&d, "error")));
            }
            Ok(d) => {
                let o = text(&d, "output");
                let o = if o.is_empty() {
                    "(the agent produced no output)"
                } else {
                    o
                };
                output(ui, o, 340.0);
            }
            Err(e) => failed(ui, format!("Error: {e}")),
        }
    }

    /// `.ab-tools`: what fits stands at the right end of `room`, the rest is in More.
    fn toolbar(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, room: Rect) {
        const GAP: f32 = 6.0;
        let l = look(ui.ctx());
        let items = toolbar_items();
        let look_of = |act: &Act| match act {
            Act::Add(_) => &l.builder_add,
            Act::Save => &l.builder_ok,
            _ => &l.builder_button,
        };
        let on_run = |act: &Act| (*act == Act::Side(Side::Run)).then_some(Vec2::RIGHT);
        let widths: Vec<f32> = items
            .iter()
            .map(|it| part_button_width(ui, look_of(&it.act), it.label, on_run(&it.act)))
            .collect();
        let pinned: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| matches!(it.act, Act::Save | Act::Side(Side::Run)))
            .map(|(i, _)| i)
            .collect();
        let more_w = part_button_width(ui, &l.builder_button, "More", Some(Vec2::DOWN));
        let out = spec::ab_overflow(&widths, room.width(), more_w, GAP, &pinned);
        let used: f32 = widths
            .iter()
            .enumerate()
            .filter(|(i, _)| !out.contains(i))
            .map(|(_, w)| w + GAP)
            .sum();
        let used = used + if out.is_empty() { -GAP } else { more_w };
        let row = room.with_min_x((room.right() - used).max(room.left()));
        let mut picked = None;
        skin::at(ui, row, "tools", |ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (i, it) in items.iter().enumerate().filter(|(i, _)| !out.contains(i)) {
                let on = (it.act == Act::Connect && self.connect != Connect::Off)
                    || matches!(&it.act, Act::Side(s) if *s == self.side);
                let r = part_button(
                    ui,
                    look_of(&it.act),
                    (it.label, it.label),
                    None,
                    on_run(&it.act),
                    if on { Chosen::Yes } else { Chosen::No },
                );
                if tooltip(r, it.tip).clicked() {
                    picked = Some(i);
                }
            }
            if !out.is_empty() {
                picked = picked.or(self.more(ui, &items, &out));
            }
        });
        if let Some(i) = picked {
            self.act(ctx, items[i].act.clone());
        }
    }

    /// The More button and its menu (`.markup-pop.ab-more`); the item picked.
    fn more(&mut self, ui: &mut Ui, items: &[Item], out: &[usize]) -> Option<usize> {
        let l = look(ui.ctx());
        let on = if self.more_open {
            Chosen::Yes
        } else {
            Chosen::No
        };
        let arrow = Some(Vec2::DOWN);
        let r = part_button(ui, &l.builder_button, ("More", "More"), None, arrow, on);
        let r = tooltip(r, "More actions");
        if r.clicked() {
            self.more_open = !self.more_open;
        }
        let mut picked = None;
        let mut open = self.more_open;
        let width = out
            .iter()
            .map(|i| part_button_width(ui, &l.builder_button, items[*i].label, None))
            .fold(178.0, f32::max);
        lucid_ui_kit::widgets::Popover::new("ab-more")
            .width(width + 12.0)
            .padding(5)
            .show(ui.ctx(), r.rect, &mut open, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let from = ui.cursor().min;
                for &i in out {
                    let on = matches!(&items[i].act, Act::Side(s) if *s == self.side);
                    let r = more_row(ui, &l.builder_button, items[i].label, on);
                    if tooltip(r, items[i].tip).clicked() {
                        picked = Some(i);
                    }
                }
                let all = Rect::from_min_max(from, ui.min_rect().max);
                lucid_ui_kit::clip::report_tight(ui.ctx(), all, 2.0);
            });
        self.more_open = open && picked.is_none();
        picked
    }

    /// The workflow over `rect`, the workflow's name in its corner.
    fn canvas(&mut self, ui: &mut Ui, rect: Rect) {
        let l = look(ui.ctx());
        let Some(sp) = self.spec.as_mut() else { return };
        let all = list(sp, "nodes");
        let index = |id: &str| all.iter().position(|n| text(n, "id") == id);
        let edges = list(sp, "edges");
        let springs: Vec<(usize, usize)> = edges
            .iter()
            .filter_map(|e| Some((index(text(e, "from"))?, index(text(e, "to"))?)))
            .collect();
        let picked = match &self.connect {
            Connect::From(id) => index(id),
            _ => None,
        };
        let nodes: Vec<graph::Node<'_>> = all
            .iter()
            .map(|n| {
                let id = text(n, "id");
                let next: Vec<String> = edges
                    .iter()
                    .filter(|e| text(e, "from") == id)
                    .map(|e| {
                        let to =
                            index(text(e, "to")).map_or(text(e, "to"), |i| text(&all[i], "label"));
                        format!("{} \u{bb} {to}", spec::edge_label(e))
                    })
                    .collect();
                graph::Node {
                    id,
                    label: text(n, "label"),
                    kind: text(n, "kind"),
                    next: next.join("\n"),
                    on: matches!(&self.side, Side::Node(s) if s == id)
                        || matches!(&self.connect, Connect::From(s) if s == id),
                }
            })
            .collect();
        let clicked = self.graph.ui(ui, rect, &nodes, &springs, picked);
        // Not in the original, whose rail button closes the panel.
        let close = Rect::from_min_size(
            rect.right_top() + vec2(-12.0 - 26.0, 14.0),
            Vec2::splat(26.0),
        );
        skin::at(ui, close, "close", |ui| {
            let button = IconBtn {
                part: &l.sheet_close,
                icon: ("close", 13.0),
                name: "Back to the Fleet grid",
                tip: "Close|The Agent Builder keeps this workflow until you close LUCID",
                ink: None,
            };
            if button.sized(ui, close.size()).clicked() {
                self.shown = Shown::Closing;
            }
        });
        // Nor is this: it names a workflow only in the chat.
        let corner = Rect::from_min_size(
            rect.min + Vec2::splat(12.0),
            vec2((rect.width() - 24.0 - 26.0 - 8.0).min(220.0), 80.0),
        );
        let hint = match &self.connect {
            Connect::Off => None,
            Connect::PickFirst => Some("Connect mode: pick the step to connect from."),
            Connect::From(_) => Some("Connect mode: now pick the next step."),
        };
        ui.scope_builder(egui::UiBuilder::new().max_rect(corner), |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let mut n = text(sp, "name").to_owned();
            let field = TextInput::new(&mut n, "Agent name").part(&l.builder_input);
            // Beside an open flyout in a narrow window there is no room for it.
            if corner.width() > 90.0 && ui.add(field).changed() {
                sp["name"] = json!(n);
            }
            if let Some(hint) = hint {
                SMALL.label(ui, hint, l.accent_2);
            }
        });
        if let Some(id) = clicked {
            match std::mem::take(&mut self.connect) {
                Connect::Off => self.side = Side::Node(id),
                Connect::PickFirst => self.connect = Connect::From(id),
                Connect::From(from) => {
                    self.connect = Connect::PickFirst;
                    if from != id {
                        self.nonce += 1;
                        let eid = format!("e_{:x}{:x}", now_ms(), self.nonce);
                        spec::add_edge(sp, &from, &id, &eid);
                    }
                }
            }
        }
    }

    fn side_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        match self.side.clone() {
            Side::None => {}
            Side::Node(id) => self.node_editor(ui, &id),
            Side::Tools => self.tools_side(ui, ctx),
            Side::Runs | Side::History | Side::Templates => {
                let (title, key, empty) = match self.side {
                    Side::Runs => (
                        "Recent runs",
                        "traces",
                        "No runs yet. Use Run and the trace lands here.",
                    ),
                    Side::History => (
                        "Revision history",
                        "revisions",
                        "No revisions yet. Every save snapshots one (the newest 20 are kept).",
                    ),
                    _ => (
                        "Starter templates",
                        "templates",
                        "No templates found in this build.",
                    ),
                };
                chip(ui, title, None);
                if self.side == Side::Templates {
                    note(
                        ui,
                        "Templates are scanned and held for your review exactly like any imported agent, then they're yours to edit.",
                    );
                }
                match self.side_data.clone() {
                    None => {
                        note(ui, "Loading...");
                    }
                    Some(Err(e)) => {
                        NOTE.label(ui, &e, l.red_txt);
                    }
                    Some(Ok(d)) if list(&d, key).is_empty() => {
                        note(ui, empty);
                    }
                    Some(Ok(d)) => {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for row in list(&d, key) {
                            self.side_row(ui, ctx, row);
                        }
                    }
                }
            }
            Side::Trace => {
                if button(ui, &l.builder_button, "\u{ab} Runs").clicked() {
                    self.open_side(ctx, Side::Runs);
                    return;
                }
                match self.side_data.clone() {
                    None => {
                        note(ui, "Loading...");
                    }
                    Some(Ok(d)) if d.get("trace").is_some_and(Value::is_object) => {
                        trace_ui(ui, &d["trace"]);
                    }
                    Some(_) => {
                        note(
                            ui,
                            "Trace unavailable. The run's trace is missing or could not be read.",
                        );
                    }
                }
            }
            Side::Schedule => self.schedule_side(ui, ctx),
            Side::Secrets => self.secrets_side(ui, ctx),
            Side::Run => self.run_side(ui, ctx),
        }
    }

    /// `.ab-runrow`: a run, a revision or a template.
    fn side_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, row: &Value) {
        let l = look(ui.ctx());
        let when = |k: &str| schedule::fmt_when(row.get(k).and_then(Value::as_i64).unwrap_or(0));
        let num = |k: &str| row.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let plural = |n: f64, w: &str| {
            format!(
                "{n} {w}{}",
                if (n - 1.0).abs() < f64::EPSILON {
                    ""
                } else {
                    "s"
                }
            )
        };
        let part = &l.builder_row;
        match self.side {
            Side::Runs => {
                let fin = num("finished_at");
                let dur = if fin > 0.0 {
                    let s = ((fin - num("started_at")) / 1000.0).round().max(1.0);
                    format!("{s}s")
                } else {
                    "-".into()
                };
                let size = vec2(ui.available_width(), part.outer_height(NOTE.line_px()));
                let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                let words = format!(
                    "{} · {} · {dur}",
                    when("started_at"),
                    plural(num("steps"), "step")
                );
                let status = text(row, "status");
                r.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, format!("{status}, {words}"))
                });
                lucid_ui_kit::parts::paint_part(ui, rect, &r, part, Chosen::No);
                let inner = rect - part.margin();
                let ink = status_ink(ui, status);
                let first = line_in(ui, inner, MICRO.weight(700.0), status, ink);
                let rest = inner.with_min_x(first.rect.right() + 8.0);
                line_in(ui, rest, NOTE, &words, l.txt_2).on_hover_text(&words);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    let id = enc(text(row, "run_id"));
                    self.side = Side::Trace;
                    self.side_data = None;
                    let call = EngineCall::get(format!("/api/agent/trace?id={id}"));
                    self.call(ctx, Key2::Trace, call);
                }
            }
            Side::History => {
                let ts = num("updated_at");
                let words = format!(
                    "{} · {} · {} / {}",
                    when("updated_at"),
                    text(row, "name"),
                    plural(num("nodes"), "node"),
                    plural(num("edges"), "edge")
                );
                let tip = "Restore this revision as the current spec (the restore itself is versioned; nothing is lost)";
                let lines = [(NOTE, words.as_str(), l.txt_2)];
                if side_card(ui, part, &lines, ("Restore", tip)) {
                    let id = self.spec_id();
                    self.post(
                        ctx,
                        Key2::Restore,
                        "/api/agent/history/restore",
                        &json!({ "id": id, "ts": ts }),
                    );
                }
            }
            _ => {
                let tools: Vec<&str> = list(row, "tools")
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                let tools = if tools.is_empty() {
                    "none".to_owned()
                } else {
                    tools.join(", ")
                };
                let foot = format!("{} steps · tools: {tools}", num("steps"));
                let lines = [
                    (NOTE.weight(600.0), text(row, "name"), l.txt),
                    (SMALL, text(row, "description"), l.txt_3),
                    (CAPTION, foot.as_str(), l.txt_4),
                ];
                if side_card(ui, part, &lines, ("Use", "")) {
                    let file = text(row, "file").to_owned();
                    self.post(
                        ctx,
                        Key2::TemplateUse,
                        "/api/agent/template-use",
                        &json!({ "file": file }),
                    );
                }
            }
        }
    }

    /// `nodeEditorHtml`: the step pressed.
    fn node_editor(&mut self, ui: &mut Ui, id: &str) {
        let l = look(ui.ctx());
        let timeout_edit = &mut self.timeout_edit;
        let Some(sp) = self.spec.as_mut() else { return };
        let tools: Vec<String> = spec::tools(sp).into_iter().map(str::to_owned).collect();
        let edges = list(sp, "edges").to_vec();
        let labels: Vec<(String, String)> = list(sp, "nodes")
            .iter()
            .map(|n| (text(n, "id").to_owned(), text(n, "label").to_owned()))
            .collect();
        let mut add_tool = None;
        let mut edge_labels: Vec<(String, String)> = Vec::new();
        let Some(n) = spec::node_mut(sp, id) else {
            note(ui, "That step was removed.");
            return;
        };
        let kind = text(n, "kind").to_owned();
        let tint = match kind.as_str() {
            "prompt" => Some((l.cyan, 0.22)),
            "tool" => Some((l.accent, 0.24)),
            "subagent" => Some((l.amber, 0.22)),
            "approval" => Some((l.green, 0.20)),
            _ => None,
        };
        chip(ui, spec::kind_label(&kind), tint);
        let edit = |ui: &mut Ui, n: &mut Value, key: &str, name: &str, multi: bool| {
            let mut v = text(n, key).to_owned();
            let r = field(ui, name, |ui| {
                if multi {
                    area_in(ui, &l.builder_input, &mut v, (name, ""), AREA)
                } else {
                    ui.add(TextInput::new(&mut v, name).part(&l.builder_input))
                }
            });
            if r.changed() {
                n[key] = json!(v);
            }
        };
        edit(ui, n, "label", "Label", false);
        match kind.as_str() {
            "prompt" => edit(ui, n, "prompt", "Prompt", true),
            "subagent" => edit(ui, n, "subagentSpecId", "Sub-agent spec id", false),
            "tool" => add_tool = tool_picker(ui, n, &tools),
            "branch" => edge_labels = branch_choices(ui, id, &edges, &labels),
            _ => {}
        }
        if matches!(kind.as_str(), "prompt" | "tool" | "subagent") {
            let n = std::cell::RefCell::new(n);
            halves(
                ui,
                |ui| retries_field(ui, &mut n.borrow_mut()),
                |ui| timeout_field(ui, &mut n.borrow_mut(), id, timeout_edit),
            );
        }
        let delete = part_button(
            ui,
            &l.builder_delete,
            ("Delete node", "Delete node"),
            None,
            None,
            Chosen::No,
        );
        let delete = tooltip(delete, "Remove this node and its edges").clicked();
        if let Some(t) = add_tool {
            spec::add_tool(sp, &t);
        }
        if let Some(Value::Array(es)) = sp.get_mut("edges") {
            for (eid, v) in edge_labels {
                if let Some(e) = es.iter_mut().find(|e| text(e, "id") == eid) {
                    e["label"] = json!(v);
                }
            }
        }
        if delete {
            spec::delete_node(sp, id);
            self.side = Side::None;
        }
    }

    /// `schedulePanelHtml`: run the workflow on a cadence.
    fn schedule_side(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        let Some(sp) = self.spec.as_ref() else { return };
        let approval = list(sp, "nodes")
            .iter()
            .any(|n| text(n, "kind") == "approval");
        let blocked = match &self.trust {
            Some((label, _)) => Some(format!("This agent is {label}. Review and approve it before scheduling unattended runs.")),
            None if approval => Some("This workflow has human-approval checkpoints, so it can't run unattended: approval cards would go unanswered. Run it manually, or remove the checkpoints.".into()),
            None => spec::save_errors(sp).into_iter().next(),
        };
        let name = text(sp, "name").to_owned();
        let id = text(sp, "spec_id").to_owned();
        if let Some(why) = blocked {
            chip(ui, "Schedule", None);
            note(ui, &why);
            return;
        }
        chip(ui, &format!("Schedule \"{name}\""), None);
        let task = "Task each run";
        field(ui, task, |ui| {
            let text = &mut self.sched_task;
            area_in(ui, &l.builder_input, text, (task, ""), AREA)
        });
        let (cadence, value) = (&mut self.sched_cadence, &mut self.sched_value);
        halves(
            ui,
            |ui| {
                field(ui, "Cadence", |ui| {
                    let label = |c| match c {
                        Cadence::Daily => "Daily at HH:MM",
                        Cadence::Interval => "Every N minutes",
                    };
                    let r = select(ui, "ab-sched-kind", label(*cadence), |ui| {
                        for c in [Cadence::Interval, Cadence::Daily] {
                            ui.selectable_value(cadence, c, label(c));
                        }
                    });
                    named(ui, &r, "Cadence");
                });
            },
            |ui| {
                field(ui, "Value", |ui| {
                    ui.add(TextInput::new(value, "Value").part(&l.builder_input));
                });
            },
        );
        note(
            ui,
            "Runs only while LUCID is open, through the same gate, allow-list and trust checks as Run, and each run leaves a trace in Runs. Created DISARMED: arm it in the Goal panel's Automations list. If this agent is ever un-trusted, the schedule suspends itself.",
        );
        let create = "Create schedule (disarmed)";
        if wide_button(ui, &l.builder_ok, create).clicked() {
            let prompt = self.sched_task.trim().to_owned();
            if prompt.is_empty() {
                toast(
                    ctx,
                    ToastTone::Warn,
                    "Enter a task",
                    "What should each scheduled run do?",
                );
                return;
            }
            let v = self.sched_value.trim();
            // PORT-QUIRK: a non-number interval goes to the engine as null (`Math.round(NaN)`), which refuses it.
            let cadence = if self.sched_cadence == Cadence::Daily {
                json!({ "kind": "daily", "hhmm": v })
            } else {
                json!({ "kind": "interval", "everyMin": v.parse::<f64>().ok().map(f64::round) })
            };
            let body = json!({ "goal": format!("Run agent: {name}"), "cadence": cadence, "kind": "agent", "agentSpecId": id, "agentPrompt": prompt });
            // The automation runs the saved spec, so the one on screen is saved first and the
            // schedule is created only once that save succeeds.
            self.sched_pending = Some(body);
            let spec = self.spec.clone().unwrap_or_default();
            self.post(
                ctx,
                Key2::ScheduleSave,
                "/api/agent",
                &json!({ "spec": spec }),
            );
        }
    }

    /// `secretsPanelHtml`: the sites the agent may reach and the credentials it names.
    fn secrets_side(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        let Some(sp) = self.spec.clone() else { return };
        chip(ui, "Secrets & connections", None);
        note(
            ui,
            "Credentials are encrypted by your OS keystore and are NEVER given to the agent, the spec, or chat. The agent only sees the name.",
        );
        section(ui, "Connections");
        let egress: Vec<&str> = list(&sp, "egress")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if egress.is_empty() {
            note(ui, "No outbound connections declared.");
        }
        for host in egress {
            if side_card(ui, &l.builder_row, &[(NOTE, host, l.cyan)], ("Approve", "")) {
                self.post(ctx, Key2::Whitelist, "/api/whitelist", &json!({ "kind": "domain", "pattern": host, "zone": "external", "scope": "project" }));
            }
        }
        section(ui, "Credentials");
        let secrets = list(&sp, "secrets");
        if secrets.is_empty() {
            note(ui, "No credentials required.");
        }
        for s in secrets {
            surface(ui, &l.builder_secret, &l.builder_secret.rest, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    let kind = text(s, "kind");
                    let end = skin::text_width(ui, MICRO, kind) + 8.0;
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - end).max(40.0));
                        line(
                            ui,
                            NOTE.weight(600.0),
                            text(s, "name"),
                            l.txt,
                            text(s, "name"),
                        );
                    });
                    line(ui, MICRO, kind, l.txt_4, "");
                });
                for t in secret_notes(s) {
                    SMALL.line(1.45).label(ui, &t, l.txt_3);
                }
                // Deliberate: the vault is the shell's (credStore, not an engine route), so its
                // status and the paste field live in the Vault area this opens.
                let add = button(ui, &l.builder_button, "Add in the Vault");
                if tooltip(
                    add,
                    "Vault|Store the value in the encrypted vault, never in the agent",
                )
                .clicked()
                {
                    ctx.open(AreaId::Vault);
                }
            });
        }
    }

    /// `runPanelHtml`: give the agent a task and read what it said.
    fn run_side(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        chip(ui, "Run agent", None);
        let (task, hint) = ("Task for the agent", "e.g. What is the capital of France?");
        field(ui, task, |ui| {
            let text = &mut self.run_task;
            area_in(ui, &l.builder_input, text, (task, hint), AREA)
        });
        let running = self.busy.iter().any(|k| matches!(k, Key2::Run(_)));
        let run = ui.add_enabled_ui(!running, |ui| wide_button(ui, &l.builder_ok, "Run agent"));
        if tooltip(run.inner, "Run this agent on the task").clicked() {
            let task = self.run_task.trim().to_owned();
            if task.is_empty() {
                toast(
                    ctx,
                    ToastTone::Warn,
                    "Enter a task",
                    "Tell the agent what to do.",
                );
            } else if let Some(sp) = self.spec.clone() {
                self.run_out = None;
                // Deliberate: no model is sent; the engine runs its current model (the area has no
                // composer model state).
                self.post(
                    ctx,
                    Key2::Run(self.run_seq),
                    "/api/agent/run",
                    &json!({ "spec": sp, "prompt": task }),
                );
            }
        }
        if running {
            note(
                ui,
                if self.run_out.is_none() {
                    "Running the agent..."
                } else {
                    "Continuing..."
                },
            );
        }
        self.run_result(ui, ctx);
    }
}

/// `.set-head` with the toolbar in it, `.ab-side`, and what the shell keeps above and below the panel (its
/// title bar and status line).
const HEAD_H: f32 = 56.0;
const SIDE_W: f32 = 280.0;
/// `.ab-ta`: rows, least and most height.
const AREA: (usize, f32, f32) = (4, 70.0, 240.0);
const SHELL_TOP: f32 = 40.0;
const SHELL_FOOT: f32 = 30.0;

/// `.kg.ab-panel`: the window's right side, leaving the conversation its room (`--chat-reserve`).
fn panel_rect(window: Rect) -> Rect {
    let w = (window.width() - 679.0).clamp(360.0, 900.0);
    Rect::from_min_max(
        pos2(
            (window.right() - w).max(window.left()),
            window.top() + SHELL_TOP,
        ),
        window.max - vec2(0.0, SHELL_FOOT),
    )
}

fn button(ui: &mut Ui, part: &Part, label: &str) -> Response {
    part_button(ui, part, (label, label), None, None, Chosen::No)
}

/// A button over the whole column.
fn wide_button(ui: &mut Ui, part: &Part, label: &str) -> Response {
    let w = Some(ui.available_width());
    part_button(ui, part, (label, label), w, None, Chosen::No)
}

/// One row of the More menu: the button's look, its words at the left.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag, named where it is passed"
)]
fn more_row(ui: &mut Ui, part: &Part, label: &str, on: bool) -> Response {
    let size = vec2(ui.available_width(), part.outer_height(part.text.line_px()));
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
    let chosen = if on { Chosen::Yes } else { Chosen::No };
    let painted = lucid_ui_kit::parts::paint_part(ui, rect, &r, part, chosen);
    let inner = rect - part.margin();
    let g = part
        .text
        .one_line(ui.ctx(), label, painted.text, inner.width());
    let at = pos2(inner.left(), inner.center().y - g.size().y / 2.0);
    painted.painter.galley(at, g, painted.text);
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// `.ab-trust`, `.ab-errs`: a band under the head.
fn banner(ui: &mut Ui, fill: Color32, edge: Color32, add: impl FnOnce(&mut Ui)) {
    let margin = Margin {
        left: 12,
        right: 12,
        top: 0,
        bottom: 8,
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(6)
        .outer_margin(margin)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// `.ab-kind`: what the flyout is about, on a pill; `tint` is a color and its share of the ground.
fn chip(ui: &mut Ui, words: &str, tint: Option<(Color32, f32)>) {
    let l = look(ui.ctx());
    let style = CAPTION.spacing(0.22);
    let (fill, ink) = tint.map_or((l.bg_3, l.txt_2), |(c, share)| {
        (mix(c, share, l.bg_2), l.txt)
    });
    let room = ui.available_width();
    let w = (skin::text_width(ui, style, words) + 16.5).min(room);
    let size = vec2(w, style.line_px() + 4.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    line_in(ui, rect.shrink2(vec2(8.0, 0.0)), style, words, ink).on_hover_text(words);
}

/// `.ab-conn-note`.
fn note(ui: &mut Ui, words: &str) {
    SMALL.line(1.5).label(ui, words, look(ui.ctx()).txt_3);
}

/// `.ab-conn-sec`.
fn section(ui: &mut Ui, words: &str) {
    ui.add_space(4.0);
    let style = CAPTION.spacing(0.44).upper();
    style.label(ui, words, look(ui.ctx()).txt_4);
}

/// `.ab-fld`: a field under its name.
fn field<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        line(ui, SMALL, name, look(ui.ctx()).txt_3, "");
        add(ui)
    })
    .inner
}

/// `.ab-fld-row`: two fields side by side.
fn halves<A, B>(
    ui: &mut Ui,
    left: impl FnOnce(&mut Ui) -> A,
    right: impl FnOnce(&mut Ui) -> B,
) -> (A, B) {
    let w = (ui.available_width() - 8.0) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let col = |ui: &mut Ui| ui.set_width(w);
        let a = ui
            .vertical(|ui| {
                col(ui);
                left(ui)
            })
            .inner;
        let b = ui
            .vertical(|ui| {
                col(ui);
                right(ui)
            })
            .inner;
        (a, b)
    })
    .inner
}

/// A `<select>` over the column, as `.ab-in`.
fn select(ui: &mut Ui, salt: &str, shown: &str, add: impl FnOnce(&mut Ui)) -> Response {
    let part = &look(ui.ctx()).builder_input;
    let size = (ui.available_width(), part.outer_height(part.text.line_px()));
    skin::select(ui, salt, part, size, shown, add).response
}

/// `.ab-chip`: a tool the agent may call; true when its remove button was pressed.
fn tool_chip(ui: &mut Ui, tool: &str, uses: usize) -> bool {
    let l = look(ui.ctx());
    let count = (uses > 0).then(|| format!("{uses} step{}", if uses > 1 { "s" } else { "" }));
    let count_w = count
        .as_ref()
        .map_or(0.0, |c| skin::text_width(ui, MICRO, c) + 14.0 + 6.0);
    let h = NOTE.line_px() + 8.0;
    let room = ui.max_rect().width();
    let w = (skin::text_width(ui, NOTE, tool) + 10.0 + count_w + 6.0 + 21.0 + 5.0).min(room);
    let (rect, _) = ui.allocate_exact_size(vec2(w.ceil(), h), Sense::hover());
    let edge = Stroke::new(1.0, l.line);
    ui.painter()
        .rect(rect, h / 2.0, l.bg_1, edge, StrokeKind::Inside);
    let cut = Rect::from_center_size(
        pos2(rect.right() - 5.0 - 10.5, rect.center().y),
        vec2(21.0, 18.0),
    );
    let words = Rect::from_min_max(
        pos2(rect.left() + 10.0, rect.top()),
        pos2(cut.left() - 6.0 - count_w, rect.bottom()),
    );
    let desc = spec::TOOL_CATALOG
        .iter()
        .find(|x| x.0 == tool)
        .map_or("", |x| x.1);
    let name = line_in(ui, words, NOTE, tool, l.txt_2);
    if !desc.is_empty() {
        tooltip(name, desc);
    }
    if let Some(c) = count {
        let pill = Rect::from_min_max(
            pos2(words.right() + 6.0, rect.center().y - 8.0),
            pos2(cut.left() - 6.0, rect.center().y + 8.0),
        );
        ui.painter().rect_filled(pill, 8.0, l.bg_2);
        let r = line_in(ui, pill.shrink2(vec2(7.0, 0.0)), MICRO, &c, l.txt_4);
        let tip = format!("Used by {c}|Removing it blocks the call and flags the step");
        tooltip(r, &tip);
    }
    let r = ui.interact(cut, ui.scope_id().with(("cut", tool)), Sense::click());
    let name = format!("Remove {tool}: the agent will be BLOCKED from calling it");
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
    let ink = if r.hovered() { l.red } else { l.txt_3 };
    if r.hovered() {
        ui.painter().rect_filled(cut, 9.0, l.red_dim);
    }
    if r.has_focus() {
        let ring = Stroke::new(2.0, l.accent);
        ui.painter()
            .rect_stroke(cut, 9.0, ring, StrokeKind::Outside);
    }
    let mark = Rect::from_center_size(cut.center(), Vec2::splat(11.0));
    paint_icon(ui.painter(), mark, "close", ink);
    tooltip(r, &name).clicked()
}

/// A row with its lines at the left and one button at the right; true when that was pressed.
fn side_card(
    ui: &mut Ui,
    part: &Part,
    lines: &[(TypeStyle, &str, Color32)],
    (label, tip): (&str, &str),
) -> bool {
    let l = look(ui.ctx());
    let m = part.margin();
    let tall: f32 =
        lines.iter().map(|(s, ..)| s.line_px()).sum::<f32>() + 3.0 * small_count(lines.len() - 1);
    let b = &l.builder_button;
    let button_h = b.outer_height(b.text.line_px());
    let size = vec2(ui.available_width(), tall.max(button_h) + m.sum().y);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    part.rest.paint(ui.painter(), rect);
    let inner = rect - m;
    let w = part_button_width(ui, b, label, None);
    let spot = Rect::from_center_size(
        pos2(inner.right() - w / 2.0, inner.center().y),
        vec2(w, button_h),
    );
    let mut top = inner.center().y - tall / 2.0;
    for (style, words, ink) in lines {
        let row = Rect::from_min_max(
            pos2(inner.left(), top),
            pos2(spot.left() - 8.0, top + style.line_px()),
        );
        line_in(ui, row, *style, words, *ink).on_hover_text(*words);
        top = row.bottom() + 3.0;
    }
    let b = egui::UiBuilder::new()
        .id_salt(("card", rect.top().to_bits()))
        .max_rect(spot);
    let mut child = ui.new_child(b);
    let r = button(&mut child, &l.builder_button, label);
    if tip.is_empty() { r } else { tooltip(r, tip) }.clicked()
}

fn small_count(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

/// `.ab-run-out`: what a run said, at most `most` px high.
fn output(ui: &mut Ui, words: &str, most: f32) {
    let l = look(ui.ctx());
    surface(ui, &l.builder_out, &l.builder_out.rest, |ui| {
        ui.set_width(ui.available_width());
        ScrollArea::vertical()
            .id_salt("ab-out")
            .max_height(most)
            .auto_shrink([false, true])
            .show(ui, |ui| NOTE.line(1.55).label(ui, words, l.txt));
    });
}

/// The ink of a run's status.
fn status_ink(ui: &Ui, status: &str) -> Color32 {
    let l = look(ui.ctx());
    match status {
        "completed" => l.green_txt,
        "error" | "blocked" | "denied" => l.red_txt,
        _ => l.amber_txt,
    }
}

/// What a credential is for and how to get it.
fn secret_notes(s: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |t: &str| {
        if !t.is_empty() {
            out.push(t.to_owned());
        }
    };
    add(text(s, "purpose"));
    let pv = s.get("provisioning").cloned().unwrap_or_default();
    if let Some(pr) = pv.get("provider") {
        add(&format!(
            "Fetched just-in-time from {} ({}) when a run starts. Requires the enterprise KMS connector; no value is stored in LUCID.",
            text(pr, "kind"),
            text(pr, "ref")
        ));
    }
    add(text(&pv, "instructions"));
    if text(&pv, "method") == "jit-ticket" {
        let sys = pv
            .pointer("/ticket/system")
            .and_then(Value::as_str)
            .unwrap_or("your IT ticketing system");
        add(&format!(
            "Request a Just-In-Time token via {sys}, then paste the issued value below. It goes to the vault, never into the agent."
        ));
        if let Some(r) = pv.pointer("/ticket/rationale").and_then(Value::as_str) {
            add(&format!("Ticket rationale: {r}"));
        }
        if let Some(tpl) = pv.pointer("/ticket/template").and_then(Value::as_object) {
            for (k, v) in tpl {
                add(&format!("{k}: {}", v.as_str().unwrap_or("")));
            }
        }
    }
    out
}

/// `traceDetailHtml`: one run, step by step.
fn trace_ui(ui: &mut Ui, t: &Value) {
    let l = look(ui.ctx());
    let num = |k: &str| t.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let dur = if num("finished_at") > 0.0 {
        format!(
            "{}s",
            ((num("finished_at") - num("started_at")) / 1000.0)
                .round()
                .max(1.0)
        )
    } else {
        "still open".into()
    };
    let depth = list(t, "lineage").len();
    let status = text(t, "status");
    chip(ui, status, None);
    let mut meta = format!(
        "{} · {} · {dur} · model {}",
        text(t, "name"),
        schedule::fmt_when(t.get("started_at").and_then(Value::as_i64).unwrap_or(0)),
        text(t, "model")
    );
    if depth > 1 {
        meta.push_str(" · depth ");
        meta.push_str(&depth.to_string());
    }
    note(ui, &meta);
    let steps = list(t, "steps");
    if steps.is_empty() {
        note(ui, "no steps recorded");
    }
    ui.spacing_mut().item_spacing.y = 6.0;
    for s in steps {
        let ok = s.get("ok").and_then(Value::as_bool) == Some(true);
        let mut face = l.builder_row.rest.clone();
        if !ok {
            face.border.color = mix(l.red, 0.40, l.line);
        }
        surface(ui, &l.builder_row, &face, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
            ui.horizontal(|ui| {
                let (word, ink) = if ok { ("ok", l.green) } else { ("fail", l.red) };
                line(ui, NOTE, word, ink, "");
                let step = format!("{} {}", text(s, "kind"), text(s, "label"));
                line(ui, NOTE, &step, l.txt_2, &step);
            });
            let detail = text(s, "detail");
            if !detail.is_empty() {
                line(ui, SMALL, detail, l.txt_3, detail);
            }
        });
    }
    if !text(t, "final_output").is_empty() {
        output(ui, text(t, "final_output"), 340.0);
    }
}

/// A toolbar action.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Act {
    Add(&'static str),
    Connect,
    Validate,
    Save,
    Export,
    Share,
    N8n,
    N8nPush,
    Side(Side),
}

struct Item {
    label: &'static str,
    tip: &'static str,
    act: Act,
}

/// The toolbar, in `agentBuilderPanelHtml` order. Import is left out: it needs a file picker.
fn toolbar_items() -> Vec<Item> {
    let mut v: Vec<Item> = spec::NODE_KINDS
        .iter()
        .map(|(k, l)| Item {
            label: add_label(l),
            tip: "Add a node of this kind",
            act: Act::Add(k),
        })
        .collect();
    let rest = [
        (
            "Connect",
            "Connect mode|Pick one step, then another, to add a step edge; toggle off to select steps",
            Act::Connect,
        ),
        (
            "Tools",
            "Tools|Manage the tool allow-list. Remove a tool to BLOCK the agent from ever calling it",
            Act::Side(Side::Tools),
        ),
        (
            "Runs",
            "Runs|Recent executions of this agent: per-step trace, approvals, sub-agent hops",
            Act::Side(Side::Runs),
        ),
        (
            "Schedule",
            "Schedule|Run this agent on a cadence while LUCID is open. Only TRUSTED, approval-free agents run unattended; schedules are created disarmed",
            Act::Side(Side::Schedule),
        ),
        (
            "History",
            "History|The last 20 saved revisions of this agent. Restore any of them (the restore is itself a new revision)",
            Act::Side(Side::History),
        ),
        (
            "Templates",
            "Templates|Start from a curated example workflow. Templates go through the same scan and review as any import",
            Act::Side(Side::Templates),
        ),
        (
            "Validate",
            "Check the workflow is a valid DAG",
            Act::Validate,
        ),
        ("Save", "Validate and save this agent", Act::Save),
        (
            "Secrets & connections",
            "Secrets & connections|Add the API credentials this agent needs to the encrypted vault (never to the agent), and confirm the sites it may reach",
            Act::Side(Side::Secrets),
        ),
        (
            "Run",
            "Run|Give the agent a task and run it live inside LUCID (under the security gate and its tool allow-list)",
            Act::Side(Side::Run),
        ),
        (
            "Export",
            "Export|Compile and package this agent as a portable, tamper-evident bundle for the enterprise add-on",
            Act::Export,
        ),
        (
            "Share",
            "Share|A portable .lucid-agent.json another LUCID Agent IDE can import. Carries the workflow and credential NAMES, never credential values",
            Act::Share,
        ),
        (
            "n8n export",
            "Export for n8n|This workflow as an importable n8n workflow JSON",
            Act::N8n,
        ),
        (
            "n8n push",
            "Push to n8n|Send this workflow straight to your private hosted n8n instance. Requires the LUCID enterprise add-on's n8n connector",
            Act::N8nPush,
        ),
    ];
    v.extend(
        rest.into_iter()
            .map(|(label, tip, act)| Item { label, tip, act }),
    );
    v
}

fn add_label(l: &str) -> &'static str {
    match l {
        "Prompt" => "+ Prompt",
        "Tool" => "+ Tool",
        "Sub-agent" => "+ Sub-agent",
        "Approval" => "+ Approval",
        _ => "+ Branch",
    }
}

/// The Retries field; 0 leaves it out.
fn retries_field(ui: &mut Ui, n: &mut Value) {
    let l = look(ui.ctx());
    field(ui, "Retries (0 to 3)", |ui| {
        let part = &l.builder_input;
        let v = &mut ui.style_mut().visuals.widgets;
        for w in [&mut v.inactive, &mut v.hovered, &mut v.active] {
            w.weak_bg_fill = l.bg_1;
            w.bg_fill = l.bg_1;
            w.bg_stroke = part.rest.border;
            w.fg_stroke.color = l.txt;
            w.corner_radius = 6.into();
            w.expansion = 0.0;
        }
        let mut r = n.pointer("/retry/max").and_then(Value::as_u64).unwrap_or(0);
        let size = vec2(ui.available_width(), part.outer_height(part.text.line_px()));
        let dv = ui.add_sized(size, egui::DragValue::new(&mut r).range(0..=3));
        named(ui, &dv, "Retries");
        if dv.changed() {
            if r == 0 {
                n.as_object_mut().map(|o| o.remove("retry"));
            } else {
                n["retry"] = json!({ "max": r });
            }
        }
    });
}

/// The Timeout (s) field. `edit` keeps the typed text between frames; `app.ts` applies the
/// field on change (commit), clamped to 5..600 s.
fn timeout_field(ui: &mut Ui, n: &mut Value, id: &str, edit: &mut Option<(String, String)>) {
    if edit.as_ref().is_none_or(|(k, _)| k != id) {
        let stored = n
            .get("timeoutMs")
            .and_then(Value::as_f64)
            .map_or(String::new(), |ms| format!("{}", (ms / 1000.0).round()));
        *edit = Some((id.to_owned(), stored));
    }
    let Some((_, buf)) = edit.as_mut() else {
        return;
    };
    let part = &look(ui.ctx()).builder_input;
    let r = field(ui, "Timeout (s)", |ui| {
        let input = TextInput::new(buf, "Timeout (s)").part(part);
        ui.add(input.hint("default"))
    });
    if !r.lost_focus() {
        return;
    }
    if let Some(ms) = timeout_ms(buf) {
        n["timeoutMs"] = json!(ms);
        *buf = format!("{}", ms / 1000.0);
    } else {
        if let Some(o) = n.as_object_mut() {
            o.remove("timeoutMs");
        }
        buf.clear();
    }
}

/// The step timeout a Timeout entry commits (`app.ts` abTimeout): whole seconds clamped to
/// 5..600, in ms; `None` (remove the field) when empty or not a number.
fn timeout_ms(raw: &str) -> Option<f64> {
    let s = raw.trim().parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(s.round().clamp(5.0, 600.0) * 1000.0)
}

/// Gives a control with no text of its own the accessible name of its visible label.
fn named(ui: &Ui, r: &egui::Response, name: &str) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
}

/// `encodeURIComponent` for ids.
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `exportAgentBuilder`'s toast.
fn export_toast(ctx: &AreaCtx<'_>, r: Result<Value, String>) {
    use ToastTone::{Danger, Ok as Good};
    match r {
        Ok(d) if !text(&d, "dir").is_empty() => {
            let files = d.get("files").and_then(Value::as_u64).unwrap_or(0);
            let mut opts = ToastOpts::new(
                "Agent exported",
                format!("{files} files to {}", text(&d, "dir")),
            )
            .tone(Good);
            opts.meta = Some(text(&d, "digest").to_owned());
            ctx.toast(opts);
        }
        _ => toast(ctx, Danger, "Export failed", "The server refused the spec."),
    }
}

/// The tool step's picker; the catalog tool picked, which the caller allow-lists.
fn tool_picker(ui: &mut Ui, n: &mut Value, tools: &[String]) -> Option<String> {
    let l = look(ui.ctx());
    let mut add_tool = None;
    let cur = text(n, "tool").to_owned();
    let shown = if cur.is_empty() {
        "(choose a tool)"
    } else {
        cur.as_str()
    };
    field(ui, "Tool", |ui| {
        let cb = select(ui, "ab-tool", shown, |ui| {
            MICRO.label(ui, "In the allow-list", l.txt_3);
            for t in tools {
                if ui.selectable_label(*t == cur, t).clicked() {
                    n["tool"] = json!(t);
                }
            }
            let rest = "omp tools (picking one adds it to the allow-list)";
            MICRO.label(ui, rest, l.txt_3);
            for (t, d) in spec::TOOL_CATALOG
                .iter()
                .filter(|x| !tools.iter().any(|t| t == x.0))
            {
                if tooltip(ui.selectable_label(*t == cur, *t), d).clicked() {
                    n["tool"] = json!(t);
                    add_tool = Some((*t).to_owned());
                }
            }
        });
        named(ui, &cb, "Tool");
    });
    note(
        ui,
        "This agent may only call allow-listed tools; choosing a tool here allow-lists it automatically.",
    );
    add_tool
}

/// The branch step's choice names; the edge labels edited this frame.
fn branch_choices(
    ui: &mut Ui,
    id: &str,
    edges: &[Value],
    labels: &[(String, String)],
) -> Vec<(String, String)> {
    let part = &look(ui.ctx()).builder_input;
    let mut edge_labels = Vec::new();
    let outs: Vec<&Value> = edges.iter().filter(|e| text(e, "from") == id).collect();
    if outs.is_empty() {
        note(
            ui,
            "Connect this branch to at least two next steps (Connect mode), then name the choices here.",
        );
        return edge_labels;
    }
    note(
        ui,
        "Name each choice. The agent picks exactly one path at run time.",
    );
    for e in outs {
        let to = labels
            .iter()
            .find(|l| l.0 == text(e, "to"))
            .map_or(text(e, "to"), |l| l.1.as_str());
        let mut v = text(e, "label").to_owned();
        let name = format!("Choice \u{bb} {to}");
        let r = field(ui, &name, |ui| {
            let input = TextInput::new(&mut v, &name).part(part);
            ui.add(input.hint("e.g. yes / no / escalate"))
        });
        if r.changed() {
            edge_labels.push((text(e, "id").to_owned(), v));
        }
    }
    edge_labels
}

#[cfg(test)]
mod golden {
    use super::flow::{ModelOption, Tier, resolve_agent_tier_model};
    use super::schedule::{Cron, describe_schedule, next_run};

    /// Every case of `native/fixtures/lucid-ui/fleet/builder/golden.tsv`, written by its `gen.ts`
    /// from the TS functions under `TZ=UTC`.
    #[test]
    fn matches_the_ts_rules() {
        let tsv = include_str!("../../../../../../fixtures/lucid-ui/fleet/builder/golden.tsv");
        let now =
            super::super::sched::cron::days_from_civil(2026, 11, 23) * 86_400_000 + 10 * 3_600_000;
        let ids: Vec<ModelOption> = tsv
            .lines()
            .filter_map(|l| l.strip_prefix("tier\t"))
            .filter_map(|l| l.split('\t').nth(1))
            .map(|v| ModelOption {
                value: v.to_owned(),
                provider: None,
            })
            .collect();
        let mut failures = Vec::new();
        for line in tsv.lines() {
            let c: Vec<&str> = line.split('\t').collect();
            // Bun's en-US time puts U+202F before AM/PM; the port writes a plain space.
            let want = c[1].replace('\u{202f}', " ");
            let got = match c[0] {
                "nextRun" => next_run(c[2], now).map_or("none".into(), |t| t.to_string()),
                "describe" => describe_schedule(
                    &Cron {
                        cron: c[2].into(),
                        once: c[3] == "1",
                    },
                    now,
                ),
                _ => {
                    let tier = if c[3] == "max" {
                        Tier::Max
                    } else {
                        Tier::Regular
                    };
                    resolve_agent_tier_model(&ids, c[2], tier).unwrap_or_else(|| "none".into())
                }
            };
            if got != want {
                failures.push(format!("{line} => {got}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

#[cfg(test)]
mod review {
    use super::*;

    #[test]
    fn run_refusal_keeps_its_reason() {
        let body = r#"{"ok":false,"data":{"blocked":true,"reason":"This agent is untrusted."}}"#;
        let d = envelope(Ok(body.into())).expect("refusal data is the answer");
        assert_eq!(text(&d, "reason"), "This agent is untrusted.");
        let failed = envelope(Ok(r#"{"ok":false,"error":"bad spec"}"#.into()));
        assert_eq!(failed, Err("bad spec".to_owned()));
    }

    #[test]
    fn timeout_commits_clamped_whole_seconds() {
        assert_eq!(timeout_ms("3"), Some(5_000.0));
        assert_eq!(timeout_ms(" 61.6 "), Some(62_000.0));
        assert_eq!(timeout_ms("9000"), Some(600_000.0));
        assert_eq!(timeout_ms(""), None);
        assert_eq!(timeout_ms("inf"), None);
        assert_eq!(timeout_ms("NaN"), None);
    }
}
