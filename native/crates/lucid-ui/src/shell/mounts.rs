// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The parts of the chrome that are no area of their own: the "Needs you" bell, About, What's
//! new, the update card and the recovery supervisor. The shell drives them whatever area is open.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{Rect, Ui};
use serde_json::Value as Json;

use super::memory::MemoryPanel;
use super::security::SecurityPanel;
use crate::areas::jobs::about::{
    AboutPanel, UpdateCard, UpdateState, WhatsNewDecision, WhatsNewInput,
};
use crate::areas::jobs::attention::AttentionBell;
use crate::areas::jobs::recovery::{
    EngineRestart, Outcome, RecoveryRequest, RecoverySupervisor, RunId, Turn,
};
use crate::areas::{
    AreaCtx, EngineCall, RecoveryEvent, RecoveryMsg, Relaunch, RelaunchOutcome, RelaunchTicket,
    ShellEvent,
};

/// `window.setTimeout(decide, 1200)` in `maybeWhatsNew`.
const WHATS_NEW_AFTER: f64 = 1.2;
/// Its retry while something else is on screen.
const WHATS_NEW_RETRY: f64 = 1.5;

/// Reveals a file in its folder; false when it could not.
pub type Reveal = Box<dyn Fn(&str) -> bool>;

/// The boot reads What's new needs: build info, settings and sign-in state.
const BOOT_PATHS: [&str; 3] = ["/api/build-info", "/api/settings", "/api/auth"];

/// Replies to [`BOOT_PATHS`]: `None` not yet, `Some(Json::Null)` failed.
type BootReplies = Arc<Mutex<[Option<Json>; 3]>>;

/// Where the once-a-launch What's new decision stands.
#[derive(Debug)]
enum Boot {
    /// The engine has not been asked.
    Idle,
    Asking(BootReplies),
    /// Decide at egui time `at`.
    Due {
        version: String,
        seen: Option<String>,
        first_run: bool,
        at: f64,
    },
    Done,
}

/// Everything mounted by the shell itself.
pub(super) struct Mounts {
    pub(super) bell: AttentionBell,
    pub(super) about: AboutPanel,
    pub(super) card: UpdateCard,
    pub(super) recovery: RecoverySupervisor,
    pub(super) security: SecurityPanel,
    pub(super) memory: MemoryPanel,
    reveal: Option<Reveal>,
    /// The engine restart a run waits for.
    restart: Option<(RunId, RelaunchTicket)>,
    /// Settings answered; the shell takes it once.
    pub(super) settings_landed: bool,
    /// A run was in flight at the end of the last frame.
    was_active: bool,
    /// Wall clock ms at egui time zero, so the run's clock follows the frame clock.
    epoch_ms: Option<i64>,
    boot: Boot,
}

impl fmt::Debug for Mounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mounts")
            .field("bell", &self.bell)
            .field("about", &self.about)
            .field("card", &self.card)
            .field("recovery", &self.recovery)
            .field("security", &self.security)
            .field("memory", &self.memory)
            .finish_non_exhaustive()
    }
}

impl Default for Mounts {
    fn default() -> Self {
        Self {
            bell: AttentionBell::new(),
            settings_landed: false,
            about: AboutPanel::new(lucid_base::version::APP_VERSION),
            card: UpdateCard::new(),
            recovery: RecoverySupervisor::new(),
            security: SecurityPanel::default(),
            memory: MemoryPanel::default(),
            reveal: None,
            restart: None,
            was_active: false,
            epoch_ms: None,
            boot: Boot::Idle,
        }
    }
}

impl Mounts {
    /// The first settings read is back, or failed: what covers the window at the start can show.
    pub(super) fn knows_first(&self) -> bool {
        matches!(self.boot, Boot::Due { .. } | Boot::Done)
    }

    /// Offers "Show report file" on incident reports, revealing them with `reveal`.
    pub(super) fn set_reveal(&mut self, reveal: Reveal) {
        self.recovery = RecoverySupervisor::desktop();
        self.reveal = Some(reveal);
    }

    pub(super) fn set_update_state(&mut self, state: Option<UpdateState>) {
        self.card.set_state(state);
    }

    /// Epoch ms of the frame at egui time `time`.
    pub(super) fn now_ms(&mut self, time: f64) -> i64 {
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "frame time in ms fits i64"
        )]
        let elapsed = (time * 1000.0) as i64;
        let zero = *self.epoch_ms.get_or_insert_with(|| {
            let wall = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|d| i64::try_from(d.as_millis()).ok())
                .unwrap_or(0);
            wall - elapsed
        });
        zero + elapsed
    }

    /// Feeds the supervisor what the conversation said, advances it and acts on its requests.
    /// Call after every area drew.
    pub(super) fn drive_recovery(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, now: i64) {
        let mut out = Vec::new();
        let mut triggered = false;
        // Whether a run that starts now holds the Reconnect banner.
        let mut started = None;
        for msg in ctx.take_recovery() {
            match msg {
                RecoveryMsg::Trigger(trigger, opts) => {
                    triggered = true;
                    if self.recovery.trigger(trigger, opts, now) {
                        started = Some(opts.waiting);
                    }
                }
                RecoveryMsg::MovedOn => {
                    out.append(&mut self.recovery.tick(ctx, now, Turn::MovedOn));
                }
                RecoveryMsg::Remedy(run, outcome) => self.recovery.remedy_result(run, outcome),
            }
        }
        if let Some((run, ticket)) = self.restart
            && let Some(outcome) = ctx.relaunch_result(ticket)
        {
            self.restart = None;
            self.recovery
                .engine_restart_result(run, Some(restart_answer(&outcome)));
        }
        out.append(&mut self.recovery.tick(ctx, now, Turn::Current));
        super::signals::set_restoring(ui.ctx(), self.recovery.is_restoring());
        let mut events: Vec<_> = started
            .map(|holds_banner| RecoveryEvent::Started { holds_banner })
            .into_iter()
            .collect();
        for request in out {
            match request {
                RecoveryRequest::Reattach(run) => events.push(RecoveryEvent::Reattach(run)),
                RecoveryRequest::Resync(run) => events.push(RecoveryEvent::Resync(run)),
                RecoveryRequest::Retry => events.push(RecoveryEvent::Retry),
                // The chat gives a refused prompt back itself; nothing more to add.
                RecoveryRequest::Done => {}
                RecoveryRequest::RestartEngine(run) => {
                    self.restart = Some((run, ctx.relaunch(Relaunch::Engine)));
                }
                RecoveryRequest::ReloadWindow => {
                    events.push(RecoveryEvent::EngineReplaced);
                    self.recovery.reloaded();
                }
                RecoveryRequest::ShowInFolder(path) => {
                    let shown = self.reveal.as_ref().is_some_and(|r| r(&path));
                    self.recovery.report_reveal(if shown {
                        Outcome::Worked
                    } else {
                        Outcome::Failed
                    });
                }
            }
        }
        let active = self.recovery.is_active();
        // A refused trigger (budget spent) starts no run: a held banner still comes back.
        if !active && (self.was_active || triggered) {
            events.push(RecoveryEvent::Ended);
        }
        self.was_active = active;
        // Events land, and new notices draw, on the next frame.
        if !events.is_empty() || triggered {
            ui.ctx().request_repaint();
        } else if self.recovery.is_busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        for e in events {
            ctx.raise(ShellEvent::Recovery(e));
        }
    }

    /// The rail's About button; a press opens About.
    pub(super) fn about_button(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if crate::areas::jobs::about::rail_about_button(ui, ctx, &self.card).clicked() {
            self.about.open();
        }
    }

    /// About or What's new, then the update card parked clear of `avoid`.
    pub(super) fn overlays(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, avoid: &[Rect]) {
        self.about.ui(ui, ctx);
        // Nor is it in a picture sent to a phone (`body.lucid-capturing .upd-card`).
        if self.about.is_open()
            || ui.memory(egui::Memory::top_modal_layer).is_some()
            || crate::areas::remote::phone::capturing(ui.ctx())
        {
            self.card.ui_behind_modal(ui);
        } else {
            self.card.ui(ui, ctx, avoid);
        }
    }

    /// The What's new popup after an upgrade (`maybeWhatsNew`): asks the engine once, waits, and
    /// decides when neither a dialog nor the tour is up and nobody types (`busy`).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "one fact about the window that only the shell has"
    )]
    pub(super) fn whats_new(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, busy: bool) {
        let time = ui.input(|i| i.time);
        match &mut self.boot {
            Boot::Idle if ctx.engine().is_running() => {
                let replies = BootReplies::default();
                for (i, path) in BOOT_PATHS.into_iter().enumerate() {
                    let replies = Arc::clone(&replies);
                    let repaint = ui.ctx().clone();
                    ctx.engine().call(
                        EngineCall::get(path),
                        Box::new(move |r| {
                            let data = r
                                .ok()
                                .and_then(|b| lucid_base::json::parse(&b).ok())
                                .and_then(|mut j| j.get_mut("data").map(Json::take))
                                .unwrap_or_default();
                            replies.lock().unwrap_or_else(PoisonError::into_inner)[i] = Some(data);
                            repaint.request_repaint();
                        }),
                    );
                }
                self.boot = Boot::Asking(replies);
                ui.ctx().request_repaint();
            }
            Boot::Idle | Boot::Done => {}
            Boot::Asking(replies) => {
                let got = replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                let [Some(build), Some(settings), Some(auth)] = got else {
                    return;
                };
                let Some(version) = build["version"].as_str() else {
                    self.boot = Boot::Done;
                    return;
                };
                self.about.set_version(version);
                if settings.is_null() {
                    self.boot = Boot::Done;
                    return;
                }
                self.settings_landed = true;
                let recorded = settings["whatsNewSeen"].as_str();
                self.boot = Boot::Due {
                    version: version.to_owned(),
                    // An install from before the popup: the previous run's version stands in.
                    seen: recorded
                        .or_else(|| auth["upgradedFrom"].as_str())
                        .map(str::to_owned),
                    first_run: recorded.is_none() && settings["role"].is_null(),
                    at: time + WHATS_NEW_AFTER,
                };
                ui.ctx()
                    .request_repaint_after(Duration::from_secs_f64(WHATS_NEW_AFTER));
            }
            Boot::Due {
                version,
                seen,
                first_run,
                at,
            } => {
                if time < *at {
                    ui.ctx()
                        .request_repaint_after(Duration::from_secs_f64(*at - time));
                    return;
                }
                let mut input = WhatsNewInput::new(version);
                input.seen = seen.as_deref();
                input.first_run = *first_run;
                input.onboarding_active =
                    busy || ui.memory(egui::Memory::top_modal_layer).is_some();
                if self.about.launch_whats_new(ctx, &input) == WhatsNewDecision::Wait {
                    *at = time + WHATS_NEW_RETRY;
                    ui.ctx()
                        .request_repaint_after(Duration::from_secs_f64(WHATS_NEW_RETRY));
                } else {
                    self.boot = Boot::Done;
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}

/// Main's `EngineRestartView` for how the relaunch ended.
fn restart_answer(outcome: &RelaunchOutcome) -> EngineRestart {
    let reason = match outcome {
        RelaunchOutcome::Healthy => "restarted",
        RelaunchOutcome::LeftRunning => "engine-healthy",
        RelaunchOutcome::TooManyRestarts => "rate-limited",
        RelaunchOutcome::NotPossible(_) => "unavailable",
        RelaunchOutcome::Failed(_) => "start-failed",
    };
    EngineRestart {
        ok: *outcome == RelaunchOutcome::Healthy,
        reason: reason.to_owned(),
        incident_id: None,
    }
}
