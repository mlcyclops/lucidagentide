// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The first-run chain (`app.ts` `runOnboarding`): role, work email, the Government/CUI question
//! and setup, then "Connect an AI provider". Each step is asked only when the engine's answer says
//! it is still open; a read that failed asks nothing and saves nothing.

use egui::{
    Color32, Context, CursorIcon, Id, Key, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{
    Button, ButtonKind, Dialog, Settling, TextInput, dialog_actions, dialog_header, settling,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::{NOTE, TypeStyle};
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone, hold_toasts, tooltip};
use serde_json::{Value, json};

use super::{ANSWER_WITHIN, Inbox, Repeat, keep_all, place, send, take, wake_at};
use crate::areas::omp_lists::FRESH_CONFIG;
use crate::areas::providers::auth::AuthStatus;
use crate::areas::providers::hub::configured_provider_count;
use crate::areas::providers::picker::ModelConfig;
use crate::areas::providers::picker_families::{is_gov_model, top_model};
use crate::areas::providers::role_icons::{Motion, Role as UserRole, paint_role};
use crate::areas::providers::{ModelsRefreshed, ProvidersChanged};
use crate::areas::settings::security::gov_onboarding::{
    CIV_ASKSAGE_BASE, GovAnswer, GovOnboardingInput, GovOnboardingStep, GovSetupDialog,
    GovSetupOutcome, GovSetupPlan, decide_gov_onboarding, gov_setup_toast, plan_gov_setup,
};
use crate::areas::settings::{POLICY_DAMAGED, POLICY_IGNORED};
use crate::areas::{AreaCtx, AreaId, EngineCall, ShellEvent};

/// Where "I'll do it later" is remembered (`first_run.ts` `PROV_LATER_KEY`).
pub const PROV_LATER_KEY: &str = "lucid.provPromptLater";
/// The connect guide (`docs_links.ts`).
const CONNECT_DOCS: &str = "https://docs.lucid-agents.com/connect/";
/// The role cards stand in two columns in a window wider than this.
const TWO_COLUMNS: f32 = 700.0;

/// The wire word and the card text of each role (`tour.ts` `ROLE_META`).
const ROLES: [(UserRole, &str, &str, &str); 5] = [
    (
        UserRole::Developer,
        "developer",
        "Chat + Memory",
        "Flow-state telemetry. Security stays out of the way until something blocks.",
    ),
    (
        UserRole::Security,
        "security",
        "Security queue",
        "Quarantine, findings, approvals, and the audit sink - always up front.",
    ),
    (
        UserRole::Manager,
        "manager",
        "Cost + delivery",
        "Spend, savings, and loop throughput. Security as a rollup, not raw noise.",
    ),
    (
        UserRole::Executive,
        "executive",
        "Posture + spend",
        "A few reassurance signals and the engineering brief. Nothing operational.",
    ),
    (
        UserRole::LucidAgent,
        "lucid-agent",
        "The immersive stage",
        "Hands-free conversation with LUCID itself - rails away, voice in, the stage on.",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Settings,
    Managed,
    Asksage,
    Auth,
    Role,
    Email,
    Skip,
    GovAnswer,
    /// The CIV endpoint saved as the setup dialog opens, or by "I'll add it later".
    Base,
    Later,
    Key,
    Lockdown,
    Config,
    Model,
}

/// What `/api/settings` `attribution` says.
#[derive(Debug, Clone, Default)]
struct Attribution {
    decided: bool,
    workstation: String,
    allow_skip: bool,
    managed: bool,
    org: String,
    domains: Vec<String>,
}

impl Attribution {
    fn from_json(v: &Value) -> Self {
        let text = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        Self {
            decided: v.get("decided").and_then(Value::as_bool) != Some(false),
            workstation: text("workstation"),
            allow_skip: v.get("allowSkip").and_then(Value::as_bool) != Some(false),
            managed: v.get("managed").and_then(Value::as_bool) == Some(true),
            org: text("orgName"),
            domains: v
                .get("allowedDomains")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
        }
    }

    /// `emailDomainOk`.
    fn domain_ok(&self, email: &str) -> bool {
        let e = email.to_lowercase();
        self.domains.is_empty()
            || self.domains.iter().any(|d| {
                let d = d.to_lowercase();
                e.ends_with(&format!("@{}", d.strip_prefix('@').unwrap_or(&d)))
            })
    }

    fn org_name(&self) -> &str {
        if self.org.is_empty() {
            "your organization"
        } else {
            &self.org
        }
    }
}

/// `isValidEmail`: `^[^\s@]+@[^\s@]+\.[^\s@]+$`.
pub fn is_valid_email(s: &str) -> bool {
    let s = s.trim();
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !s.chars().any(char::is_whitespace)
        && !local.is_empty()
        && !domain.contains('@')
        && domain
            .char_indices()
            .any(|(i, c)| c == '.' && i > 0 && i + 1 < domain.len())
}

/// What the boot reads said.
#[derive(Debug, Default)]
struct Facts {
    settings: Option<Result<Value, String>>,
    managed: Option<Result<Value, String>>,
    asksage: Option<Result<Value, String>>,
    /// Configured providers; `Err` when unreadable.
    auth: Option<Result<Value, String>>,
}

#[derive(Debug, Default)]
enum Step {
    /// The boot reads are out, or the next one waits for its answer.
    #[default]
    Loading,
    Role,
    Email {
        text: String,
        error: String,
        focused: bool,
    },
    Gov,
    GovSetup {
        dialog: GovSetupDialog,
        error: String,
        /// The plan being saved, without its key.
        plan: Option<GovSetupPlan>,
    },
    Provider,
    Done,
}

/// The first-run chain's state.
#[derive(Debug, Default)]
pub(super) struct FirstRun {
    /// Replies by tag and, for a save, its number.
    inbox: Inbox<(Tag, u64)>,
    boot: Repeat,
    facts: Facts,
    step: Step,
    attribution: Attribution,
    /// "Open Settings" on the policy toasts, once they were said.
    policy_settings: Option<ToastAction>,
    saves: u64,
    /// The number of the save in flight, and the egui time it gives up at.
    waiting: Option<(u64, f64)>,
    /// The rule of the open dialog: just come up, it takes no input yet.
    settling: Settling,
    lockdown_on: bool,
    /// The role was asked here: this is a first run.
    welcomed: bool,
}

/// Cuts the auth reply to the number of configured providers: no account detail is kept.
#[expect(
    clippy::needless_pass_by_value,
    reason = "the `send` callback takes the reply"
)]
fn keep_count(v: Value) -> Value {
    if v.get("majors").is_none() {
        return Value::Null;
    }
    json!(configured_provider_count(Some(&AuthStatus::from_json(&v))))
}

fn keep_nothing(_: Value) -> Value {
    Value::Null
}

/// `announcePolicy`: said once at start; Settings keeps showing it. Returns the toasts' "Open
/// Settings", when there was something to say.
fn announce_policy(ctx: &AreaCtx<'_>, managed: &Value) -> Option<ToastAction> {
    let text = |key: &str| managed[key].as_str().filter(|v| !v.is_empty());
    let (damaged, ignored) = (text("damaged"), text("ignoredVariablePath"));
    if damaged.is_none() && ignored.is_none() {
        return None;
    }
    let open = ToastAction::new("Open Settings");
    let toast = |title, desc: String| {
        ToastOpts::new(title, desc)
            .action(open.clone())
            .action(ToastAction::new("Close"))
    };
    if let Some(path) = ignored {
        let desc = format!("{path} {POLICY_IGNORED}");
        ctx.toast(toast("A policy file is not used", desc).timeout(12_000.0));
    }
    if let Some(path) = damaged {
        let why = text("reason").unwrap_or_default();
        let desc = format!("{path} ({why}). {POLICY_DAMAGED}");
        ctx.toast(toast("The company policy cannot be read", desc).tone(ToastTone::Danger));
    }
    Some(open)
}

impl FirstRun {
    pub(super) fn modal_open(&self) -> bool {
        !matches!(self.step, Step::Loading | Step::Done)
    }

    /// Takes "the setup turned lockdown on".
    pub(super) fn take_lockdown_on(&mut self) -> bool {
        std::mem::take(&mut self.lockdown_on)
    }

    fn get(&self, ctx: &AreaCtx<'_>, tag: Tag, path: &str, keep: fn(Value) -> Value) {
        send(ctx, &self.inbox, (tag, 0), EngineCall::get(path), keep);
    }

    fn post(&self, ctx: &AreaCtx<'_>, tag: Tag, path: &str, body: impl Into<String>) {
        let call = EngineCall::post(path, body);
        let keep = if tag == Tag::Key {
            keep_nothing
        } else {
            keep_all
        };
        send(ctx, &self.inbox, (tag, self.saves), call, keep);
    }

    /// A save the dialog waits for.
    fn save(
        &mut self,
        ctx: &AreaCtx<'_>,
        egui: &Context,
        tag: Tag,
        path: &str,
        body: impl Into<String>,
    ) {
        self.saves += 1;
        self.waiting = Some((self.saves, egui.input(|i| i.time) + ANSWER_WITHIN));
        egui.request_repaint();
        self.post(ctx, tag, path, body);
    }

    fn boot(&mut self, ctx: &AreaCtx<'_>, now: f64) {
        self.boot.start(now);
        self.facts = Facts::default();
        self.get(ctx, Tag::Settings, "/api/settings", keep_all);
        self.get(ctx, Tag::Managed, "/api/managed", keep_all);
        self.get(ctx, Tag::Asksage, "/api/asksage", keep_all);
        self.get(ctx, Tag::Auth, "/api/auth", keep_count);
    }

    /// Starts the chain once every boot read answered.
    fn decide(&mut self, ctx: &AreaCtx<'_>, egui: &Context) {
        let f = &self.facts;
        let (Some(settings), Some(managed), Some(asksage), Some(_)) =
            (&f.settings, &f.managed, &f.asksage, &f.auth)
        else {
            return;
        };
        let (Ok(settings), Ok(managed), Ok(_)) = (settings, managed, asksage) else {
            self.boot.failed(egui.input(|i| i.time));
            self.facts = Facts::default();
            return;
        };
        self.boot.answered();
        self.attribution = settings.get("attribution").map_or_else(
            || Attribution {
                decided: true,
                ..Attribution::default()
            },
            Attribution::from_json,
        );
        self.policy_settings = announce_policy(ctx, managed);
        if settings.get("role").is_some_and(Value::is_null) {
            self.step = Step::Role;
        } else {
            self.ask_email(ctx);
        }
    }

    fn policy_damaged(&self) -> bool {
        matches!(&self.facts.managed, Some(Ok(m)) if m["damaged"].as_str().is_some_and(|d| !d.is_empty()))
    }

    fn ask_email(&mut self, ctx: &AreaCtx<'_>) {
        // While the policy is damaged the engine accepts no work email, so asking would trap.
        if self.attribution.decided || self.policy_damaged() {
            self.ask_gov(ctx);
        } else {
            self.step = Step::Email {
                text: String::new(),
                error: String::new(),
                focused: false,
            };
        }
    }

    fn managed_gov_locked(&self) -> bool {
        matches!(&self.facts.managed, Some(Ok(m)) if m["asksageOnly"] == true)
    }

    fn ask_gov(&mut self, ctx: &AreaCtx<'_>) {
        // A settings reply without the answer field asks nothing.
        let decided = !matches!(
            &self.facts.settings,
            Some(Ok(s)) if s.get("govconCui").is_some_and(Value::is_null)
        );
        let managed_gov_locked = self.managed_gov_locked();
        match decide_gov_onboarding(GovOnboardingInput {
            decided,
            managed_gov_locked,
        }) {
            GovOnboardingStep::Ask => {
                self.step = Step::Gov;
                return;
            }
            GovOnboardingStep::AutoEnable => {
                self.post(
                    ctx,
                    Tag::GovAnswer,
                    "/api/settings",
                    json!({ "govconCui": true }).to_string(),
                );
            }
            _ => {}
        }
        self.ask_provider(ctx);
    }

    fn ask_provider(&mut self, ctx: &AreaCtx<'_>) {
        let locked = self.locked();
        let none = matches!(&self.facts.auth, Some(Ok(n)) if n.as_u64() == Some(0));
        let later = ctx.prefs().get(PROV_LATER_KEY).as_deref() == Some("1");
        self.step = if !locked && none && !later {
            Step::Provider
        } else {
            Step::Done
        };
    }

    /// Lands replies and draws the open step. `under` tells that another dialog lies on top of it.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether a dialog lies on top"
    )]
    pub(super) fn show(&mut self, egui: &Context, ctx: &AreaCtx<'_>, under: bool) {
        let now = egui.input(|i| i.time);
        if self
            .policy_settings
            .as_ref()
            .is_some_and(ToastAction::take_press)
        {
            ctx.raise(ShellEvent::SettingsTarget("profile"));
            ctx.open(AreaId::Settings);
        }
        if self.boot.latest == 0 || self.boot.due(now) {
            self.boot(ctx, now);
        }
        for ((tag, n), r) in take(&self.inbox) {
            self.land(ctx, egui, tag, n, r);
        }
        self.boot.wake(egui, now);
        match self.waiting {
            Some((_, at)) if now >= at => {
                self.waiting = None;
                self.failed("The engine did not answer. Try again.".to_owned());
            }
            Some((_, at)) => wake_at(egui, at),
            None => {}
        }
        let step = match self.step {
            Step::Loading | Step::Done => return,
            Step::Role => "role",
            Step::Email { .. } => "email",
            Step::Gov => "gov",
            Step::GovSetup { .. } => "setup",
            Step::Provider => "provider",
        };
        self.settling = if under {
            Settling::covered()
        } else {
            settling(egui, place(), step)
        };
        // A first run is read first: what was to be said is said after it. Someone set up long
        // ago is asked a single step, and hears at once what is wrong.
        self.welcomed |= matches!(self.step, Step::Role);
        if self.welcomed {
            hold_toasts(egui);
        }
        match self.step {
            Step::Loading | Step::Done => {}
            Step::Role => self.role_dialog(egui, ctx),
            Step::Email { .. } => self.email_dialog(egui, ctx),
            Step::Gov => self.gov_dialog(egui, ctx),
            Step::GovSetup { .. } => self.setup_dialog(egui, ctx),
            Step::Provider => self.provider_dialog(egui, ctx),
        }
    }

    fn failed(&mut self, why: String) {
        match &mut self.step {
            Step::Email { error, focused, .. } => {
                *error = why;
                *focused = false;
            }
            Step::GovSetup {
                dialog,
                error,
                plan,
            } => {
                dialog.focus_key();
                let lockdown = plan.take().is_some_and(|p| p.enable_lockdown);
                *error = if lockdown {
                    format!("Lockdown is not on. {why}")
                } else {
                    format!("Not saved. {why}")
                };
            }
            _ => {}
        }
    }

    fn land(
        &mut self,
        ctx: &AreaCtx<'_>,
        egui: &Context,
        tag: Tag,
        n: u64,
        r: Result<Value, String>,
    ) {
        match tag {
            // A second round of first reads may answer after the first one did.
            Tag::Settings | Tag::Managed | Tag::Asksage | Tag::Auth
                if !matches!(self.step, Step::Loading) =>
            {
                return;
            }
            Tag::Settings => self.facts.settings = Some(r),
            Tag::Managed => self.facts.managed = Some(r),
            Tag::Asksage => self.facts.asksage = Some(r),
            Tag::Auth => self.facts.auth = Some(r),
            Tag::Role => {
                if let Err(why) = r {
                    ctx.toast(ToastOpts::new("Role not saved", why).tone(ToastTone::Danger));
                }
                return;
            }
            Tag::GovAnswer => {
                if let Err(why) = r {
                    ctx.toast(ToastOpts::new("CUI answer not saved", why).tone(ToastTone::Danger));
                }
                return;
            }
            Tag::Base => {
                if let Err(why) = r {
                    ctx.toast(
                        ToastOpts::new("Gov endpoint not saved", why).tone(ToastTone::Danger),
                    );
                }
                return;
            }
            Tag::Config => return self.switch_model(ctx, r),
            Tag::Model => {
                if let Err(why) = r {
                    ctx.toast(
                        ToastOpts::new("Couldn't switch to a gov model", why)
                            .tone(ToastTone::Danger),
                    );
                } else {
                    ctx.raise(ShellEvent::of(ModelsRefreshed));
                }
                return;
            }
            Tag::Email | Tag::Skip | Tag::Later | Tag::Key | Tag::Lockdown => {
                if self.waiting.is_some_and(|w| w.0 == n) {
                    self.waiting = None;
                    return self.saved(ctx, egui, tag, r);
                }
                // The answer to a save that was given up says nothing about a later one, but what the engine
                // holds now counts.
                match (tag, r) {
                    (Tag::Lockdown, Ok(d)) if d["only"] == true => self.lockdown_is_on(ctx),
                    (Tag::Key, Ok(_)) => ctx.raise(ShellEvent::of(ProvidersChanged::Known)),
                    _ => {}
                }
                return;
            }
        }
        self.decide(ctx, egui);
    }

    /// The engine said that lockdown is on.
    fn lockdown_is_on(&mut self, ctx: &AreaCtx<'_>) {
        self.lockdown_on = true;
        self.facts.asksage = Some(Ok(json!({ "only": true })));
        self.get(ctx, Tag::Config, FRESH_CONFIG, keep_all);
        match self.step {
            Step::GovSetup { .. } if self.waiting.is_none() => self.finish_setup(ctx),
            Step::Provider => self.ask_provider(ctx),
            _ => {}
        }
    }

    fn saved(&mut self, ctx: &AreaCtx<'_>, egui: &Context, tag: Tag, r: Result<Value, String>) {
        let data = match r {
            Ok(d) => d,
            Err(why) => return self.failed(why),
        };
        match tag {
            Tag::Email | Tag::Skip => {
                let source = data["attribution"]["source"].as_str();
                let want = if tag == Tag::Email {
                    "email"
                } else {
                    "workstation"
                };
                if source != Some(want) {
                    return self.failed(
                        "That email was rejected by your organization's policy.".to_owned(),
                    );
                }
                let toast = if let (Tag::Email, Step::Email { text, .. }) = (tag, &self.step) {
                    ToastOpts::new(
                        "Email saved",
                        format!("Code activity will be attributed to {}.", text.trim()),
                    )
                    .timeout(2600.0)
                } else {
                    let identity = data["attribution"]["identity"]
                        .as_str()
                        .unwrap_or(&self.attribution.workstation);
                    ToastOpts::new(
                        "Using workstation name",
                        format!("Code activity will be attributed to {identity}. Add an email anytime in Settings."),
                    )
                    .timeout(3200.0)
                };
                ctx.toast(toast);
                self.ask_gov(ctx);
            }
            Tag::Key => {
                ctx.raise(ShellEvent::of(ProvidersChanged::Known));
                if let Step::GovSetup { plan: Some(p), .. } = &self.step {
                    let body = json!({ "baseUrl": p.base_url, "only": true });
                    self.save(ctx, egui, Tag::Lockdown, "/api/asksage", body.to_string());
                }
            }
            Tag::Lockdown => {
                if data["only"] != true {
                    return self.failed("The engine did not turn it on.".to_owned());
                }
                self.lockdown_is_on(ctx);
            }
            Tag::Later => self.finish_setup(ctx),
            _ => {}
        }
    }

    fn locked(&self) -> bool {
        self.managed_gov_locked() || matches!(&self.facts.asksage, Some(Ok(a)) if a["only"] == true)
    }

    /// Toasts, opens Settings on the `AskSage` card and goes on with the chain.
    fn finish_setup(&mut self, ctx: &AreaCtx<'_>) {
        let plan = plan_gov_setup("", "");
        let outcome = if self.locked() {
            GovSetupOutcome::Save(plan)
        } else {
            GovSetupOutcome::Later(plan)
        };
        ctx.toast(gov_setup_toast(&outcome).timeout(4200.0));
        ctx.raise(ShellEvent::SettingsTarget("asksage"));
        ctx.open(AreaId::Settings);
        self.ask_provider(ctx);
    }

    /// Lockdown routes through the gateway: a direct model is swapped for the top gov one.
    fn switch_model(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        let cfg = match r {
            Ok(d) => ModelConfig::from_json(&d),
            Err(why) => {
                ctx.toast(
                    ToastOpts::new("Couldn't switch to a gov model", why).tone(ToastTone::Danger),
                );
                return;
            }
        };
        if is_gov_model(&cfg.current) {
            return;
        }
        if let Some(m) = top_model(&cfg.options, &is_gov_model) {
            let body = json!({ "configId": "model", "value": m.value });
            self.post(ctx, Tag::Model, "/api/setConfig", body.to_string());
        }
    }

    fn pick_role(&mut self, ctx: &AreaCtx<'_>, role: &str) {
        let body = json!({ "role": role }).to_string();
        self.post(ctx, Tag::Role, "/api/settings", body);
        ctx.raise(ShellEvent::FirstRoleChosen);
        self.ask_email(ctx);
    }

    fn role_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        // Read before the dialog takes the key; a press on the scrim skips nothing.
        let esc = !self.settling.held() && egui.input(|i| i.key_pressed(Key::Escape));
        let title = "Welcome - what's your role?";
        let width = 720.0_f32.min(egui.content_rect().width() * 0.94);
        let two = egui.content_rect().width() > TWO_COLUMNS;
        let p = ctx.palette();
        let picked = Dialog::new(Id::unique("lucid-role-gate"), title)
            .width(width)
            .settling(self.settling)
            .show(egui, &mut true, |ui| {
                dialog_header(
                    ui,
                    "spark",
                    title,
                    "This tailors what you see first. Nothing is hidden for good - every panel stays one Ctrl+K away, and a security block always surfaces. Change it any time in Settings.",
                );
                ui.add_space(5.0);
                ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
                let mut picked = None;
                let full = ui.available_width();
                let half = if two { ((full - 14.0) / 2.0).floor() } else { full };
                for row in ROLES.chunks(if two { 2 } else { 1 }) {
                    ui.horizontal_top(|ui| {
                        let cards: Vec<_> = row
                            .iter()
                            .map(|&(role, wire, lands, blurb)| {
                                let hero = role == UserRole::LucidAgent;
                                let card = Card {
                                    title: role.label(),
                                    over: Some(lands),
                                    text: blurb,
                                    width: if hero { full } else { half },
                                    mark: Mark::Role(role),
                                    edge: hero.then(|| color(p, "hero").gamma_multiply(0.45)),
                                };
                                (wire, card)
                            })
                            .collect();
                        let tallest = cards.iter().map(|c| c.1.height(ui, p)).fold(0.0, f32::max);
                        for (wire, card) in cards {
                            if card.show(ui, p, tallest).clicked() {
                                picked = Some(wire);
                            }
                        }
                    });
                }
                if dialog_actions(ui, [Button::new("Skip - use Developer")]).is_some() {
                    picked = Some("developer");
                }
                picked
            })
            .flatten();
        if let Some(role) = picked.or(esc.then_some("developer")) {
            self.pick_role(ctx, role);
        }
    }

    #[expect(clippy::too_many_lines, reason = "one dialog top to bottom")]
    fn email_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        let a = &self.attribution;
        let busy = self.waiting.is_some();
        let Step::Email {
            text,
            error,
            focused,
        } = &mut self.step
        else {
            return;
        };
        let held = self.settling.held();
        let esc = a.allow_skip && !busy && !held && egui.input(|i| i.key_pressed(Key::Escape));
        let title = if a.allow_skip {
            "Set your work email (optional)"
        } else {
            "Set your work email"
        };
        let ws = if a.workstation.is_empty() {
            "this workstation"
        } else {
            &a.workstation
        };
        let tail = if a.allow_skip {
            format!(
                " Add your corporate email, or skip and we'll attribute to this workstation ({ws}) instead."
            )
        } else {
            " Enter your corporate email to continue.".to_owned()
        };
        let desc = format!(
            "LucidAgentIDE attributes code activity - how many lines each model wrote, per repository - so it can roll up to your dashboard.{tail} Stored on this machine only."
        );
        let p = ctx.palette();
        let answer = Dialog::new(Id::unique("lucid-email-gate"), title)
            .settling(self.settling)
            .show(egui, &mut true, |ui| {
                dialog_header(ui, "user", title, &desc);
                if a.managed {
                    let mut line = format!("Required by {}", a.org_name());
                    if !a.domains.is_empty() {
                        line.push_str(" \u{b7} use ");
                        let at: Vec<String> = a.domains.iter().map(|d| format!("@{d}")).collect();
                        line.push_str(&at.join(" or "));
                    }
                    line.push('.');
                    ui.vertical_centered(|ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(line)
                                    .size(12.5)
                                    .color(color(p, "accent-2")),
                            )
                            .wrap(),
                        );
                    });
                }
                let hint = a
                    .domains
                    .first()
                    .map_or_else(|| "you@company.com".to_owned(), |d| format!("you@{d}"));
                let before = text.len();
                let w = ui.available_width();
                let r = ui.add(TextInput::new(text, "Work email").hint(&hint).width(w));
                if !held && !std::mem::replace(focused, true) {
                    r.request_focus();
                }
                if text.len() != before {
                    error.clear();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if !error.is_empty() {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(error.as_str())
                                .size(11.5)
                                .color(color(p, "red")),
                        )
                        .wrap(),
                    );
                }
                let skip = format!("Skip - use {ws}");
                let mut buttons = Vec::new();
                if a.allow_skip {
                    buttons.push(Button::new(""));
                }
                let save = if busy { "Saving\u{2026}" } else { "Save" };
                let pressed = ui
                    .add_enabled_ui(!busy, |ui| {
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 9.0;
                            let mut pressed = None;
                            if a.allow_skip && ui.add(Button::new(&skip).in_dialog()).clicked() {
                                pressed = Some(false);
                            }
                            if ui
                                .add(
                                    Button::new(save)
                                        .kind(ButtonKind::Ok)
                                        .icon("check")
                                        .in_dialog(),
                                )
                                .clicked()
                            {
                                pressed = Some(true);
                            }
                            pressed
                        })
                        .inner
                    })
                    .inner;
                pressed.or(enter.then_some(true))
            })
            .flatten();
        match answer.or(esc.then_some(false)) {
            Some(true) if !busy => {
                let em = text.trim().to_owned();
                if !is_valid_email(&em) {
                    let skip = if a.allow_skip {
                        ", or Skip to use this workstation"
                    } else {
                        ""
                    };
                    *error = format!("Enter a valid email address{skip}.");
                } else if !a.domain_ok(&em) {
                    let at: Vec<String> = a.domains.iter().map(|d| format!("@{d}")).collect();
                    *error = format!("Use your {} email ({}).", a.org_name(), at.join(", "));
                } else {
                    error.clear();
                    self.save(
                        ctx,
                        egui,
                        Tag::Email,
                        "/api/settings",
                        json!({ "email": em }).to_string(),
                    );
                }
            }
            Some(false) if !busy => {
                self.save(
                    ctx,
                    egui,
                    Tag::Skip,
                    "/api/settings",
                    json!({ "skip": true }).to_string(),
                );
            }
            _ => {}
        }
    }

    fn gov_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        let title = "Do you handle Government CUI?";
        let p = ctx.palette();
        let answer = Dialog::new(Id::unique("lucid-gov-gate"), title)
            .width(720.0)
            .settling(self.settling)
            .show(egui, &mut true, |ui| {
                dialog_header(
                    ui,
                    "shield",
                    title,
                    "Are you a Government or GovCon user who works with CUI (Controlled Unclassified Information)? If so, LUCID can route every turn through the accredited AskSage gov gateway and hide commercial providers - so nothing you type reaches a commercial model. Not handling CUI? Choose standard use; you can switch on gov lockdown any time in Settings.",
                );
                ui.add_space(3.0);
                ui.spacing_mut().item_spacing.y = 11.0;
                let width = ui.available_width();
                let choice = |ui: &mut Ui, icon, ok, title, text| {
                    let mark = Mark::Icon(icon, color(p, if ok { "green" } else { "txt-3" }));
                    Card { title, over: None, text, width, mark, edge: None }.show(ui, p, 0.0).clicked()
                };
                let yes = choice(ui, "shield", true, "Yes - set up CUI (gov) mode", "Route through AskSage gov gateway (lockdown). We'll help you get a token.");
                let no = choice(ui, "command", false, "No - standard use", "Use any connected provider. Turn on gov lockdown later if you need it.");
                if yes {
                    Some(GovAnswer::Yes)
                } else {
                    no.then_some(GovAnswer::No)
                }
            })
            .flatten();
        let Some(answer) = answer else {
            return;
        };
        let yes = answer == GovAnswer::Yes;
        self.post(
            ctx,
            Tag::GovAnswer,
            "/api/settings",
            json!({ "govconCui": yes }).to_string(),
        );
        if yes {
            self.post(
                ctx,
                Tag::Base,
                "/api/asksage",
                json!({ "baseUrl": CIV_ASKSAGE_BASE }).to_string(),
            );
            self.step = Step::GovSetup {
                dialog: GovSetupDialog::default(),
                error: String::new(),
                plan: None,
            };
        } else {
            ctx.toast(
                ToastOpts::new(
                    "Standard mode",
                    "You can enable AskSage gov lockdown any time in Settings > AskSage gov gateway.",
                )
                .timeout(3200.0),
            );
            self.ask_provider(ctx);
        }
    }

    fn setup_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        let busy = self.waiting.is_some();
        let p = ctx.palette();
        let Step::GovSetup {
            dialog,
            error,
            plan,
        } = &mut self.step
        else {
            return;
        };
        let outcome = Dialog::new(Id::unique("lucid-gov-setup"), "Set up CUI (gov) mode")
            .width(560.0)
            .settling(self.settling)
            .show(egui, &mut true, |ui| {
                let out = ui.add_enabled_ui(!busy, |ui| dialog.ui(ui, ctx)).inner;
                if busy {
                    NOTE.label(ui, "Saving\u{2026}", color(p, "txt-3"));
                }
                if !error.is_empty() {
                    NOTE.label(ui, error, color(p, "red"));
                }
                out
            })
            .flatten();
        let (tag, path, body, chosen) = match outcome {
            Some(GovSetupOutcome::Save(mut chosen)) => {
                let body = chosen.take_key_body();
                (Tag::Key, "/api/auth/key", body, chosen)
            }
            Some(GovSetupOutcome::Later(chosen)) => {
                let body = json!({ "baseUrl": chosen.base_url });
                (Tag::Later, "/api/asksage", body.to_string(), chosen)
            }
            _ => return,
        };
        error.clear();
        *plan = Some(chosen);
        self.save(ctx, egui, tag, path, body);
    }

    fn provider_dialog(&mut self, egui: &Context, ctx: &AreaCtx<'_>) {
        let esc = !self.settling.held() && egui.input(|i| i.key_pressed(Key::Escape));
        let title = "Connect an AI provider";
        let p = ctx.palette();
        let answer = Dialog::new(Id::unique("lucid-provider-choice"), title)
            .width(720.0)
            .settling(self.settling)
            .show(egui, &mut true, |ui| {
                dialog_header(
                    ui,
                    "spark",
                    title,
                    "LUCID needs at least one model provider to chat. Sign in with a subscription you already have (Claude, ChatGPT, Gemini, Grok, Copilot) or paste an API key - it takes a few seconds and you can add more any time.",
                );
                ui.add_space(3.0);
                ui.spacing_mut().item_spacing.y = 11.0;
                let width = ui.available_width();
                let choice = |ui: &mut Ui, icon, ink: &str, title, text| {
                    let mark = Mark::Icon(icon, color(p, ink));
                    Card { title, over: None, text, width, mark, edge: None }.show(ui, p, 0.0).clicked()
                };
                let yes = choice(ui, "plug", "green", "Connect a provider", "Open the provider list - OAuth or API key.");
                let later = choice(ui, "clock", "txt-3", "I'll do it later", "Add one from the model picker or Settings any time.");
                ui.vertical_centered(|ui| {
                    let link = tooltip(ui.link("How to connect your AI"), "Step-by-step guide in your browser");
                    if link.clicked() && ctx.open_external(CONNECT_DOCS).is_err() {
                        ctx.toast(ToastOpts::new("Link refused", CONNECT_DOCS));
                    }
                });
                if yes { Some(true) } else { later.then_some(false) }
            })
            .flatten();
        match answer.or(esc.then_some(false)) {
            Some(true) => ctx.open(AreaId::Providers),
            Some(false) => {
                // Best effort, as `uiPrefs.setItem`: a store that refuses costs only a repeat.
                let _ = ctx.prefs().set(PROV_LATER_KEY, "1");
            }
            None => return,
        }
        self.step = Step::Done;
    }
}

fn color(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

#[derive(Clone, Copy)]
enum Mark {
    Role(UserRole),
    Icon(&'static str, Color32),
}

/// A card's text laid out.
struct Laid {
    title: std::sync::Arc<egui::Galley>,
    over: Option<std::sync::Arc<egui::Galley>>,
    text: std::sync::Arc<egui::Galley>,
    pad: f32,
    mark: f32,
    gap: f32,
    height: f32,
}

/// `.role-card` and `.gov-choice`: a mark beside a title and its text, the whole box a button.
struct Card<'a> {
    title: &'a str,
    /// `.role-lands`.
    over: Option<&'a str>,
    text: &'a str,
    width: f32,
    mark: Mark,
    edge: Option<Color32>,
}

impl Card<'_> {
    /// The box's own height.
    fn height(&self, ui: &Ui, p: &Palette) -> f32 {
        self.layout(ui, p).height
    }

    fn layout(&self, ui: &Ui, p: &Palette) -> Laid {
        let egui = ui.ctx().clone();
        let role = matches!(self.mark, Mark::Role(_));
        let (pad, mark, gap, size) = if role {
            (17.0, 42.0, 13.0, 16.0)
        } else {
            (15.0, 18.0, 12.0, 15.0)
        };
        let room = (self.width - 2.0 * pad - mark - gap).max(40.0);
        let title =
            TypeStyle::new(size)
                .weight(650.0)
                .one_line(&egui, self.title, color(p, "txt"), room);
        let over = self.over.map(|o| {
            let upper = format!("LANDS ON {}", o.to_uppercase());
            TypeStyle::new(11.0)
                .weight(600.0)
                .one_line(&egui, &upper, color(p, "txt-3"), room)
        });
        let mut job = TypeStyle::new(if role { 13.5 } else { 12.5 })
            .line(1.5)
            .job(&egui, self.text, color(p, "txt-2"), room);
        job.halign = egui::Align::LEFT;
        let text = ui.painter().layout_job(job);
        let body =
            title.size().y + over.as_ref().map_or(0.0, |g| g.size().y + 4.0) + 4.0 + text.size().y;
        Laid {
            title,
            over,
            text,
            pad,
            mark,
            gap,
            height: body.max(mark) + 2.0 * pad,
        }
    }

    /// Draws it at least `min_h` tall, so two cards of a grid row match.
    fn show(&self, ui: &mut Ui, p: &Palette, min_h: f32) -> Response {
        let Laid {
            title,
            over,
            text,
            pad,
            mark,
            gap,
            height,
        } = self.layout(ui, p);
        let (rect, resp) =
            ui.allocate_exact_size(vec2(self.width, height.max(min_h)), Sense::click());
        let name = format!("{}. {}", self.title, self.text);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        let hot = resp.hovered() || resp.has_focus();
        let rect = if resp.hovered() {
            rect.translate(vec2(0.0, -1.5))
        } else {
            rect
        };
        let edge = if hot {
            color(p, "accent-2")
        } else {
            self.edge.unwrap_or_else(|| color(p, "line-strong"))
        };
        let painter = ui.painter();
        painter.rect(
            rect,
            13.0,
            color(p, if hot { "bg-3" } else { "bg-2" }),
            Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, edge),
            StrokeKind::Inside,
        );
        let at = Rect::from_min_size(rect.min + vec2(pad, pad), vec2(mark, mark));
        match self.mark {
            Mark::Role(r) => {
                painter.rect_filled(at, 11.0, color(p, "bg-4"));
                // Still: a dialog that waits for an answer repaints only on input.
                paint_role(
                    painter,
                    at.shrink(7.0),
                    r,
                    color(p, r.color_token()),
                    0.0,
                    Motion::Reduced,
                );
            }
            Mark::Icon(icon, ink) => paint_icon(painter, at.translate(vec2(0.0, 1.0)), icon, ink),
        }
        let x = at.right() + gap;
        let mut y = rect.top() + pad;
        for g in std::iter::once(title).chain(over) {
            let h = g.size().y;
            painter.galley(pos2(x, y), g, color(p, "txt"));
            y += h + 4.0;
        }
        painter.galley(pos2(x, y), text, color(p, "txt-2"));
        resp.on_hover_cursor(CursorIcon::PointingHand)
    }
}

#[cfg(test)]
mod tests {
    use super::is_valid_email;

    #[test]
    fn emails_are_checked_as_the_renderer_checks_them() {
        for ok in ["a@b.co", " a.b@c.d.example ", "\u{e9}@b\u{e9}.fr"] {
            assert!(is_valid_email(ok), "{ok}");
        }
        for bad in [
            "", "a", "a@b", "a@.co", "a@b.", "a b@c.de", "a@b@c.de", "@c.de",
        ] {
            assert!(!is_valid_email(bad), "{bad}");
        }
    }
}
