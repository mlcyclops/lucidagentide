// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Automatic recovery of a stuck chat turn and the incident notice (P-RECOVER.1, ADR-0385).
//!
//! Ports `desktop/renderer/recovery_supervisor.ts` (the pure state machine, in [`machine`]),
//! `desktop/renderer/incident_notice.ts` (the thread-tail notice and the Submit dialog) and the
//! `superviseRecovery` / `driveRecovery` loop of `desktop/renderer/app.ts` (lines 2600-2700).
//!
//! # Mounting
//!
//! The shell owns one [`RecoverySupervisor`] for the window and ticks it every frame, whatever
//! area is open. The chat area reports triggers with [`AreaCtx::recovery_trigger`] and carries
//! out [`crate::areas::RecoveryEvent`]s; the shell carries out `RestartEngine` (an engine
//! relaunch), `ReloadWindow` and `ShowInFolder` itself, and draws the notices above the status
//! line.
//!
//! The startup recovery (`startupRecovery`, in `startup.rs`) runs from the same tick, once the engine
//! is running.

use std::sync::{Arc, Mutex, PoisonError};

use crate::areas::settings::form::clicked_once;
use egui::accesskit::{Live, Role};
use egui::{Align, Layout, Modal, RichText, ScrollArea, Ui, UiBuilder};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label};
use serde_json::Value as Json;

use crate::areas::{AreaCtx, EngineCall, EngineError};

pub mod machine;
mod startup;
#[cfg(test)]
mod tests;

use machine::{
    Action, DoneHow, EngineProbe, IncidentView, Remedy, Run, StartOpts, Trigger, done_text,
    give_up_text, incident_headline, incident_list, is_incident_id, is_incident_issue_url,
    may_start_run, probe_from, progress_text,
};

/// `REPORT_SAVED` in `incident_notice.ts`.
pub const REPORT_SAVED: &str = "An incident report was saved.";
/// The supervisor's own notice id (`recoveryNotice`).
const RUN_NOTICE: &str = "recoveryNotice";
/// A success without a report hides after this long (`app.ts:2669`).
const DONE_HIDE_MS: i64 = 10_000;
/// The engine-restarted notice shows this long before the reload (`app.ts:2657`).
const RELOAD_DELAY_MS: i64 = 1_200;
/// An unseen incident this much older than the run still belongs to it (`app.ts:2662`).
const INCIDENT_LOOKBACK_MS: f64 = 10.0 * 60_000.0;
/// `PROBE_TIMEOUT_MS` in `bridge.ts`: an unanswered probe read counts as unreached.
const PROBE_TIMEOUT_MS: i64 = 5_000;
/// `postTimed("/api/recovery/recover", .., 90_000)`: unanswered counts as not recovered.
const RECOVER_TIMEOUT_MS: i64 = 90_000;
/// `getTimed("/api/incidents", 10_000)`: unanswered is an empty list.
const INCIDENTS_TIMEOUT_MS: i64 = 10_000;
/// `bridge.restartEngine` gives up after this long (`bridge.ts:3233`): unanswered is
/// `unavailable`.
const RESTART_TIMEOUT_MS: i64 = 120_000;
/// `getTimed("/api/incidents/report", 10_000)`: unanswered is "Report unavailable".
const REPORT_TIMEOUT_MS: i64 = 10_000;

/// One run's number. Requests carry it and answers name it, so a late answer for a run that
/// was dropped never counts for a newer one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunId(u64);

/// What the supervisor asks its host to do after a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecoveryRequest {
    /// Follow the running turn again; answer with [`RecoverySupervisor::remedy_result`].
    Reattach(RunId),
    /// Reload the thread from the session; answer with [`RecoverySupervisor::remedy_result`].
    Resync(RunId),
    /// Shell: restart the engine (`window.lucid.restartEngine`); answer with
    /// [`RecoverySupervisor::engine_restart_result`] within 120 s, after which the run counts
    /// it as `unavailable`.
    RestartEngine(RunId),
    /// Shell: reload the window (the engine behind it was replaced).
    ReloadWindow,
    /// The run ended well (`hooks.onDone`).
    Done,
    /// The user pressed "Try again" on a give-up notice (`hooks.retry`).
    Retry,
    /// Shell: reveal this report file in its folder; answer with
    /// [`RecoverySupervisor::report_reveal`].
    ShowInFolder(String),
}

/// Whether a remedy or a reveal the host ran worked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// It worked.
    Worked,
    /// It did not.
    Failed,
}

/// Whether the run's turn view is still the one on screen (`hooks.alive()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Turn {
    /// Still current: keep going.
    Current,
    /// The user moved on: stop quietly.
    MovedOn,
}

/// How [`RecoverySupervisor::trigger`] starts a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOpts {
    /// A turn view is held open for output (vs. a send that already settled).
    pub waiting: bool,
    /// Offer "Try again" when the run gives up (`hooks.retry`).
    pub can_retry: bool,
}

/// Main's answer to an engine restart (`EngineRestartView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineRestart {
    /// Restarted.
    pub ok: bool,
    /// Main's reason (`engine-healthy`, `rate-limited`, ...).
    pub reason: String,
    /// The incident main recorded, if any.
    pub incident_id: Option<String>,
}

type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

fn send(ctx: &AreaCtx<'_>, call: EngineCall) -> Slot {
    let slot = Slot::default();
    let s = Arc::clone(&slot);
    ctx.engine().call(
        call,
        Box::new(move |r| *s.lock().unwrap_or_else(PoisonError::into_inner) = Some(r)),
    );
    slot
}

fn take(slot: &Slot) -> Option<Result<String, EngineError>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// The envelope's `data` (`null` when absent); `None` for an error or a non-JSON body.
fn data(r: Result<String, EngineError>) -> Option<Json> {
    let j = lucid_base::json::parse(&r.ok()?).ok()?;
    Some(j.get("data").cloned().unwrap_or(Json::Null))
}

#[derive(Debug)]
enum Phase {
    Apply(Action),
    Sleep(i64),
    Probe {
        health: Slot,
        status: Slot,
        got: [Option<Result<Json, ()>>; 2],
        deadline: i64,
    },
    Host(Option<Remedy>),
    /// Waiting for the shell's restart answer until this deadline.
    Restart(i64),
    Recover(Slot, i64),
}

impl Phase {
    /// Whether the run goes on when the user moves on. `driveRecovery` checks `alive()` only
    /// before a step, so an engine restart that is out, an answer that is in, and an ending
    /// already reached are seen through whatever the view does (the window must reload once the
    /// engine was replaced, `app.ts:2644`).
    fn survives_move(&self) -> bool {
        match self {
            Self::Restart(_) | Self::Host(Some(_)) => true,
            Self::Apply(x) => x.is_terminal(),
            _ => false,
        }
    }
}

#[derive(Debug)]
struct Active {
    id: RunId,
    run: Run,
    phase: Phase,
    started_at: i64,
    incident_id: Option<String>,
    retry: bool,
}

/// A notice button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Submit,
    Dismiss,
    TryAgain,
}

impl Act {
    fn label(self) -> &'static str {
        match self {
            Self::Submit => "Submit report",
            Self::Dismiss => "Dismiss",
            Self::TryAgain => "Try again",
        }
    }
}

#[derive(Debug)]
struct Notice {
    id: String,
    text: String,
    acts: Vec<Act>,
    hide_at: Option<i64>,
    incident: Option<IncidentView>,
}

#[derive(Debug)]
struct Submit {
    inc: IncidentView,
    can_reveal: bool,
    focused: bool,
    return_focus: egui::Id,
    /// The full report read and its deadline.
    report: Option<(Slot, i64)>,
}

/// The recovery supervisor, its thread-tail notices and the incident Submit dialog. See the
/// module docs for where it mounts.
#[derive(Debug, Default)]
pub struct RecoverySupervisor {
    starts: Vec<i64>,
    runs: u64,
    engine_restart_used: bool,
    active: Option<Active>,
    /// An ended run waiting for `GET /api/incidents` to pick its report.
    finishing: Option<(Slot, i64, Active, Action)>,
    reload_at: Option<i64>,
    notices: Vec<Notice>,
    submit: Option<Submit>,
    can_reveal: bool,
    reveal_failed: bool,
    /// Focus to give back once the closed dialog no longer holds the modal layer.
    refocus: Option<egui::Id>,
    out: Vec<RecoveryRequest>,
    startup: startup::Startup,
    thread: startup::Thread,
}

impl RecoverySupervisor {
    /// A supervisor with no run, for a window that cannot reveal files
    /// (`bridge.canShowInFolder()` false): no "Show report file".
    pub fn new() -> Self {
        Self::default()
    }

    /// A supervisor for the desktop app, where the shell can reveal the report file.
    pub fn desktop() -> Self {
        Self {
            can_reveal: true,
            ..Self::default()
        }
    }

    /// Starts an automatic run (`superviseRecovery`) unless one is in flight or the
    /// [`machine::MAX_RUNS_PER_WINDOW`] budget is spent. True when it started.
    pub fn trigger(&mut self, trigger: Trigger, opts: RunOpts, now_ms: i64) -> bool {
        if self.active.is_some() || self.finishing.is_some() || !may_start_run(&self.starts, now_ms)
        {
            return false;
        }
        self.starts.push(now_ms);
        if self.starts.len() > 16 {
            self.starts.remove(0);
        }
        let (run, first) = Run::start(
            trigger,
            StartOpts {
                waiting: opts.waiting,
                engine_restart_used: self.engine_restart_used,
            },
        );
        self.runs += 1;
        self.active = Some(Active {
            id: RunId(self.runs),
            run,
            phase: Phase::Apply(first),
            started_at: now_ms,
            incident_id: None,
            retry: opts.can_retry,
        });
        true
    }

    /// Whether a run is in flight.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The host's answer to [`RecoveryRequest::Reattach`] or [`RecoveryRequest::Resync`] of
    /// run `run`; ignored unless that run is still waiting for it.
    pub fn remedy_result(&mut self, run: RunId, outcome: Outcome) {
        let ok = outcome == Outcome::Worked;
        if let Some(a) = self.active.as_mut()
            && a.id == run
            && let Phase::Host(slot @ None) = &mut a.phase
        {
            *slot = Some(match a.run.last {
                Action::Reattach => Remedy::Reattach(ok),
                _ => Remedy::Resync(ok),
            });
        }
    }

    /// The shell's answer to [`RecoveryRequest::RestartEngine`]; `None` when main could not be
    /// asked (`reason: "unavailable"`). Ignored unless run `run` is still waiting for it.
    pub fn engine_restart_result(&mut self, run: RunId, r: Option<EngineRestart>) {
        let Some(a) = self.active.as_mut() else {
            return;
        };
        if a.id != run || !matches!(a.phase, Phase::Restart(_)) {
            return;
        }
        let (ok, reason) = match r {
            Some(r) => {
                if let Some(id) = r.incident_id.filter(|i| is_incident_id(i)) {
                    a.incident_id = Some(id);
                }
                (r.ok, r.reason)
            }
            None => (false, "unavailable".to_owned()),
        };
        a.phase = Phase::Host(Some(Remedy::RestartEngine {
            ok,
            reason: Some(reason),
        }));
    }

    /// The shell's answer to [`RecoveryRequest::ShowInFolder`].
    pub fn report_reveal(&mut self, outcome: Outcome) {
        self.reveal_failed |= outcome == Outcome::Failed;
    }

    /// Shows (or replaces) the notice of one incident with Submit report and Dismiss
    /// (`showIncidentNotice`). `lead` replaces the kind's headline.
    pub fn show_incident_notice(&mut self, inc: IncidentView, lead: Option<&str>) {
        let id = format!("incidentNotice-{}", inc.id);
        self.incident_notice(inc, lead, id);
    }

    fn incident_notice(&mut self, inc: IncidentView, lead: Option<&str>, id: String) {
        let lead = lead.unwrap_or_else(|| incident_headline(inc.kind, inc.outcome));
        let text = format!("{lead} {REPORT_SAVED}");
        self.notice(id, text, vec![Act::Submit, Act::Dismiss], None, Some(inc));
    }

    fn notice(
        &mut self,
        id: String,
        text: String,
        acts: Vec<Act>,
        hide_at: Option<i64>,
        incident: Option<IncidentView>,
    ) {
        self.notices.retain(|n| n.id != id);
        self.notices.push(Notice {
            id,
            text,
            acts,
            hide_at,
            incident,
        });
    }

    fn clear(&mut self, id: &str) {
        self.notices.retain(|n| n.id != id);
    }

    /// [`Self::tick`] then [`Self::draw`], for a host that draws the notices where it ticks.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        now_ms: i64,
        turn: Turn,
    ) -> Vec<RecoveryRequest> {
        let mut out = self.tick(ctx, now_ms, turn);
        self.draw(ui, ctx, now_ms);
        out.append(&mut self.out);
        out
    }

    /// Advances the run without drawing and returns what the host must do. `turn` says whether
    /// the run's turn view is still on screen. A host calls it every frame, whatever it shows.
    pub fn tick(&mut self, ctx: &AreaCtx<'_>, now_ms: i64, turn: Turn) -> Vec<RecoveryRequest> {
        if turn == Turn::MovedOn {
            self.thread = startup::Thread::Used;
        }
        self.advance_startup(ctx, now_ms);
        self.advance(ctx, now_ms, turn);
        self.notices
            .retain(|n| n.hide_at.is_none_or(|t| now_ms < t));
        std::mem::take(&mut self.out)
    }

    /// Draws the notices and the Submit dialog. What their buttons ask comes back from the
    /// next [`Self::tick`].
    pub fn draw(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, now_ms: i64) {
        // Focus outside a modal is refused until egui forgets the closed modal layer.
        if let Some(id) = self.refocus
            && ui.memory(egui::Memory::top_modal_layer).is_none()
        {
            self.refocus = None;
            ui.memory_mut(|m| m.request_focus(id));
        }
        if self.reveal_failed {
            self.reveal_failed = false;
            ctx.toast(
                ToastOpts::new(
                    "Could not show the report",
                    "The report file could not be revealed in its folder.",
                )
                .tone(ToastTone::Warn)
                .timeout(5000.0),
            );
        }
        self.draw_notices(ui);
        self.draw_submit(ui, ctx, now_ms);
        if self.is_busy() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Whether [`Self::draw`] has anything to show.
    pub fn has_ui(&self) -> bool {
        !self.notices.is_empty()
            || self.submit.is_some()
            || self.refocus.is_some()
            || self.reveal_failed
    }

    /// Whether time alone will change something: the host keeps frames coming.
    pub fn is_busy(&self) -> bool {
        self.active.is_some()
            || self.finishing.is_some()
            || self.reload_at.is_some()
            || !matches!(
                self.startup,
                // A retry is seconds away: the bell's poll draws frames until then.
                startup::Startup::Idle | startup::Startup::Retry { .. } | startup::Startup::Done
            )
            || self.submit.as_ref().is_some_and(|s| s.report.is_some())
            || self.notices.iter().any(|n| n.hide_at.is_some())
    }

    /// The host reloaded after [`RecoveryRequest::ReloadWindow`]: the run's notice goes, as it
    /// does with the old page, and the new page looks for unseen incidents again.
    pub fn reloaded(&mut self) {
        self.clear(RUN_NOTICE);
        if matches!(self.startup, startup::Startup::Done) {
            self.startup = startup::Startup::Idle;
        }
    }
}

impl RecoverySupervisor {
    fn advance(&mut self, ctx: &AreaCtx<'_>, now: i64, turn: Turn) {
        if self.reload_at.is_some_and(|t| now >= t) {
            self.reload_at = None;
            self.out.push(RecoveryRequest::ReloadWindow);
        }
        if let Some((slot, deadline, _, _)) = &self.finishing {
            let reply = take(slot);
            if (reply.is_some() || now >= *deadline)
                && let Some((_, _, a, end)) = self.finishing.take()
            {
                let list = reply
                    .and_then(data)
                    .map(|d| incident_list(&d))
                    .unwrap_or_default();
                self.finish(ctx, now, &a, end, list);
            }
        }
        loop {
            let Some(a) = self.active.as_mut() else {
                return;
            };
            if turn == Turn::MovedOn && !a.phase.survives_move() {
                // The user moved on: stop quietly.
                self.active = None;
                self.clear(RUN_NOTICE);
                return;
            }
            match &mut a.phase {
                Phase::Apply(x) => {
                    let x = x.clone();
                    self.apply(ctx, now, x);
                }
                Phase::Sleep(t) => {
                    if now < *t {
                        return;
                    }
                    a.phase = Phase::Probe {
                        health: send(ctx, EngineCall::get("/api/session-health")),
                        status: send(ctx, EngineCall::get("/api/chat/status")),
                        got: [None, None],
                        deadline: now + PROBE_TIMEOUT_MS,
                    };
                }
                Phase::Probe {
                    health,
                    status,
                    got,
                    deadline,
                } => {
                    let late = now >= *deadline;
                    for (read, slot) in got.iter_mut().zip([&*health, &*status]) {
                        if read.is_none() {
                            *read = take(slot).map(|r| data(r).ok_or(()));
                        }
                        if read.is_none() && late {
                            *read = Some(Err(()));
                        }
                    }
                    let [Some(hr), Some(sr)] = got else {
                        return;
                    };
                    let probe: EngineProbe = probe_from(hr.as_ref().ok(), sr.as_ref().ok());
                    let (run, next) = a.run.clone().after_probe(probe);
                    a.run = run;
                    a.phase = Phase::Apply(next);
                }
                Phase::Host(r) => {
                    let Some(r) = r.take() else {
                        return;
                    };
                    let (run, x) = a.run.clone().after_remedy(r);
                    a.run = run;
                    a.phase = Phase::Apply(x);
                }
                Phase::Restart(deadline) => {
                    if now < *deadline {
                        return;
                    }
                    a.phase = Phase::Host(Some(Remedy::RestartEngine {
                        ok: false,
                        reason: Some("unavailable".to_owned()),
                    }));
                }
                Phase::Recover(slot, deadline) => {
                    let reply = take(slot);
                    if reply.is_none() && now < *deadline {
                        return;
                    }
                    let d = reply.and_then(data).unwrap_or(Json::Null);
                    let ok = d.get("ok").and_then(Json::as_bool) == Some(true);
                    if let Some(id) = d.get("incidentId").and_then(Json::as_str)
                        && is_incident_id(id)
                    {
                        a.incident_id = Some(id.to_owned());
                    }
                    let (run, x) = a.run.clone().after_remedy(Remedy::RecoverAgent(ok));
                    a.run = run;
                    a.phase = Phase::Apply(x);
                }
            }
        }
    }

    fn apply(&mut self, ctx: &AreaCtx<'_>, now: i64, x: Action) {
        if x.is_terminal() {
            if let Some(a) = self.active.take() {
                self.end(ctx, now, a, x);
            }
            return;
        }
        let Some(a) = self.active.as_mut() else {
            return;
        };
        let text = progress_text(&x).to_owned();
        a.phase = match x {
            Action::Probe { delay_ms } => Phase::Sleep(now + delay_ms),
            Action::Reattach => {
                self.out.push(RecoveryRequest::Reattach(a.id));
                Phase::Host(None)
            }
            Action::Resync => {
                self.out.push(RecoveryRequest::Resync(a.id));
                Phase::Host(None)
            }
            Action::RecoverAgent => Phase::Recover(
                send(ctx, EngineCall::post("/api/recovery/recover", "{}")),
                now + RECOVER_TIMEOUT_MS,
            ),
            _ => {
                self.engine_restart_used = true;
                self.out.push(RecoveryRequest::RestartEngine(a.id));
                Phase::Restart(now + RESTART_TIMEOUT_MS)
            }
        };
        self.notice(RUN_NOTICE.to_owned(), text, Vec::new(), None, None);
    }

    fn end(&mut self, ctx: &AreaCtx<'_>, now: i64, a: Active, end: Action) {
        if end == Action::Done(DoneHow::EngineRestarted) {
            // The engine behind this window was replaced: the page loads from it again, and
            // the new page offers the report.
            let text = done_text(DoneHow::EngineRestarted).to_owned();
            self.notice(RUN_NOTICE.to_owned(), text, Vec::new(), None, None);
            self.reload_at = Some(now + RELOAD_DELAY_MS);
            return;
        }
        if a.incident_id.is_some() || matches!(end, Action::GiveUp { .. }) {
            let slot = send(ctx, EngineCall::get("/api/incidents"));
            self.finishing = Some((slot, now + INCIDENTS_TIMEOUT_MS, a, end));
            self.advance(ctx, now, Turn::Current);
        } else {
            self.finish(ctx, now, &a, end, Vec::new());
        }
    }

    fn finish(
        &mut self,
        ctx: &AreaCtx<'_>,
        now: i64,
        a: &Active,
        end: Action,
        list: Vec<IncidentView>,
    ) {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "epoch ms fit f64 exactly"
        )]
        let since = a.started_at as f64 - INCIDENT_LOOKBACK_MS;
        let inc = list.into_iter().find(|i| match &a.incident_id {
            Some(id) => &i.id == id,
            None => !i.seen && i.created_at >= since,
        });
        if let Some(i) = &inc {
            mark_seen(ctx, &i.id);
        }
        match end {
            Action::Done(how) => {
                self.out.push(RecoveryRequest::Done);
                let text = done_text(how);
                match inc {
                    Some(i) => self.incident_notice(i, Some(text), RUN_NOTICE.to_owned()),
                    None => self.notice(
                        RUN_NOTICE.to_owned(),
                        text.to_owned(),
                        Vec::new(),
                        Some(now + DONE_HIDE_MS),
                        None,
                    ),
                }
            }
            Action::GiveUp { reason, detail } => {
                let mut acts = Vec::new();
                if inc.is_some() {
                    acts.push(Act::Submit);
                }
                if a.retry {
                    acts.push(Act::TryAgain);
                }
                let text = give_up_text(reason, detail.as_deref());
                let text = if inc.is_some() {
                    format!("{text} {REPORT_SAVED}")
                } else {
                    text.to_owned()
                };
                self.notice(RUN_NOTICE.to_owned(), text, acts, None, inc);
            }
            _ => {}
        }
    }

    fn draw_notices(&mut self, ui: &mut Ui) {
        let mut pressed = Vec::new();
        for (i, n) in self.notices.iter().enumerate() {
            if i > 0 {
                // Stacked notices keep their buttons apart.
                ui.add_space(4.0);
            }
            // A polite status region, as `incident_notice.ts:33` marks it.
            let region = UiBuilder::new()
                .id_salt(&n.id)
                .accessibility_role(Role::Status);
            ui.scope_builder(region, |ui| {
                ui.ctx()
                    .accesskit_node_builder(ui.unique_id(), |node| node.set_live(Live::Polite));
                // `.recovery-note`: the words wrap beside the buttons, they are not cut.
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for &act in n.acts.iter().rev() {
                            let label = if act == Act::Submit {
                                RichText::new(act.label()).strong()
                            } else {
                                RichText::new(act.label())
                            };
                            let resp = ui.button(label);
                            // Several notices stack: say which one the button is for.
                            let about = n.text.strip_suffix(REPORT_SAVED).unwrap_or(&n.text);
                            ui.ctx().accesskit_node_builder(resp.id, |node| {
                                node.set_description(about.trim_end());
                            });
                            // Every button of a notice ends in the stack closing up.
                            if clicked_once(&resp) {
                                pressed.push((n.id.clone(), act, resp.id));
                            }
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(egui::Label::new(&n.text).wrap());
                        });
                    });
                });
            });
        }
        for (id, act, from) in pressed {
            match act {
                Act::Submit => {
                    let inc = self
                        .notices
                        .iter()
                        .find(|n| n.id == id)
                        .and_then(|n| n.incident.clone());
                    if let Some(inc) = inc
                        && self.submit.is_none()
                    {
                        self.submit = Some(Submit {
                            inc,
                            can_reveal: self.can_reveal,
                            focused: false,
                            return_focus: from,
                            report: None,
                        });
                    }
                }
                Act::Dismiss => self.clear(&id),
                Act::TryAgain => {
                    self.clear(RUN_NOTICE);
                    self.out.push(RecoveryRequest::Retry);
                }
            }
        }
    }

    fn draw_submit(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, now: i64) {
        let Some(s) = self.submit.as_mut() else {
            return;
        };
        if let Some((slot, deadline)) = &s.report {
            let reply = take(slot);
            let late = now >= *deadline;
            if reply.is_some() || late {
                // Past the deadline the read is dropped, so a late answer never reaches the
                // clipboard.
                s.report = None;
            }
            let md = reply
                .filter(|_| !late)
                .and_then(data)
                .and_then(|d| d.get("markdown")?.as_str().map(str::to_owned));
            match md {
                Some(md) => {
                    ui.ctx().copy_text(md);
                    ctx.toast(
                        ToastOpts::new("Report copied", "Review it before you paste it anywhere.")
                            .timeout(3000.0),
                    );
                }
                None if s.report.is_none() => ctx.toast(
                    ToastOpts::new("Report unavailable", "The full report could not be read.")
                        .tone(ToastTone::Warn)
                        .timeout(5000.0),
                ),
                None => {}
            }
        }
        let mut pressed = None;
        let r = Modal::new(ui.scope_id().with("incident_submit"))
            .show(ui.ctx(), |ui| pressed = s.body(ui));
        let esc = r.is_top_modal && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let off_card = r.backdrop_response.clicked()
            && r.backdrop_response
                .interact_pointer_pos()
                .is_some_and(|p| !r.response.rect.contains(p));
        match pressed {
            Some("open") if !is_incident_issue_url(&s.inc.issue_url) => {
                ctx.toast(
                    ToastOpts::new(
                        "Link refused",
                        "This report's issue link does not point at the LUCID repository, so it was not opened.",
                    )
                    .tone(ToastTone::Danger)
                    .timeout(6000.0),
                );
            }
            Some("open") => {
                if ctx.open_external(&s.inc.issue_url).is_err() {
                    ctx.toast(
                        ToastOpts::new(
                            "Could not open the link",
                            "The issue page could not be opened in your browser.",
                        )
                        .tone(ToastTone::Info)
                        .timeout(6000.0),
                    );
                }
                mark_seen(ctx, &s.inc.id);
            }
            Some("show") => self
                .out
                .push(RecoveryRequest::ShowInFolder(s.inc.report_path.clone())),
            Some("copy") if is_incident_id(&s.inc.id) => {
                s.report = Some((
                    send(
                        ctx,
                        EngineCall::get(format!("/api/incidents/report?id={}", s.inc.id)),
                    ),
                    now + REPORT_TIMEOUT_MS,
                ));
            }
            Some("copy") => ctx.toast(
                ToastOpts::new("Report unavailable", "The full report could not be read.")
                    .tone(ToastTone::Warn)
                    .timeout(5000.0),
            ),
            _ => {}
        }
        if esc || off_card || pressed == Some("close") {
            self.refocus = Some(s.return_focus);
            self.submit = None;
        }
    }
}

impl Submit {
    /// The dialog card; the pressed button, if any.
    fn body(&mut self, ui: &mut Ui) -> Option<&'static str> {
        let mut pressed = None;
        ui.set_max_width(620.0);
        ui.label(RichText::new("Submit an incident report").heading());
        ui.label(
            "The report was redacted before it was saved. It contains no prompts, no chat transcripts, no API keys or tokens, no e-mail addresses, and no home folder path.",
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(RichText::new("GitHub issues are public.").strong());
            ui.label(
                " Only the summary below is prefilled in the new issue. The full report stays on this computer; review it before you attach it.",
            );
        });
        ui.add_space(4.0);
        one_line_label(ui, "Issue summary (prefilled)");
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                ui.label(RichText::new(&self.inc.issue_body).monospace());
            });
        });
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, "Not now").clicked() {
                pressed = Some("close");
            }
            if button(ui, "Copy full report").clicked() {
                pressed = Some("copy");
            }
            if self.can_reveal && button(ui, "Show report file").clicked() {
                pressed = Some("show");
            }
            let open = ui.button(RichText::new("Open GitHub issue").strong());
            if !self.focused {
                self.focused = true;
                open.request_focus();
            }
            if open.clicked() {
                pressed = Some("open");
            }
        });
        pressed
    }
}

/// `POST /api/incidents/seen`; the answer changes nothing on screen.
fn mark_seen(ctx: &AreaCtx<'_>, id: &str) {
    if is_incident_id(id) {
        let body = serde_json::json!({ "id": id }).to_string();
        ctx.engine().call(
            EngineCall::post("/api/incidents/seen", body),
            Box::new(|_| {}),
        );
    }
}
