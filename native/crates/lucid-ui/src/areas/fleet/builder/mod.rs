// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Builder (`desktop/renderer/agent_builder.ts` and its `app.ts` wiring) and the
//! "Schedule this Agent" form (`agent_schedule.ts`, `agents_rail.ts` schedHtml). It is an area of
//! its own, the side panel beside the chat (`#agentBuilder`): the rail and the Fleet's More menu
//! open the same one, and its draft stays while it is closed. `flow` holds the LUCID Agent role
//! rules (`agent_flow.ts`).
//!
//! Every read and write goes through the engine exactly as the renderer's bridge sends it; the
//! engine re-validates and decides trust, this screen only shows what it answered.

pub mod flow;
mod sched;
mod schedule;
pub mod spec;

use std::sync::{Arc, Mutex, PoisonError};

use egui::{
    Button, Color32, Frame, Key, Label, Margin, Modifiers, RichText, ScrollArea, Stroke, TextEdit,
    Ui, vec2,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, clipboard_menu, field_id, icon_button, one_line_label, text_field,
    tooltip,
};
use serde_json::{Value, json};

use super::super::{Area, AreaCtx, AreaId, EngineCall};
use crate::areas::settings::form::clicked_once;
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
    /// An approval, tagged with the agent it is for (`agent_seq`).
    Approve(u64),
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

/// `.ab-side`: the flyout's width.
const SIDE_W: f32 = 280.0;
/// What the flyout leaves the canvas in the narrowest panel.
const CANVAS_KEEP: f32 = 120.0;

/// The builder Schedule flyout's cadence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Cadence {
    #[default]
    Interval,
    Daily,
}

/// The panel's two screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Builder,
    AgentSchedule,
}

/// Whether the Run flyout has shown the last run answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum RunNews {
    #[default]
    Seen,
    Unseen,
}

/// The label and reason of an agent that is not trusted; `None` is a trusted one.
type Trust = Option<(String, String)>;

/// The area: its state lives as long as the window, so a draft outlives the panel.
#[derive(Debug, Default)]
struct Builder {
    tab: Tab,
    asked: bool,
    /// The pass the schedules were last drawn in: a gap means they were away, and they are read again.
    schedule_seen: Option<u64>,
    spec: Option<Value>,
    load_error: Option<String>,
    /// Of the agent in `spec`, and set only together with it (`set_spec`).
    trust: Trust,
    /// The id and trust of the listed agent being loaded, until it is the one shown.
    listed: Option<(String, Trust)>,
    errors: Vec<String>,
    side: Side,
    connect: Connect,
    more_open: bool,
    nonce: u64,
    busy: Vec<Key2>,
    side_data: Option<Result<Value, String>>,
    run_task: String,
    run_out: Option<Result<Value, String>>,
    run_news: RunNews,
    sched_task: String,
    sched_cadence: Cadence,
    sched_value: String,
    form: sched::Form,
    inbox: Inbox,
    repaint: Option<egui::Context>,
    /// The spec as of the last frame, to notice edits (`touch`).
    baseline: Option<Value>,
    /// Which run a result must belong to; moves on every agent switch.
    run_seq: u64,
    /// Which agent an approval must belong to; moves when another agent is shown.
    agent_seq: u64,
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

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

/// The box of `.ab-trust` and `.ab-errs`, edged in `tone`.
fn banner(p: &Palette, tone: &str) -> Frame {
    Frame::new()
        .stroke(Stroke::new(1.0, c(p, tone).gamma_multiply(0.45)))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(10, 7))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

fn toast(ctx: &AreaCtx<'_>, tone: ToastTone, title: &str, desc: impl Into<String>) {
    ctx.toast(ToastOpts::new(title, desc).tone(tone));
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(Builder::default())
}

/// [`area`] showing schedule times at a pinned UTC offset (minutes east at an instant; `None` is
/// a system with no readable zone), for tests and evidence.
pub fn area_in_zone(offset_min: fn(i64) -> Option<i32>) -> Box<dyn Area> {
    let mut b = Builder::default();
    b.form.zone = sched::LocalZone(offset_min);
    Box::new(b)
}

impl Area for Builder {
    fn id(&self) -> AreaId {
        AreaId::AgentBuilder
    }

    /// A save, a schedule that waits for it or a run finishes with the panel closed.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        // It landed on an earlier frame and that frame did not show it.
        if std::mem::take(&mut self.run_news) == RunNews::Unseen {
            self.report_run(ctx);
        }
        if !self.busy.is_empty() {
            self.land(ctx);
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.draw(ui, ctx);
    }
}

impl Builder {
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

    fn new_id(&mut self, pre: &str) -> String {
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
            Key2::Jobs | Key2::JobCreate | Key2::JobChange => {
                self.form.land(key, r, now_ms());
                if key != Key2::Jobs {
                    self.call(ctx, Key2::Jobs, EngineCall::get("/api/jobs"));
                }
            }
            Key2::List
            | Key2::Load
            | Key2::Restore
            | Key2::TemplateUse
            | Key2::Traces
            | Key2::Trace
            | Key2::History
            | Key2::Templates
            | Key2::Run(_)
            | Key2::Approve(_) => self.land_state(ctx, key, r),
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
                        let trust = (!label.is_empty() && label != "trusted").then(|| {
                            let why = Some(text(first, "trust_reason"))
                                .filter(|w| !w.is_empty())
                                .unwrap_or("imported agent, review before running");
                            (label.to_owned(), why.to_owned())
                        });
                        let id = text(first, "spec_id").to_owned();
                        self.listed = Some((id.clone(), trust));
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
                // The trust was listed for one id: an answer with another id has no known trust.
                Ok(Some(s)) => match self.listed.take() {
                    Some((id, trust)) if id == text(&s, "spec_id") => self.set_spec(s, trust),
                    _ => {
                        self.load_error = Some("The engine answered with another agent.".into());
                    }
                },
                Ok(None) => self.fresh(),
                Err(e) => self.load_error = Some(e),
            },
            Key2::Traces | Key2::Trace | Key2::History | Key2::Templates => {
                self.side_data = Some(r);
            }
            Key2::Restore => match r.map(|d| d.get("spec").cloned().filter(Value::is_object)) {
                Ok(Some(s)) => {
                    toast(
                        ctx,
                        Good,
                        "Revision restored",
                        "Saved as a new revision; nothing is lost.",
                    );
                    // A restore keeps the agent's trust. Another agent shown by now stays.
                    if self.spec_id() == text(&s, "spec_id") {
                        let trust = self.trust.take();
                        self.set_spec(s, trust);
                        self.open_side(ctx, Side::History);
                    }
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
                    let Some(s) = d.get("spec").cloned().filter(Value::is_object) else {
                        toast(ctx, Danger, "Template failed", "The engine sent no agent.");
                        return;
                    };
                    // `gatedAgentImport` answers `trustLabel` and `reason`; no label is untrusted.
                    let label = Some(text(&d, "trustLabel"))
                        .filter(|l| !l.is_empty())
                        .unwrap_or("untrusted");
                    let trust = (label != "trusted")
                        .then(|| (label.to_owned(), text(&d, "reason").to_owned()));
                    self.set_spec(s, trust);
                    self.side = Side::None;
                    toast(ctx, Good, "Template loaded", "Review it before running.");
                }
                Err(e) => toast(ctx, Danger, "Template failed", e),
            },
            // A reply for an earlier run, or for an agent no longer shown, is dropped.
            Key2::Run(seq) if seq == self.run_seq => {
                self.run_out = Some(r);
                self.run_news = RunNews::Unseen;
                // The next frame's `background` reports it if this frame does not show it.
                if let Some(egui) = &self.repaint {
                    egui.request_repaint();
                }
            }
            Key2::Approve(seq) => match r {
                Ok(d) if text(&d, "trustLabel") == "trusted" => {
                    let said = if seq == self.agent_seq {
                        self.trust = None;
                        "Marked trusted after your review."
                    } else {
                        "The agent you reviewed before is marked trusted."
                    };
                    toast(ctx, Good, "Agent approved", said);
                }
                Ok(_) => toast(ctx, Danger, "Couldn't approve", "approval was refused"),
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

    /// Says how a run ended, or what it asks, when the Run flyout was not there to show it.
    fn report_run(&self, ctx: &AreaCtx<'_>) {
        use ToastTone::{Danger, Ok as Good, Warn};
        let Some(out) = &self.run_out else { return };
        let name = self.spec.as_ref().map_or("", |sp| text(sp, "name"));
        // The order of `run_result`.
        let (tone, title, said) = match out {
            Ok(d) if d.get("paused").is_some_and(Value::is_object) => (
                Warn,
                "Waiting for your approval",
                format!(
                    "{}. Open Run in the Agent Builder to approve or deny.",
                    text(&d["paused"], "label")
                ),
            ),
            Ok(d) if d.get("blocked").and_then(Value::as_bool) == Some(true) => {
                (Danger, "Run blocked", text(d, "reason").to_owned())
            }
            Ok(d) if !text(d, "error").is_empty() => {
                (Danger, "Run failed", text(d, "error").to_owned())
            }
            Ok(d) if text(d, "output").is_empty() => (
                Good,
                "Run finished",
                "(the agent produced no output)".to_owned(),
            ),
            Ok(_) => (
                Good,
                "Run finished",
                "Open Run in the Agent Builder to read its output.".to_owned(),
            ),
            Err(e) => (Danger, "Run failed", e.clone()),
        };
        toast(ctx, tone, title, format!("\"{name}\": {said}"));
    }

    /// Shows an agent with its own trust: what belonged to the one before no longer applies.
    fn set_spec(&mut self, s: Value, trust: Trust) {
        if self.spec_id() != text(&s, "spec_id") {
            self.agent_seq += 1;
        }
        self.trust = trust;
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

    /// A new agent, made here and so trusted.
    fn fresh(&mut self) {
        self.nonce += 1;
        let s = spec::new_spec("New agent", now_ms(), self.nonce);
        self.set_spec(s, None);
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
                let id = self.new_id("n");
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

    /// Draws the panel under the shell's head, which has the title and the close button. Esc closes
    /// the More menu, then the flyout, never the panel.
    fn draw(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.repaint = Some(ui.ctx().clone());
        self.touch();
        self.land(ctx);
        if !self.asked {
            self.asked = true;
            self.call(ctx, Key2::List, EngineCall::get("/api/agent"));
        }
        let p = ctx.palette();
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        // A dropdown closes itself on Esc, and a focused text field takes Esc to drop focus, so
        // neither may also close a layer here. The key is taken only when it closes something: the
        // conversation beside the panel uses it too.
        let esc = self.tab == Tab::Builder
            && (self.more_open || self.side != Side::None)
            && !egui::Popup::is_any_open(ui.ctx())
            && !self.text_focus
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        // egui drops focus at the start of the frame Esc arrives in, so read last frame's.
        self.text_focus = ui.ctx().text_edit_focused();
        if esc {
            if self.more_open {
                self.more_open = false;
            } else {
                self.side = Side::None;
            }
        }
        ui.horizontal(|ui| {
            for (t, label) in [
                (Tab::Builder, "Workflow"),
                (Tab::AgentSchedule, "Schedule this Agent"),
            ] {
                if ui.selectable_label(self.tab == t, label).clicked() {
                    self.tab = t;
                }
            }
        });
        ui.separator();
        if self.tab == Tab::AgentSchedule {
            let pass = ui.ctx().cumulative_pass_nr();
            if self
                .schedule_seen
                .replace(pass)
                .is_none_or(|p| pass > p + 1)
            {
                self.form.opened();
                self.call(ctx, Key2::Jobs, EngineCall::get("/api/jobs"));
            }
            let calls = ScrollArea::vertical()
                .id_salt("ab-schedule")
                .auto_shrink([false, false])
                .show(ui, |ui| self.form.ui(ui, ctx, now_ms()))
                .inner;
            for (key, call) in calls {
                self.call(ctx, key, call);
            }
            return;
        }
        let Some(spec_name) = self.spec.as_ref().map(|s| text(s, "name").to_owned()) else {
            match &self.load_error {
                Some(e) => {
                    ui.colored_label(c(p, "red"), format!("Couldn't load your agents: {e}"));
                    let (again, new) = ui
                        .horizontal(|ui| {
                            (
                                ui.button("Try again").clicked(),
                                ui.button("Start a new agent").clicked(),
                            )
                        })
                        .inner;
                    if new {
                        self.fresh();
                    } else if again {
                        self.load_error = None;
                        self.asked = false;
                        ui.ctx().request_repaint();
                    }
                }
                None => {
                    ui.label(RichText::new("Loading your agents...").color(c(p, "txt-3")));
                }
            }
            return;
        };
        self.toolbar(ui, ctx);
        self.banners(ui, p, ctx);
        let side_w = SIDE_W.min(ui.available_width() - CANVAS_KEEP);
        if self.side != Side::None {
            egui::Panel::right("ab-side")
                .resizable(false)
                .exact_size(side_w)
                .frame(
                    Frame::new()
                        .fill(c(p, "bg-2"))
                        .inner_margin(Margin::same(8)),
                )
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.side_ui(ui, p, ctx));
                });
        }
        egui::CentralPanel::default()
            .frame(Frame::new())
            .show(ui, |ui| self.canvas(ui, p, &spec_name));
    }

    /// The trust banner and the errors banner.
    fn banners(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
        if let Some((label, why)) = self.trust.clone() {
            // `.ab-trust-<label>`.
            let tone = match label.as_str() {
                "quarantined" => "red",
                "suspicious" => "amber",
                _ => "blue",
            };
            banner(p, tone).fill(c(p, &format!("{tone}-dim"))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&label).strong().color(c(p, &format!("{tone}-txt"))));
                    let room = ui.available_width() - if label == "quarantined" { 0.0 } else { 170.0 };
                    ui.allocate_ui(vec2(room.max(60.0), 24.0), |ui| one_line_label(ui, &why));
                    if label != "quarantined" {
                        let b = tooltip(ui.button("Approve after review"), "Approve|Mark this agent trusted so it can run. Only approve after reviewing every step, tool, connection, and credential it declares.");
                        if b.clicked() {
                            let id = self.spec_id();
                            self.post(ctx, Key2::Approve(self.agent_seq), "/api/agent/trust", &json!({ "id": id }));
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
            // `.ab-errs`.
            banner(p, "red")
                .fill(c(p, "red").gamma_multiply(0.16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        Label::new(RichText::new(msg).color(c(p, "red-txt-2")))
                            .truncate()
                            .show_tooltip_when_elided(true),
                    );
                });
        }
    }

    /// The Tools flyout (`toolChipsHtml`).
    fn tools_side(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
        let head = |ui: &mut Ui, t: &str| ui.label(RichText::new(t).strong());
        let note = |ui: &mut Ui, t: &str| ui.label(RichText::new(t).small().color(c(p, "txt-3")));
        head(ui, "Tool allow-list");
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
        for t in &tools {
            let uses = list(sp, "nodes")
                .iter()
                .filter(|n| text(n, "kind") == "tool" && text(n, "tool") == t)
                .count();
            ui.horizontal(|ui| {
                        let desc = spec::TOOL_CATALOG.iter().find(|x| x.0 == t).map_or("", |x| x.1);
                        tooltip(one_line_label(ui, t), desc);
                        if uses > 0 {
                            let s = if uses > 1 { "s" } else { "" };
                            tooltip(ui.label(RichText::new(format!("{uses} step{s}")).small()), &format!("Used by {uses} step{s}|Removing it blocks the call and flags the step"));
                        }
                        if clicked_once(&icon_button(ui, "\u{00d7}", &format!("Remove {t}: the agent will be BLOCKED from calling it"))) {
                            let n = spec::remove_tool(sp, t);
                            let desc = if n > 0 { format!("Removed from the allow-list. {n} step{} still reference it. Fix or delete {} (or re-add the tool) before saving.", if n > 1 { "s" } else { "" }, if n > 1 { "them" } else { "it" }) } else { "Removed from the allow-list. This agent can no longer call it.".into() };
                            toast(ctx, if n > 0 { ToastTone::Warn } else { ToastTone::Ok }, &format!("{t} blocked"), desc);
                        }
                    });
        }
        let addable: Vec<&(&str, &str)> = spec::TOOL_CATALOG
            .iter()
            .filter(|x| !tools.iter().any(|t| t == x.0))
            .collect();
        if !addable.is_empty() {
            // Deliberate: MCP tools (`/api/agent/tools`) are not listed yet; omp tools only.
            let cb = egui::ComboBox::from_id_salt("ab-tool-add")
                .selected_text("Add a tool to the allow-list...")
                .width((ui.available_width() - 8.0).max(40.0))
                .show_ui(ui, |ui| {
                    ui.label(RichText::new("omp tools").small());
                    for (name, desc) in addable {
                        if tooltip(ui.selectable_label(false, *name), desc).clicked() {
                            spec::add_tool(sp, name);
                        }
                    }
                });
            named(ui, &cb.response, "Add a tool to the allow-list");
        }
    }

    /// The run reply: output, refusal, error or the approval card (`renderAbRunReply`).
    fn run_result(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
        let Some(out) = self.run_out.clone() else {
            return;
        };
        match out {
            Ok(d) if d.get("paused").is_some_and(Value::is_object) => {
                let pz = &d["paused"];
                Frame::new()
                    .stroke(egui::Stroke::new(1.0, c(p, "amber")))
                    .inner_margin(Margin::same(6))
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(format!(
                                    "Waiting for your approval: {}",
                                    text(pz, "label")
                                ))
                                .strong(),
                            )
                            .truncate(),
                        );
                        let so_far = text(pz, "outputSoFar").trim();
                        if !so_far.is_empty() {
                            ui.label(so_far);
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
                                if tooltip(ui.button(label), tip).clicked() {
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
                ui.colored_label(c(p, "red"), format!("Blocked: {}", text(&d, "reason")));
            }
            Ok(d) if !text(&d, "error").is_empty() => {
                ui.colored_label(c(p, "red"), format!("Error: {}", text(&d, "error")));
            }
            Ok(d) => {
                let o = text(&d, "output");
                ui.label(if o.is_empty() {
                    "(the agent produced no output)"
                } else {
                    o
                });
            }
            Err(e) => {
                ui.colored_label(c(p, "red"), format!("Error: {e}"));
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let items = toolbar_items();
        let pad = ui.spacing().button_padding.x * 2.0;
        let widths: Vec<f32> = items
            .iter()
            .map(|it| {
                egui::WidgetText::from(it.label)
                    .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button)
                    .size()
                    .x
                    + pad
            })
            .collect();
        let pinned: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, it)| matches!(it.act, Act::Save | Act::Side(Side::Run)))
            .map(|(i, _)| i)
            .collect();
        let out = spec::ab_overflow(&widths, ui.available_width() - 4.0, 70.0, 8.0, &pinned);
        let mut picked = None;
        ui.horizontal(|ui| {
            for (i, it) in items.iter().enumerate().filter(|(i, _)| !out.contains(i)) {
                let on = (it.act == Act::Connect && self.connect != Connect::Off)
                    || matches!(&it.act, Act::Side(s) if *s == self.side);
                let r = tooltip(
                    ui.add(Button::new(it.label).selected(on).min_size(vec2(0.0, 26.0))),
                    it.tip,
                );
                if r.clicked() {
                    picked = Some(i);
                }
            }
            if !out.is_empty() {
                let r = ui.add(
                    Button::new("More")
                        .selected(self.more_open)
                        .min_size(vec2(0.0, 26.0)),
                );
                if tooltip(r.clone(), "More actions").clicked() {
                    self.more_open = !self.more_open;
                }
                if self.more_open {
                    let pop = egui::Area::new(ui.make_persistent_id("ab-more"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(r.rect.left_bottom() + vec2(0.0, 6.0));
                    let inner = pop.show(ui.ctx(), |ui| {
                        Frame::popup(ui.style()).show(ui, |ui| {
                            for &i in &out {
                                if ui
                                    .add(Button::new(items[i].label).min_size(vec2(160.0, 26.0)))
                                    .clicked()
                                {
                                    picked = Some(i);
                                    self.more_open = false;
                                }
                            }
                        })
                    });
                    if inner.response.clicked_elsewhere() && !r.clicked() {
                        self.more_open = false;
                    }
                }
            }
        });
        if let Some(i) = picked {
            self.act(ctx, items[i].act.clone());
        }
    }

    fn canvas(&mut self, ui: &mut Ui, p: &Palette, name: &str) {
        let Some(sp) = self.spec.as_mut() else { return };
        ui.horizontal(|ui| {
            let mut n = name.to_owned();
            ui.label("Name");
            if text_field(ui, &mut n, "Agent name").changed() {
                sp["name"] = json!(n);
            }
        });
        let hint = match &self.connect {
            Connect::Off => None,
            Connect::PickFirst => Some("Connect mode: pick the step to connect from."),
            Connect::From(_) => Some("Connect mode: now pick the next step."),
        };
        if let Some(hint) = hint {
            ui.label(RichText::new(hint).color(c(p, "accent")));
        }
        let nodes = list(sp, "nodes").to_vec();
        let edges = list(sp, "edges").to_vec();
        let mut clicked = None;
        ScrollArea::vertical()
            .id_salt("ab-canvas")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for n in &nodes {
                    let id = text(n, "id");
                    let sel = self.side == Side::Node(id.to_owned())
                        || self.connect == Connect::From(id.to_owned());
                    let stroke = if sel { c(p, "accent") } else { c(p, "line") };
                    let r = Frame::new()
                        .fill(c(p, "bg-2"))
                        .stroke(egui::Stroke::new(1.0, stroke))
                        .corner_radius(6)
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width().min(520.0));
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(spec::kind_label(text(n, "kind")))
                                        .small()
                                        .color(c(p, "cyan")),
                                );
                                one_line_label(ui, text(n, "label"));
                            });
                            for e in edges.iter().filter(|e| text(e, "from") == id) {
                                let to = nodes
                                    .iter()
                                    .find(|m| text(m, "id") == text(e, "to"))
                                    .map_or(text(e, "to"), |m| text(m, "label"));
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "{} \u{bb} {to}",
                                            spec::edge_label(e)
                                        ))
                                        .small()
                                        .color(c(p, "txt-3")),
                                    )
                                    .truncate(),
                                );
                            }
                        });
                    let r = r.response.interact(egui::Sense::click());
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("Step {}", text(n, "label")),
                        )
                    });
                    if r.clicked() {
                        clicked = Some(id.to_owned());
                    }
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

    fn side_ui(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
        let head = |ui: &mut Ui, t: &str| ui.label(RichText::new(t).strong());
        let note = |ui: &mut Ui, t: &str| ui.label(RichText::new(t).small().color(c(p, "txt-3")));
        let loading = |ui: &mut Ui| ui.label(RichText::new("Loading...").color(c(p, "txt-3")));
        match self.side.clone() {
            Side::None => {}
            Side::Node(id) => self.node_editor(ui, p, &id),
            Side::Tools => self.tools_side(ui, p, ctx),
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
                head(ui, title);
                if self.side == Side::Templates {
                    note(
                        ui,
                        "Templates are scanned and held for your review exactly like any imported agent, then they're yours to edit.",
                    );
                } else {
                    self.form.zone.utc_note(ui, p, now_ms());
                }
                match self.side_data.clone() {
                    None => {
                        loading(ui);
                    }
                    Some(Err(e)) => {
                        ui.colored_label(c(p, "red"), e);
                    }
                    Some(Ok(d)) if list(&d, key).is_empty() => {
                        note(ui, empty);
                    }
                    Some(Ok(d)) => {
                        for row in list(&d, key) {
                            self.side_row(ui, p, ctx, row);
                        }
                    }
                }
            }
            Side::Trace => {
                if ui.button("\u{ab} Runs").clicked() {
                    self.open_side(ctx, Side::Runs);
                    return;
                }
                match self.side_data.clone() {
                    None => {
                        loading(ui);
                    }
                    Some(Ok(d)) if d.get("trace").is_some_and(Value::is_object) => {
                        self.form.zone.utc_note(ui, p, now_ms());
                        trace_ui(ui, p, &d["trace"], self.form.zone);
                    }
                    Some(_) => {
                        note(
                            ui,
                            "Trace unavailable. The run's trace is missing or could not be read.",
                        );
                    }
                }
            }
            Side::Schedule => self.schedule_side(ui, p, ctx),
            Side::Secrets => self.secrets_side(ui, p, ctx),
            Side::Run => self.run_side(ui, p, ctx),
        }
    }

    fn side_row(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>, row: &Value) {
        let zone = self.form.zone;
        let when =
            |k: &str| schedule::fmt_when(&zone, row.get(k).and_then(Value::as_i64).unwrap_or(0));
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
        Frame::new().stroke(egui::Stroke::new(1.0, c(p, "line"))).corner_radius(4).inner_margin(Margin::same(6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            match self.side {
                Side::Runs => {
                    let fin = num("finished_at");
                    let dur = if fin > 0.0 { format!("{}s", ((fin - num("started_at")) / 1000.0).round().max(1.0)) } else { "-".into() };
                    let r = ui.horizontal(|ui| {
                        ui.label(RichText::new(text(row, "status")).small().strong());
                        one_line_label(ui, &format!("{} · {} · {dur}", when("started_at"), plural(num("steps"), "step")));
                    });
                    if r.response.interact(egui::Sense::click()).clicked() {
                        let id = enc(text(row, "run_id"));
                        self.side = Side::Trace;
                        self.side_data = None;
                        self.call(ctx, Key2::Trace, EngineCall::get(format!("/api/agent/trace?id={id}")));
                    }
                }
                Side::History => {
                    ui.horizontal(|ui| {
                        let ts = num("updated_at");
                        ui.allocate_ui(vec2((ui.available_width() - 80.0).max(40.0), 24.0), |ui| {
                            one_line_label(ui, &format!("{} · {} · {} / {}", when("updated_at"), text(row, "name"), plural(num("nodes"), "node"), plural(num("edges"), "edge")));
                        });
                        if tooltip(ui.button("Restore"), "Restore this revision as the current spec (the restore itself is versioned; nothing is lost)").clicked() {
                            let id = self.spec_id();
                            self.post(ctx, Key2::Restore, "/api/agent/history/restore", &json!({ "id": id, "ts": ts }));
                        }
                    });
                }
                _ => {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 60.0).max(40.0));
                            one_line_label(ui, text(row, "name"));
                            ui.add(Label::new(RichText::new(text(row, "description")).small()).truncate().show_tooltip_when_elided(true));
                            let tools: Vec<&str> = list(row, "tools").iter().filter_map(Value::as_str).collect();
                            let tools = if tools.is_empty() { "none".to_owned() } else { tools.join(", ") };
                            ui.add(Label::new(RichText::new(format!("{} steps · tools: {tools}", num("steps"))).small().color(c(p, "txt-3"))).truncate());
                        });
                        if ui.button("Use").clicked() {
                            let file = text(row, "file").to_owned();
                            self.post(ctx, Key2::TemplateUse, "/api/agent/template-use", &json!({ "file": file }));
                        }
                    });
                }
            }
        });
    }

    fn node_editor(&mut self, ui: &mut Ui, p: &Palette, id: &str) {
        let timeout_edit = &mut self.timeout_edit;
        let Some(sp) = self.spec.as_mut() else { return };
        let tools: Vec<String> = spec::tools(sp).into_iter().map(str::to_owned).collect();
        let edges = list(sp, "edges").to_vec();
        let labels: Vec<(String, String)> = list(sp, "nodes")
            .iter()
            .map(|n| (text(n, "id").to_owned(), text(n, "label").to_owned()))
            .collect();
        let mut add_tool = None;
        let mut delete = false;
        let mut edge_labels: Vec<(String, String)> = Vec::new();
        let Some(n) = spec::node_mut(sp, id) else {
            ui.label("That step was removed.");
            return;
        };
        let kind = text(n, "kind").to_owned();
        ui.label(
            RichText::new(spec::kind_label(&kind))
                .strong()
                .color(c(p, "cyan")),
        );
        let field = |ui: &mut Ui, n: &mut Value, key: &str, name: &str, multi: bool| {
            ui.label(name);
            let mut v = text(n, key).to_owned();
            let r = if multi {
                let mut r = ui.add(
                    TextEdit::multiline(&mut v)
                        .id(field_id(ui, name))
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                clipboard_menu(&mut r, &mut v);
                r
            } else {
                text_field(ui, &mut v, name)
            };
            if r.changed() {
                n[key] = json!(v);
            }
        };
        field(ui, n, "label", "Label", false);
        match kind.as_str() {
            "prompt" => field(ui, n, "prompt", "Prompt", true),
            "subagent" => field(ui, n, "subagentSpecId", "Sub-agent spec id", false),
            "tool" => add_tool = tool_picker(ui, p, n, &tools),
            "branch" => edge_labels = branch_choices(ui, id, &edges, &labels),
            _ => {}
        }
        if matches!(kind.as_str(), "prompt" | "tool" | "subagent") {
            ui.horizontal(|ui| {
                ui.label("Retries (0 to 3)");
                let mut r = n.pointer("/retry/max").and_then(Value::as_u64).unwrap_or(0);
                let dv = ui.add(egui::DragValue::new(&mut r).range(0..=3));
                named(ui, &dv, "Retries");
                if dv.changed() {
                    if r == 0 {
                        n.as_object_mut().map(|o| o.remove("retry"));
                    } else {
                        n["retry"] = json!({ "max": r });
                    }
                }
            });
            timeout_field(ui, n, id, timeout_edit);
        }
        if tooltip(ui.button("Delete node"), "Remove this node and its edges").clicked() {
            delete = true;
        }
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

    fn schedule_side(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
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
        ui.add(
            Label::new(
                RichText::new(if blocked.is_some() {
                    "Schedule".into()
                } else {
                    format!("Schedule \"{name}\"")
                })
                .strong(),
            )
            .truncate(),
        );
        if let Some(why) = blocked {
            ui.label(RichText::new(why).small().color(c(p, "txt-3")));
            return;
        }
        ui.label("Task each run");
        let mut task = ui.add(
            TextEdit::multiline(&mut self.sched_task)
                .id(field_id(ui, "Task each run"))
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        clipboard_menu(&mut task, &mut self.sched_task);
        named(ui, &task, "Task each run");
        ui.horizontal(|ui| {
            ui.label("Cadence");
            let cb = egui::ComboBox::from_id_salt("ab-sched-kind")
                .selected_text(if self.sched_cadence == Cadence::Daily {
                    "Daily at HH:MM"
                } else {
                    "Every N minutes"
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.sched_cadence,
                        Cadence::Interval,
                        "Every N minutes",
                    );
                    ui.selectable_value(&mut self.sched_cadence, Cadence::Daily, "Daily at HH:MM");
                });
            named(ui, &cb.response, "Cadence");
        });
        ui.horizontal(|ui| {
            ui.label("Value");
            text_field(ui, &mut self.sched_value, "Value");
        });
        ui.label(RichText::new("Runs only while LUCID is open, through the same gate, allow-list and trust checks as Run, and each run leaves a trace in Runs. Created DISARMED: arm it in the Goal panel's Automations list. If this agent is ever un-trusted, the schedule suspends itself.").small().color(c(p, "txt-3")));
        if ui.button("Create schedule (disarmed)").clicked() {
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

    fn secrets_side(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
        let Some(sp) = self.spec.clone() else { return };
        let small = |ui: &mut Ui, t: &str| ui.label(RichText::new(t).small().color(c(p, "txt-3")));
        ui.label(RichText::new("Secrets & connections").strong());
        small(
            ui,
            "Credentials are encrypted by your OS keystore and are NEVER given to the agent, the spec, or chat. The agent only sees the name.",
        );
        ui.label(RichText::new("Connections").strong());
        let egress: Vec<&str> = list(&sp, "egress")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        if egress.is_empty() {
            small(ui, "No outbound connections declared.");
        }
        for host in egress {
            ui.horizontal(|ui| {
                ui.allocate_ui(vec2((ui.available_width() - 80.0).max(40.0), 24.0), |ui| one_line_label(ui, host));
                if ui.button("Approve").clicked() {
                    self.post(ctx, Key2::Whitelist, "/api/whitelist", &json!({ "kind": "domain", "pattern": host, "zone": "external", "scope": "project" }));
                }
            });
        }
        ui.label(RichText::new("Credentials").strong());
        let secrets = list(&sp, "secrets");
        if secrets.is_empty() {
            small(ui, "No credentials required.");
        }
        for s in secrets {
            Frame::new().stroke(egui::Stroke::new(1.0, c(p, "line"))).corner_radius(4).inner_margin(Margin::same(6)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(text(s, "name")).strong());
                    ui.label(RichText::new(text(s, "kind")).small());
                });
                let purpose = text(s, "purpose");
                if !purpose.is_empty() {
                    small(ui, purpose);
                }
                let pv = s.get("provisioning").cloned().unwrap_or_default();
                if let Some(pr) = pv.get("provider") {
                    small(ui, &format!("Fetched just-in-time from {} ({}) when a run starts. Requires the enterprise KMS connector; no value is stored in LUCID.", text(pr, "kind"), text(pr, "ref")));
                }
                if !text(&pv, "instructions").is_empty() {
                    small(ui, text(&pv, "instructions"));
                }
                if text(&pv, "method") == "jit-ticket" {
                    let sys = pv.pointer("/ticket/system").and_then(Value::as_str).unwrap_or("your IT ticketing system");
                    small(ui, &format!("Request a Just-In-Time token via {sys}, then paste the issued value below. It goes to the vault, never into the agent."));
                    if let Some(r) = pv.pointer("/ticket/rationale").and_then(Value::as_str) {
                        small(ui, &format!("Ticket rationale: {r}"));
                    }
                    if let Some(tpl) = pv.pointer("/ticket/template").and_then(Value::as_object) {
                        for (k, v) in tpl {
                            small(ui, &format!("{k}: {}", v.as_str().unwrap_or("")));
                        }
                    }
                }
                // Deliberate: the vault is the shell's (credStore, not an engine route), so its
                // status and the paste field live in the Vault area this opens.
                if tooltip(ui.button("Add in the Vault"), "Vault|Store the value in the encrypted vault, never in the agent").clicked() {
                    ctx.open(AreaId::Vault);
                }
            });
        }
    }

    fn run_side(&mut self, ui: &mut Ui, p: &Palette, ctx: &AreaCtx<'_>) {
        ui.label(RichText::new("Run agent").strong());
        ui.label("Task for the agent");
        let mut task = ui.add(
            TextEdit::multiline(&mut self.run_task)
                .id(field_id(ui, "Task for the agent"))
                .hint_text("e.g. What is the capital of France?")
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        clipboard_menu(&mut task, &mut self.run_task);
        named(ui, &task, "Task for the agent");
        let running = self.busy.iter().any(|k| matches!(k, Key2::Run(_)));
        if tooltip(
            ui.add_enabled(!running, Button::new("Run agent")),
            "Run this agent on the task",
        )
        .clicked()
        {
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
            ui.label(
                RichText::new(if self.run_out.is_none() {
                    "Running the agent..."
                } else {
                    "Continuing..."
                })
                .color(c(p, "txt-3")),
            );
        }
        self.run_result(ui, p, ctx);
        self.run_news = RunNews::Seen;
    }
}

fn trace_ui(ui: &mut Ui, p: &Palette, t: &Value, zone: sched::LocalZone) {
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
    ui.label(RichText::new(text(t, "status")).strong());
    let mut meta = format!(
        "{} · {} · {dur} · model {}",
        text(t, "name"),
        schedule::fmt_when(
            &zone,
            t.get("started_at").and_then(Value::as_i64).unwrap_or(0)
        ),
        text(t, "model")
    );
    if depth > 1 {
        meta.push_str(" · depth ");
        meta.push_str(&depth.to_string());
    }
    ui.add(
        Label::new(RichText::new(meta).small())
            .truncate()
            .show_tooltip_when_elided(true),
    );
    let steps = list(t, "steps");
    if steps.is_empty() {
        ui.label("no steps recorded");
    }
    for s in steps {
        let ok = s.get("ok").and_then(Value::as_bool) == Some(true);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if ok { "ok" } else { "fail" })
                    .color(c(p, if ok { "green" } else { "red" })),
            );
            one_line_label(ui, &format!("{} {}", text(s, "kind"), text(s, "label")));
        });
        if !text(s, "detail").is_empty() {
            ui.add(
                Label::new(
                    RichText::new(text(s, "detail"))
                        .small()
                        .color(c(p, "txt-3")),
                )
                .truncate()
                .show_tooltip_when_elided(true),
            );
        }
    }
    if !text(t, "final_output").is_empty() {
        ui.label(text(t, "final_output"));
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

/// The Timeout (s) field. `edit` keeps the typed text between frames; `app.ts` applies the
/// field on change (commit), clamped to 5..600 s.
fn timeout_field(ui: &mut Ui, n: &mut Value, id: &str, edit: &mut Option<(String, String)>) {
    ui.horizontal(|ui| {
        ui.label("Timeout (s)");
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
        let mut r = ui.add(
            TextEdit::singleline(buf)
                .id(field_id(ui, "Timeout (s)"))
                .hint_text("default")
                .desired_width(80.0),
        );
        clipboard_menu(&mut r, buf);
        named(ui, &r, "Timeout (s)");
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
    });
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
fn tool_picker(ui: &mut Ui, p: &Palette, n: &mut Value, tools: &[String]) -> Option<String> {
    let mut add_tool = None;
    ui.label("Tool");
    let cur = text(n, "tool").to_owned();
    let shown = if cur.is_empty() {
        "(choose a tool)"
    } else {
        cur.as_str()
    };
    let cb = egui::ComboBox::from_id_salt("ab-tool")
        .selected_text(shown)
        .width((ui.available_width() - 8.0).max(40.0))
        .show_ui(ui, |ui| {
            ui.label(RichText::new("In the allow-list").small());
            for t in tools {
                if ui.selectable_label(*t == cur, t).clicked() {
                    n["tool"] = json!(t);
                }
            }
            ui.label(RichText::new("omp tools (picking one adds it to the allow-list)").small());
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
    named(ui, &cb.response, "Tool");
    ui.label(RichText::new("This agent may only call allow-listed tools; choosing a tool here allow-lists it automatically.").small().color(c(p, "txt-3")));
    add_tool
}

/// The branch step's choice names; the edge labels edited this frame.
fn branch_choices(
    ui: &mut Ui,
    id: &str,
    edges: &[Value],
    labels: &[(String, String)],
) -> Vec<(String, String)> {
    let mut edge_labels = Vec::new();
    let outs: Vec<&Value> = edges.iter().filter(|e| text(e, "from") == id).collect();
    if outs.is_empty() {
        ui.label(RichText::new("Connect this branch to at least two next steps (Connect mode), then name the choices here.").small());
    } else {
        ui.label(
            RichText::new("Name each choice. The agent picks exactly one path at run time.")
                .small(),
        );
        for e in outs {
            let to = labels
                .iter()
                .find(|l| l.0 == text(e, "to"))
                .map_or(text(e, "to"), |l| l.1.as_str());
            let mut v = text(e, "label").to_owned();
            ui.add(Label::new(format!("Choice \u{bb} {to}")).truncate());
            let mut r = ui.add(
                TextEdit::singleline(&mut v)
                    .id(field_id(ui, text(e, "id")))
                    .hint_text("e.g. yes / no / escalate"),
            );
            clipboard_menu(&mut r, &mut v);
            if r.changed() {
                edge_labels.push((text(e, "id").to_owned(), v));
            }
        }
    }
    edge_labels
}

#[cfg(test)]
mod golden {
    use super::super::sched::cron::FixedZone;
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
                "nextRun" => {
                    next_run(c[2], now, &FixedZone(0)).map_or("none".into(), |t| t.to_string())
                }
                "describe" => describe_schedule(
                    &Cron {
                        cron: c[2].into(),
                        once: c[3] == "1",
                    },
                    now,
                    &FixedZone(0),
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
