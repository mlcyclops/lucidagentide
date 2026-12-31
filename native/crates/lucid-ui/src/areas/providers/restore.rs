// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Putting the user back on the model a lost sign-in displaced, once that sign-in lands (`app.ts`
//! `pollOauthThenRefresh` and `restoreDisplacedModel`). Each engine reply carries the job to the
//! next step, so sign-ins that land together do not mix.

use std::sync::{Arc, Mutex, PoisonError};

use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::ProvidersChanged;
use super::picker::{
    Claude, ModelConfig, clean_model_name, privacy_toast, reply_data, unavailable_reason,
};
use super::relogin::human_model_id;
use crate::areas::chat::is_idle;
use crate::areas::omp_lists::FRESH_CONFIG;
use crate::areas::{AreaCtx, EngineCall, EngineError, ShellEvent};

/// A landed sign-in that displaced a model.
#[derive(Debug)]
pub(super) struct Landed {
    /// The card's OAuth id.
    pub(super) oauth_id: String,
    /// The provider's short name.
    pub(super) name: String,
    /// The model to go back to.
    pub(super) target: String,
    /// What the model lists are told.
    pub(super) change: ProvidersChanged,
    /// Title and body of the toast when no switch is announced.
    pub(super) toast: (String, String),
    /// Whether a Claude account is connected now.
    pub(super) claude: Claude,
    /// The pick made during the outage, once read.
    pub(super) kept: String,
}

#[derive(Debug)]
enum Msg {
    Role(Landed, Role),
    Kept(Landed, String),
    Written(Landed),
    Turn(Landed, Turn),
    Config(Landed, ModelConfig),
    Switched(Landed, ModelConfig, Confirmed),
    /// The "Keep" button's pick was answered.
    KeptSet(Confirmed),
}

/// Whether the user is the "Lucid agent" role, whose model the tiers choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Agent,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Runs,
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirmed {
    Yes,
    No,
}

/// The "Keep" button of the last "Back on" toast, the model it keeps and that model's name.
#[derive(Debug)]
struct Keep {
    action: ToastAction,
    model: String,
    label: String,
}

/// The restores under way.
#[derive(Debug, Default)]
pub(super) struct Restore {
    inbox: Arc<Mutex<Vec<Msg>>>,
    keep: Option<Keep>,
}

impl Restore {
    pub(super) fn start(&self, ctx: &AreaCtx<'_>, landed: Landed) {
        self.call(ctx, EngineCall::get("/api/settings"), |r| {
            let agent = r.is_ok_and(|d| d["role"] == "lucid-agent");
            Msg::Role(landed, if agent { Role::Agent } else { Role::Other })
        });
    }

    /// Whether a step is still under way or the "Keep" button is still on screen.
    pub(super) fn pending(&self) -> bool {
        Arc::strong_count(&self.inbox) > 1
            || !self
                .inbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
            || self.keep.as_ref().is_some_and(|k| k.action.is_offered())
    }

    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        f: impl FnOnce(Result<Value, EngineError>) -> Msg + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |res| {
                let m = f(reply_data(res));
                inbox.lock().unwrap_or_else(PoisonError::into_inner).push(m);
            }),
        );
    }

    /// A write whose answer changes nothing.
    fn send(ctx: &AreaCtx<'_>, path: &str, body: &Value) {
        ctx.engine()
            .call(EngineCall::post(path, body.to_string()), Box::new(|_| {}));
    }

    fn set_model(
        &self,
        ctx: &AreaCtx<'_>,
        value: &str,
        f: impl FnOnce(Confirmed) -> Msg + Send + 'static,
    ) {
        let body = json!({ "configId": "model", "value": value }).to_string();
        let value = value.to_owned();
        // A refused switch still answers ok, with the model that runs.
        self.call(ctx, EngineCall::post("/api/setConfig", body), move |r| {
            f(
                if r.is_ok_and(|d| ModelConfig::from_json(&d).current == value) {
                    Confirmed::Yes
                } else {
                    Confirmed::No
                },
            )
        });
    }

    /// Takes a press of "Keep" and runs the next step of each landed reply.
    pub(super) fn step(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(keep) = &self.keep {
            if keep.action.take_press() {
                // A deliberate pick: it is the sticky default again.
                Self::send(ctx, "/api/model/chosen", &json!({ "value": keep.model }));
                self.set_model(ctx, &keep.model, Msg::KeptSet);
                if let Some(warning) = privacy_toast(&keep.model, &keep.label) {
                    ctx.toast(warning);
                }
            }
            if !keep.action.is_offered() {
                self.keep = None;
            }
        }
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for m in msgs {
            match m {
                Msg::Role(job, Role::Agent) => Self::finish(ctx, job),
                Msg::Role(job, Role::Other) => {
                    self.call(ctx, EngineCall::get("/api/model/chosen"), |r| {
                        let kept = r.ok().and_then(|d| d.as_str().map(str::to_owned));
                        Msg::Kept(job, kept.unwrap_or_default())
                    });
                }
                Msg::Kept(mut job, kept) => {
                    job.kept = kept;
                    // Before the agent restarts: the new session lands on the sticky pick.
                    let body = json!({ "value": job.target }).to_string();
                    self.call(ctx, EngineCall::post("/api/model/chosen", body), |_| {
                        Msg::Written(job)
                    });
                }
                Msg::Written(job) if job.change == ProvidersChanged::FirstSignIn => {
                    let inbox = Arc::clone(&self.inbox);
                    ctx.engine().call(
                        EngineCall::get("/api/chat/status"),
                        Box::new(move |r| {
                            let idle = r.is_ok_and(|body| is_idle(&body));
                            let turn = if idle { Turn::Idle } else { Turn::Runs };
                            inbox
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push(Msg::Turn(job, turn));
                        }),
                    );
                }
                Msg::Written(job) | Msg::Turn(job, Turn::Runs) => self.read_config(ctx, job),
                // The first sign-in of a provider, which the engine may not have noticed: the agent
                // starts again here, so the list read back is the new one.
                Msg::Turn(mut job, Turn::Idle) => {
                    self.call(
                        ctx,
                        EngineCall::post("/api/config/refresh", "{}"),
                        move |r| match r {
                            Ok(d) => {
                                job.change = ProvidersChanged::Known;
                                Msg::Config(job, ModelConfig::from_json(&d))
                            }
                            // The picker's own restart tries again.
                            Err(_) => Msg::Turn(job, Turn::Runs),
                        },
                    );
                }
                Msg::Config(job, cfg) => self.restore(ctx, job, cfg),
                Msg::Switched(job, cfg, Confirmed::Yes) => {
                    Self::forget(ctx, &job);
                    self.announce(ctx, job, &cfg);
                }
                // The old model still runs: the pick comes back and the memory stays.
                Msg::Switched(job, _, Confirmed::No) => {
                    if !job.kept.is_empty() {
                        Self::send(ctx, "/api/model/chosen", &json!({ "value": job.kept }));
                    }
                    Self::finish(ctx, job);
                    // Last, so it is the toast in front.
                    unconfirmed(ctx);
                }
                Msg::KeptSet(confirmed) => {
                    if confirmed == Confirmed::No {
                        unconfirmed(ctx);
                    }
                    ctx.raise(ShellEvent::of(ProvidersChanged::Known));
                }
            }
        }
    }

    fn read_config(&self, ctx: &AreaCtx<'_>, job: Landed) {
        self.call(ctx, EngineCall::get(FRESH_CONFIG), |r| {
            let cfg = r.map(|d| ModelConfig::from_json(&d)).unwrap_or_default();
            Msg::Config(job, cfg)
        });
    }

    fn restore(&mut self, ctx: &AreaCtx<'_>, job: Landed, cfg: ModelConfig) {
        let offered = cfg.options.iter().any(|o| o.value == job.target);
        if !offered || unavailable_reason(&job.target, job.claude).is_some() {
            // Retired, or omp is still warming: the outage pick comes back, the memory stays.
            if !job.kept.is_empty() {
                Self::send(ctx, "/api/model/chosen", &json!({ "value": job.kept }));
            }
            Self::finish(ctx, job);
            return;
        }
        if cfg.current == job.target {
            Self::forget(ctx, &job);
            self.announce(ctx, job, &cfg);
        } else {
            let target = job.target.clone();
            self.set_model(ctx, &target, |c| Msg::Switched(job, cfg, c));
        }
    }

    /// The displaced model is in use again: the engine drops its memory of it.
    fn forget(ctx: &AreaCtx<'_>, job: &Landed) {
        Self::send(
            ctx,
            "/api/auth/relogin-restored",
            &json!({ "oauthId": job.oauth_id }),
        );
    }

    /// "Back on X" when the model in use changed from the outage pick.
    fn announce(&mut self, ctx: &AreaCtx<'_>, job: Landed, cfg: &ModelConfig) {
        if job.kept.is_empty() || job.kept == job.target {
            Self::finish(ctx, job);
            return;
        }
        let label = |value: &str| {
            cfg.options.iter().find(|o| o.value == value).map_or_else(
                || human_model_id(value),
                |o| clean_model_name(&o.name).to_owned(),
            )
        };
        let kept = label(&job.kept);
        let action = ToastAction::new(format!("Keep {kept}"));
        ctx.toast(
            ToastOpts::new(
                format!("Back on {}", label(&job.target)),
                format!(
                    "You logged in to {} again, so new turns use the model you had before.",
                    job.name
                ),
            )
            .action(ToastAction::new("OK"))
            .action(action.clone())
            .timeout(10_000.0),
        );
        self.keep = Some(Keep {
            action,
            model: job.kept,
            label: kept,
        });
        ctx.raise(ShellEvent::of(job.change));
    }

    /// The plain "connected" toast, with no switch to announce.
    fn finish(ctx: &AreaCtx<'_>, job: Landed) {
        ctx.raise(ShellEvent::of(job.change));
        ctx.toast(ToastOpts::new(job.toast.0, job.toast.1).timeout(6000.0));
    }
}

/// `applyConfig`'s warning for a switch the engine did not acknowledge.
fn unconfirmed(ctx: &AreaCtx<'_>) {
    ctx.toast(
        ToastOpts::new(
            "Couldn't confirm Model",
            "The backend didn't acknowledge the change - it may not have applied. Try again if new turns don't use it.",
        )
        .tone(ToastTone::Warn)
        .timeout(4200.0),
    );
}
