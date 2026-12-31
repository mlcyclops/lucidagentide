// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The goal form (`openGoalForm` in app.ts): a guided walkthrough or every step at once.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use egui::style::ScrollAnimation;
use egui::{Align, ComboBox, Id, Key, Layout, Modifiers, TextEdit, Ui};
use lucid_jobs::loop_estimate::{
    CHECKER_TOKENS_PER_ITER, MAKER_TOKENS_PER_ITER, Price, estimate_goal_cost,
    estimate_goal_tokens, format_tokens, format_usd,
};
use lucid_models::model_pricing::{LedgerLike, PriceSource, assumed_cache_rate, price_for};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::Dialog;
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, NOTE, PANEL_TITLE, ROW_TITLE, SMALL, TITLE};
use lucid_ui_kit::widgets::{ToastOpts, clipboard_menu, keep_clear, tooltip};
use serde_json::{Value as Json, json};

use super::super::composer::slash::SkillChip;
use super::brief::Brief;
use super::history::{FullAuto, History, open_links};
use super::preflight::Preflight;
use super::wire::{self, Checker, Choice, Control};
use super::{Launch, user_line, warn};
use crate::areas::fleet::policy::PolicyReads;
use crate::areas::fleet::shots::automations::{Form as Schedule, Sched, Unit};
use crate::areas::providers::full_auto::{NoteAnswer, Refocus, RiskNote, Seen, loop_owns};
use crate::areas::providers::picker_families::is_auxiliary_model;
use crate::areas::skills_plugins::bundled::{BundledSkill, Flavor, installed_skills};
use crate::areas::{AreaCtx, EngineCall, EngineError};

const STEPS: usize = 5;
/// The most height the form takes; it keeps it, so that its buttons never move.
const FORM_H: f32 = 640.0;
const MODE_KEY: &str = "lucid.goalMode";
const DIAL_KEY: &str = "lucid.goalDial";

/// `COMMON_VERIFY_COMMANDS`.
const COMMANDS: [&str; 20] = [
    "npm test",
    "npm test && npm run lint",
    "npm run build",
    "npm run lint",
    "pnpm test",
    "yarn test",
    "bun test",
    "pytest",
    "pytest -q",
    "python -m pytest",
    "go test ./...",
    "cargo test",
    "cargo check",
    "make test",
    "make",
    "bun run typecheck",
    "tsc --noEmit",
    "dotnet test",
    "mvn test",
    "gradle test",
];
/// Skills that do not help drive a loop (`GOAL_SKILL_DENY`).
const SKILL_DENY: [&str; 5] = [
    "goal",
    "loop-engineering",
    "plan",
    "explain",
    "session-handoff",
];
/// Each row: its key, its name, where it stands until the user moves it (`DIAL_DEFAULT`), and the tier of
/// every call of the row (`ROW_TIER`; a shell command has a tier of its own), as `goal_dial.ts`.
const DIAL_ROWS: [(&str, &str, usize, Option<usize>); 6] = [
    ("shell", "Shell", 0, None),
    ("edit", "Edit files", 1, Some(1)),
    ("delete", "Delete", 0, Some(3)),
    ("web-fetch", "Web fetch", 2, Some(2)),
    ("web-search", "Web search", 2, Some(2)),
    ("subagent", "Subagents", 2, Some(2)),
];
const FULL_AUTO_FOOT: &str = "Full auto is on, so this goal runs with every row at T4.";
const DIAL_FOOT: &str = "Until you move a row, the goal may edit files, use the web and delegate, but runs read-only commands only and deletes nothing. Catastrophic commands (rm -rf, sudo, pipe-to-shell) run only at T4, full auto.";
/// The schedule's own full auto: the box's name and what it means.
const MODE_FIRST: &str =
    "The rows show once the mode is read: in full auto every row stands at T4.";
const LOOP_ANSWERED: &str = "a goal or schedule is running";
/// How long a mode read may take before Retry is offered.
const MODE_PATIENCE_S: f64 = 5.0;
const RUN_AUTO: &str = "Run it in full auto";
const RUN_AUTO_WHAT: &str = "Each run uses every tool without asking, while nobody is at the desk. Off, it keeps to the limits a /goal has by default.";
const TIERS: [(&str, &str); 5] = [
    ("T0", "read-only"),
    ("T1", "local"),
    ("T2", "reach-out"),
    ("T3", "destructive"),
    ("T4", "full auto"),
];

/// A read of the engine.
#[derive(Debug, Default)]
pub(super) enum Fetch<T> {
    #[default]
    Loading,
    Failed(String),
    Ready(T),
}

impl<T> Fetch<T> {
    pub(super) fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(t) => Some(t),
            _ => None,
        }
    }

    pub(super) fn of(data: Result<Json, String>, read: impl FnOnce(&Json) -> Option<T>) -> Self {
        match data {
            Ok(v) => read(&v).map_or_else(
                || Self::Failed("the engine's reply was not readable".into()),
                Self::Ready,
            ),
            Err(why) => Self::Failed(why),
        }
    }
}

/// What a reply does to the form.
pub(super) type Land = Box<dyn FnOnce(&mut Form, &AreaCtx<'_>) + Send>;
type Inbox = Arc<Mutex<VecDeque<Land>>>;

/// Sends the form's engine calls; their replies land on the next frame it draws. A closed
/// form's late replies go nowhere.
#[derive(Clone, Default)]
pub(super) struct Asker(Inbox);

impl std::fmt::Debug for Asker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Asker")
    }
}

impl Asker {
    pub(super) fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        land: impl FnOnce(Result<String, EngineError>) -> Land + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.0);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let f = land(r);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push_back(f);
            }),
        );
    }

    /// A call whose `data` sets something of the form.
    pub(super) fn data(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        set: impl FnOnce(&mut Form, Result<Json, String>, &AreaCtx<'_>) + Send + 'static,
    ) {
        self.send(ctx, call, move |r| {
            let data = wire::data(r);
            Box::new(move |form, ctx| set(form, data, ctx))
        });
    }

    fn take(&self) -> VecDeque<Land> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// What waits for the risk note.
#[derive(Debug)]
enum Noted {
    /// Save automation, in full auto.
    Save,
    /// A saved automation's switch.
    Schedule(String),
}

/// What the form asks of its part.
#[derive(Debug)]
pub(super) enum Outcome {
    Open,
    Closed,
    Run(Launch),
}

/// What a step of "Run with" asks the engine to use.
#[derive(Debug)]
enum Want {
    /// The session control and its value.
    Config(&'static str, String),
    /// The session's level, carried to a model the user picked. That model may not have it and
    /// runs on its own then, as `applyRunWith`, which never blocks the run.
    Level(String),
    /// The skill's name; empty clears it.
    Skill(String),
    /// The persona's id; empty clears it.
    Persona(String),
}

/// Settings still to apply before the run (`applyRunWith`).
#[derive(Debug)]
struct Apply {
    steps: VecDeque<(&'static str, Want, EngineCall)>,
    launch: Launch,
    ready: bool,
}

/// What `/api/config` and friends say the run may use.
#[derive(Debug, Default)]
struct RunWith {
    config: Fetch<(Control, Control)>,
    /// The `AskSage` persona now, and those offered under its lock.
    persona_now: String,
    personas: Vec<Choice>,
    /// The picks; `None` keeps the session's.
    model: Option<String>,
    thinking: Option<String>,
    persona: Option<String>,
    /// The skill's name, empty for none, and the one the engine holds now.
    skill: String,
    skill_on: String,
}

impl RunWith {
    /// Whether the session already has the level a step asks for, or has no level to set.
    fn holds(&self, want: &Want) -> bool {
        let (Want::Config("thinking", level) | Want::Level(level), Some((_, think))) =
            (want, self.config.ready())
        else {
            return false;
        };
        think.options.is_empty() || think.current == *level
    }
}

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of the form"
)]
pub(super) struct Form {
    pub(super) ask: Asker,
    guided: bool,
    step: usize,
    pub(super) goal: String,
    pub(super) command: String,
    suggest: Option<usize>,
    suggest_hover: bool,
    /// Success criteria adopted from a Pre-Flight Audit.
    pub(super) criteria: String,
    pub(super) max: String,
    pub(super) budget: String,
    dial: BTreeMap<String, String>,
    /// What the engine says of full auto. Until it did, nothing runs from this form: a goal in full auto
    /// takes every row to T4, whatever the dial shows.
    auto: Fetch<Seen>,
    /// Whether the chat's last confirmed mode was full auto: a loop that owns the chat may say another.
    pub(super) confirmed: Option<bool>,
    /// Number of the last mode read; an older one says nothing.
    mode_reads: u64,
    /// When it was sent: Retry is offered when it takes too long.
    mode_read_at: f64,
    /// "Run loop" waits for the read it asked for, and then goes.
    run_checked: bool,
    go: bool,
    /// The schedule's box, once the user touched it; until then it is on in a chat in full auto.
    run_auto: Option<bool>,
    /// The risk note, before the first use of full auto, and what waits for it.
    note: Option<(RiskNote, Noted)>,
    refocus: Refocus,
    with: RunWith,
    policy: PolicyReads,
    pub(super) checker: Fetch<Checker>,
    ledger: Option<LedgerLike>,
    /// "Run once now" when false; else the automation's cadence is `schedule`.
    scheduled: bool,
    schedule: Schedule,
    /// A Save automation waits for its answer; the button is off until then.
    saving: bool,
    /// The goal of the last automation the engine saved: it is no draft any more.
    saved: Option<String>,
    /// The height of the pinned foot, as last drawn.
    foot: f32,
    pub(super) history: History,
    preflight: Option<Preflight>,
    brief: Brief,
    apply: Option<Apply>,
    /// The chip under the prompt, told the skill the engine took.
    chip: SkillChip,
    focus: bool,
    closing: bool,
}

/// A dialog's title with its accent icon (`.goal-h-title`).
pub(super) fn title(ui: &mut Ui, icon: &str, text: &str) {
    let l = look(ui.ctx());
    ui.spacing_mut().item_spacing.x = 8.0;
    let (at, _) = ui.allocate_exact_size(egui::vec2(15.0, 20.0), egui::Sense::hover());
    paint_icon(
        ui.painter(),
        egui::Rect::from_center_size(at.center(), egui::Vec2::splat(15.0)),
        icon,
        l.accent_2,
    );
    TITLE.line_label(ui, text, l.txt);
}

/// The number typed in a field, `None` when it is empty. An error for other text: the original's
/// `type="number"` fields cannot hold it.
fn number(text: &str) -> Result<Option<f64>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let n = text.parse::<f64>().ok().filter(|n| n.is_finite());
    n.map(Some).ok_or(())
}

/// The iteration cap of the field (`Math.min(20, Math.max(1, Number(v) || 6))`).
fn iterations(text: &str) -> u64 {
    let n = number(text).ok().flatten().filter(|n| *n != 0.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 1..=20"
    )]
    let n = n.unwrap_or(6.0).clamp(1.0, 20.0) as u64;
    n
}

/// The budget cap; 0 is none.
fn budget(text: &str) -> f64 {
    number(text).ok().flatten().unwrap_or(0.0).max(0.0)
}

/// Why a field cannot be read: the title and the words of the toast.
pub(super) type Unread = (&'static str, &'static str);

const MAX_UNREAD: Unread = (
    "Max iterations is not a number",
    "Type a number from 1 to 20, or leave it empty for 6.",
);
const BUDGET_UNREAD: Unread = (
    "Budget cap is not a number",
    "Type an amount such as 2.50, or leave it empty for no cap.",
);

/// The model and thinking controls of a `/api/config` or `/api/setConfig` reply's `data`.
fn controls(v: &Json) -> Option<(Control, Control)> {
    v.is_array()
        .then(|| (wire::control(v, "model"), wire::control(v, "thinking")))
}

fn section(ui: &mut Ui, text: &str) {
    ROW_TITLE.line_label(ui, text, look(ui.ctx()).txt_2);
}

fn note(ui: &mut Ui, text: &str) {
    NOTE.label(ui, text, look(ui.ctx()).txt_3);
}

fn heading(ui: &mut Ui, icon_text: &str, opt: &str) {
    let l = look(ui.ctx());
    ui.horizontal(|ui| {
        section(ui, icon_text);
        CAPTION.line_label(ui, opt, l.txt_4);
    });
}

/// A select over `choices`; `name` is its accessible name. True when changed.
pub(super) fn select(
    ui: &mut Ui,
    name: &str,
    value: &mut String,
    choices: &[Choice],
    width: f32,
) -> bool {
    let before = value.clone();
    let shown = choices
        .iter()
        .find(|c| c.value == *value)
        .map_or_else(|| value.clone(), |c| c.label.clone());
    let r = ComboBox::from_id_salt(("goal", name))
        .selected_text(shown)
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for c in choices {
                // egui closes the list on a pointer press only; a pick by the keyboard closes it too.
                if ui
                    .selectable_value(value, c.value.clone(), &c.label)
                    .clicked()
                {
                    ui.close();
                }
            }
        });
    ui.ctx()
        .accesskit_node_builder(r.response.id, |n| n.set_label(name));
    before != *value
}

impl Form {
    /// A new form; `skill` is the name of the skill the session runs with.
    pub(super) fn open(skill: Option<&str>, chip: SkillChip, ctx: &AreaCtx<'_>) -> Self {
        let on = skill.unwrap_or_default().to_owned();
        // A skill a loop is not offered is cleared by the run, as in the original.
        let denied = installed_skills(Flavor::Agent)
            .any(|s| s.name == on && SKILL_DENY.contains(&s.command));
        let with = RunWith {
            skill: if denied { String::new() } else { on.clone() },
            skill_on: on,
            ..RunWith::default()
        };
        let dial = ctx
            .prefs()
            .get(DIAL_KEY)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut f = Self {
            ask: Asker::default(),
            guided: ctx.prefs().get(MODE_KEY).as_deref() != Some("advanced"),
            step: 1,
            goal: String::new(),
            command: String::new(),
            suggest: None,
            suggest_hover: false,
            criteria: String::new(),
            max: "6".into(),
            budget: String::new(),
            dial,
            auto: Fetch::Loading,
            confirmed: None,
            mode_reads: 0,
            mode_read_at: 0.0,
            run_checked: false,
            go: false,
            run_auto: None,
            note: None,
            refocus: Refocus::default(),
            with,
            policy: PolicyReads::default(),
            checker: Fetch::Loading,
            ledger: None,
            scheduled: false,
            schedule: Schedule::default(),
            saving: false,
            saved: None,
            foot: 0.0,
            history: History::default(),
            preflight: None,
            brief: Brief::open(ctx),
            apply: None,
            chip,
            focus: true,
            closing: false,
        };
        History::load(&f.ask, ctx);
        f.read_config(ctx);
        f.read_mode(ctx);
        f.ask
            .data(ctx, EngineCall::get("/api/checker-model"), |f, d, _| {
                f.checker = Fetch::of(d, wire::checker);
            });
        f.ask.data(ctx, EngineCall::get("/api/usage"), |f, d, _| {
            f.ledger = d.ok().map(|v| wire::ledger(&v));
        });
        f.ask
            .data(ctx, EngineCall::get("/api/asksage"), |f, d, ctx| {
                let Ok(v) = d else { return };
                f.with.persona_now = wire::text(&v, "persona");
                if v["only"] == true {
                    f.ask
                        .data(ctx, EngineCall::get("/api/asksage/personas"), |f, d, _| {
                            f.with.personas = d
                                .ok()
                                .and_then(|v| v.as_array().cloned())
                                .into_iter()
                                .flatten()
                                .map(|p| {
                                    let id = p["id"]
                                        .as_str()
                                        .map_or_else(|| p["id"].to_string(), str::to_owned);
                                    let label = persona_title(&wire::text(&p, "description"), &id);
                                    Choice { value: id, label }
                                })
                                .collect();
                        });
                }
            });
        f
    }

    fn read_mode(&mut self, ctx: &AreaCtx<'_>) {
        self.auto = Fetch::Loading;
        self.fetch_mode(ctx);
    }

    /// Reads the mode, then whether a loop owns the chat; what is shown stays meanwhile.
    fn fetch_mode(&mut self, ctx: &AreaCtx<'_>) {
        self.mode_reads += 1;
        self.mode_read_at = ctx.time();
        let n = self.mode_reads;
        self.ask
            .data(ctx, EngineCall::get("/api/modes"), move |f, d, ctx| {
                if n != f.mode_reads {
                    return;
                }
                let read = Fetch::of(d, |d| d.get("ui").is_some().then(|| Seen::of(d)));
                let Fetch::Ready(seen) = read else {
                    f.mode_read(read, ctx);
                    return;
                };
                let call = EngineCall::get("/api/session/busy");
                f.ask.data(ctx, call, move |f, d, ctx| {
                    if n != f.mode_reads {
                        return;
                    }
                    // Without an answer it is not known whose mode was read.
                    let read = match d {
                        _ if f.confirmed == Some(seen.on) => Fetch::Ready(seen),
                        Ok(d) if loop_owns(&d) => Fetch::Failed(LOOP_ANSWERED.into()),
                        Ok(_) => Fetch::Ready(seen),
                        Err(why) => Fetch::Failed(why),
                    };
                    f.mode_read(read, ctx);
                });
            });
    }

    fn mode_read(&mut self, read: Fetch<Seen>, ctx: &AreaCtx<'_>) {
        let shown = self.seen().on;
        self.auto = read;
        self.history.full_auto = self.seen().state;
        if std::mem::take(&mut self.run_checked)
            && let Some(seen) = self.auto.ready()
        {
            if seen.on == shown {
                self.go = true;
            } else {
                warn(
                    ctx,
                    "The mode changed",
                    "The form now shows the limits this goal runs with. Press Run loop again.",
                );
            }
        }
    }

    /// What was read of full auto; off and not offered before.
    fn seen(&self) -> Seen {
        self.auto.ready().copied().unwrap_or_default()
    }

    fn read_config(&mut self, ctx: &AreaCtx<'_>) {
        self.ask
            .data(ctx, EngineCall::get("/api/config"), |f, d, _| {
                f.with.config = Fetch::of(d, controls);
            });
    }

    /// Checks the engine's answer to a step of "Run with" against what was asked for.
    fn applied(&mut self, want: Want, data: &Json) -> Result<(), String> {
        match want {
            Want::Config(id, value) => {
                self.with.config = Fetch::of(Ok(data.clone()), controls);
                let now = wire::control(data, id).current;
                if now == value {
                    return Ok(());
                }
                let now = if id == "model" {
                    wire::model_name(&now, "")
                } else {
                    pretty_level(&now)
                };
                Err(format!("The engine still uses {now}."))
            }
            Want::Level(_) => {
                self.with.config = Fetch::of(Ok(data.clone()), controls);
                Ok(())
            }
            Want::Skill(name) => {
                if data["active"] != name.as_str() {
                    return Err("The engine did not take the skill.".into());
                }
                self.with.skill_on = name;
                Ok(())
            }
            Want::Persona(id) => {
                if data["applied"] == false {
                    self.with.persona_now.clear();
                    return Err("The persona did not pass the scan, so none is on.".into());
                }
                self.with.persona_now = id;
                Ok(())
            }
        }
    }

    /// A step of "Run with" failed: no loop starts, and the form shows what the engine uses.
    fn not_applied(&mut self, why: String, ctx: &AreaCtx<'_>) {
        self.apply = None;
        self.with.model = None;
        self.with.thinking = None;
        self.with.persona = None;
        self.with.skill.clone_from(&self.with.skill_on);
        self.read_config(ctx);
        warn(ctx, "Loop not started", why);
    }

    /// The model the maker runs on: the pick, else the session's.
    fn maker(&self) -> Option<&str> {
        self.with
            .model
            .as_deref()
            .or_else(|| self.with.config.ready().map(|(m, _)| m.current.as_str()))
            .filter(|m| !m.is_empty())
    }

    /// The models offered for the run: chat models the lockdown settings allow.
    fn models(&self) -> Vec<Choice> {
        let Some((models, _)) = self.with.config.ready() else {
            return Vec::new();
        };
        models
            .options
            .iter()
            .filter(|o| {
                let low = o.value.to_lowercase();
                !is_auxiliary_model(&o.value)
                    && !low.ends_with("/rag")
                    && !low.ends_with("-rag")
                    && self.policy.allows(&o.value)
            })
            .map(|o| Choice {
                value: o.value.clone(),
                label: format!(
                    "{} \u{b7} {}",
                    o.label,
                    o.value.split('/').next().unwrap_or_default()
                ),
            })
            .collect()
    }

    /// The typed goal, to keep for the next `/goal`; none once it was saved as an automation.
    pub(super) fn draft(&mut self) -> String {
        if self.saved.as_ref() == Some(&self.goal) {
            return String::new();
        }
        std::mem::take(&mut self.goal)
    }

    pub(super) fn preflight_mut(&mut self) -> Option<&mut Preflight> {
        self.preflight.as_mut()
    }

    pub(super) fn brief_mut(&mut self) -> &mut Brief {
        &mut self.brief
    }

    pub(super) fn show(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Outcome {
        for land in self.ask.take() {
            land(self, ctx);
        }
        self.policy.pump(ctx.time(), ctx);
        if let Some(launch) = self.apply_next(ctx) {
            return Outcome::Run(launch);
        }
        // The links of every dialog of the form go through the shell's checked opener, as the
        // thread's do.
        let before = ui.ctx().output(|o| o.commands.len());
        let outcome = self.dialogs(ui.ctx(), ctx);
        open_links(ui, ctx, before);
        outcome
    }

    /// Sends the next setting of "Run with" once the one before is confirmed; the loop to start
    /// after the last.
    fn apply_next(&mut self, ctx: &AreaCtx<'_>) -> Option<Launch> {
        let a = self.apply.as_mut().filter(|a| a.ready)?;
        // A model can bring the shown level with it, or have none: then there is nothing to send.
        while a.steps.front().is_some_and(|(_, w, _)| self.with.holds(w)) {
            a.steps.pop_front();
        }
        let Some((what, want, call)) = a.steps.pop_front() else {
            return self.apply.take().map(|a| a.launch);
        };
        a.ready = false;
        let chip = match &want {
            Want::Skill(name) => Some((self.chip.clone(), name.clone())),
            _ => None,
        };
        self.ask.send(ctx, call, move |r| {
            let data = wire::data(r);
            // The chip follows the engine, also when the form was closed meanwhile.
            if let (Some((chip, name)), Ok(data)) = (chip, &data)
                && data["active"] == name.as_str()
            {
                chip.tell(&name);
            }
            Box::new(move |f, ctx| {
                let applied = data
                    .map_err(|why| format!("Could not set the {what}: {why}"))
                    .and_then(|data| f.applied(want, &data));
                match applied {
                    Ok(()) => {
                        if let Some(a) = &mut f.apply {
                            a.ready = true;
                        }
                    }
                    Err(why) => f.not_applied(why, ctx),
                }
            })
        });
        None
    }

    /// The form, and over it the Pre-Flight Audit or a past report.
    fn dialogs(&mut self, egui: &egui::Context, ctx: &AreaCtx<'_>) -> Outcome {
        let mut open = true;
        let mut run = None;
        Dialog::new(Id::unique("goal-form"), "Run a goal loop")
            .width(560.0)
            .show(egui, &mut open, |ui| {
                self.refocus.run(ui);
                run = self.body(ui, ctx);
            });
        if let Some(launch) = run {
            return Outcome::Run(launch);
        }
        let limits = self.limits();
        if let Some(p) = &mut self.preflight {
            match p.show(egui, limits, &self.ask, ctx) {
                super::preflight::Step::Open => {}
                super::preflight::Step::Closed => self.preflight = None,
                super::preflight::Step::Adopt {
                    goal,
                    command,
                    criteria,
                } => {
                    self.preflight = None;
                    self.goal = goal;
                    if self.command.trim().is_empty() {
                        self.command = command;
                    }
                    self.criteria = criteria;
                    ctx.toast(
                        ToastOpts::new(
                            "Adopted into the goal",
                            "Tweak it in the Goal field, then Run - the checker will grade against your criteria.",
                        )
                        .timeout(3400.0),
                    );
                }
            }
        }
        self.history.viewer(egui);
        if let Some((id, opener)) = self.history.wants_note.take() {
            self.note = Some((RiskNote::opened_by(opener), Noted::Schedule(id)));
        }
        if let Some((note, noted)) = &mut self.note {
            let answer = note.show(egui, ctx);
            if answer == NoteAnswer::Accept {
                if let Fetch::Ready(seen) = &mut self.auto {
                    seen.state.accepted = true;
                }
                self.history.full_auto.accepted = true;
                match noted {
                    Noted::Save => self.save(ctx),
                    Noted::Schedule(id) => {
                        History::set_full_auto(&self.ask, ctx, id, FullAuto::On);
                    }
                }
            }
            if answer != NoteAnswer::Open
                && let Some((note, _)) = self.note.take()
            {
                self.refocus.later(egui, note.opener);
            }
        }
        if !open && self.preflight.is_none() && self.note.is_none() && !self.history.viewing()
            || self.closing
        {
            Outcome::Closed
        } else {
            Outcome::Open
        }
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Option<Launch> {
        let l = look(ui.ctx());
        ui.spacing_mut().item_spacing.y = 7.0;
        // A focused field's edge is the accent, as `.prov-key:focus`.
        ui.visuals_mut().selection.stroke.color = l.accent;
        // What is above the buttons scrolls; the form keeps one height, so they stay where they are.
        let total = (ui.clip_rect().bottom() - ui.cursor().top() - 4.0).min(FORM_H);
        let height = (total - self.foot).max(80.0);
        let above = egui::ScrollArea::vertical()
            .id_salt("goal-body")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // A new form or step starts at its top: the dialog keeps the offset it was closed at.
                if self.focus {
                    let top = egui::Rect::from_min_size(ui.cursor().min, egui::Vec2::ZERO);
                    ui.scroll_to_rect_animation(top, Some(Align::TOP), ScrollAnimation::none());
                }
                let head = ui.horizontal(|ui| {
                    title(ui, "bolt", "Run a goal loop");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (label, tip) = if self.guided {
                            ("Advanced", "Advanced mode|Show every option on one screen, for power users. You can switch back to the guided walkthrough anytime.")
                        } else {
                            ("Guided walkthrough", "Show one step at a time.")
                        };
                        if ui.add(Button::new(label).kind(ButtonKind::Link).tip(tip)).clicked() {
                            self.guided = !self.guided;
                            if self.guided {
                                self.step = 1;
                            }
                            self.focus = true;
                            let _ = ctx
                                .prefs()
                                .set(MODE_KEY, if self.guided { "guided" } else { "advanced" });
                        }
                    });
                });
                keep_clear(ui.ctx(), head.response.rect);
                note(
                    ui,
                    "The agent iterates until a verifiable condition holds. A separate checker grades each round; the security gate scans every action.",
                );
                let folded = !self.guided || self.step > 1;
                self.history.mode_read = self.auto.ready().is_some();
                let run = self
                    .history
                    .ui(ui, &self.ask, ctx, folded, &mut self.closing);
                // The run takes what stood at the press, so the fields rest while the mode is read again and
                // its choices are applied.
                let rests = self.run_checked || self.go || self.apply.is_some();
                ui.add_enabled_ui(!rests, |ui| {
                    for step in 1..=STEPS {
                        if self.guided && step != self.step {
                            continue;
                        }
                        ui.push_id(step, |ui| {
                            if self.guided {
                                CAPTION.upper().line_label(
                                    ui,
                                    &format!("Step {step} of {STEPS}"),
                                    l.accent_2,
                                );
                            }
                            match step {
                                1 => self.step_goal(ui, ctx),
                                2 => self.step_command(ui),
                                3 => self.step_with(ui),
                                4 => self.step_effort(ui, ctx),
                                _ => self.step_schedule(ui, ctx),
                            }
                        });
                        self.focus = false;
                    }
                });
                run
            });
        ui.add_space(7.0);
        // The buttons are drawn also in the frame the history starts a loop.
        let pressed = self.actions(ui, ctx);
        let run = above.inner.or(pressed);
        let foot = ui.min_rect().bottom() - above.inner_rect.bottom();
        if (foot - self.foot).abs() > 0.5 {
            self.foot = foot;
            ui.ctx().request_discard("goal form foot");
        }
        run
    }

    fn step_goal(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.guided {
            PANEL_TITLE.line_label(ui, "What should the agent accomplish?", look(ui.ctx()).txt);
        }
        note(
            ui,
            "Describe the end state in plain language. The clearer the target, the fewer rounds it takes.",
        );
        let b = Button::new("Pre-Flight Audit \u{b7} optional design & readiness check")
            .icon("shield")
            .width(ui.available_width())
            .tip("Pre-Flight Audit|Pause and design the loop first: pick a scope, answer a few prompt-engineering questions, fold in user/engineer feedback and past-run history, and get a readiness-scored Loop Design you can adopt as the goal.");
        if ui.add(b).clicked() {
            self.preflight = Some(Preflight::open(&self.goal, &self.command, &self.ask, ctx));
        }
        section(ui, "Goal");
        let mut r = ui.add(
            TextEdit::multiline(&mut self.goal)
                .desired_rows(3)
                .min_size(egui::vec2(0.0, 66.0))
                .desired_width(f32::INFINITY)
                .hint_text("e.g. Make all auth tests pass and fix any lint errors"),
        );
        clipboard_menu(&mut r, &mut self.goal);
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_label("Goal"));
        if self.focus {
            r.request_focus();
        }
    }

    fn step_command(&mut self, ui: &mut Ui) {
        if self.guided {
            PANEL_TITLE.line_label(ui, "How do we know it is done?", look(ui.ctx()).txt);
        }
        note(
            ui,
            "A shell command that exits 0 when the goal is met. This is the strongest signal of done; without one the checker judges the agent's own report.",
        );
        heading(
            ui,
            "Verification command",
            "optional, proves \"done\" by exit 0",
        );
        let id = ui.make_persistent_id("goal-command");
        let needle = self.command.trim().to_lowercase();
        let matches: Vec<&str> = COMMANDS
            .into_iter()
            .filter(|c| needle.is_empty() || c.contains(&needle))
            .filter(|c| *c != self.command)
            .collect();
        let mut pick = None;
        if ui.memory(|m| m.has_focus(id)) && !matches.is_empty() {
            let last = matches.len() - 1;
            ui.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    self.suggest = Some(self.suggest.map_or(0, |a| (a + 1).min(last)));
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    self.suggest = Some(self.suggest.map_or(0, |a| a.saturating_sub(1)));
                }
                if self.suggest.is_some() && i.consume_key(Modifiers::NONE, Key::Enter) {
                    pick = self.suggest.and_then(|a| matches.get(a).copied());
                }
            });
        }
        let mut r = ui.add(
            TextEdit::singleline(&mut self.command)
                .id(id)
                .desired_width(f32::INFINITY)
                .hint_text("e.g. npm test && npm run lint"),
        );
        clipboard_menu(&mut r, &mut self.command);
        ui.ctx()
            .accesskit_node_builder(r.id, |n| n.set_label("Verification command"));
        if r.changed() {
            self.suggest = None;
        }
        if self.focus && self.guided {
            r.request_focus();
        }
        // The list stays while the pointer is on it, so a press lands.
        if (r.has_focus() || self.suggest_hover) && !matches.is_empty() {
            let list = egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .id_salt("goal-suggest")
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for (n, c) in matches.iter().enumerate() {
                            let row = ui.selectable_label(self.suggest == Some(n), *c);
                            if self.suggest == Some(n) {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                pick = Some(*c);
                            }
                        }
                    });
            });
            self.suggest_hover = list.response.contains_pointer();
        } else {
            self.suggest_hover = false;
        }
        if let Some(c) = pick {
            c.clone_into(&mut self.command);
            self.suggest = None;
            self.suggest_hover = false;
        }
    }

    fn step_with(&mut self, ui: &mut Ui) {
        if self.guided {
            PANEL_TITLE.line_label(ui, "Run with", look(ui.ctx()).txt);
        }
        note(
            ui,
            "Optional: pick the base model the agent uses, its thinking level, and a skill or persona to steer it. Defaults match your current session.",
        );
        let l = look(ui.ctx());
        let models = self.models();
        let row = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(90.0, ui.spacing().interact_size.y),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(90.0);
                        LABEL.line_label(ui, name, l.txt_3);
                    },
                );
                add(ui);
            });
        };
        let waiting = match (&self.with.config, self.policy.state()) {
            (Fetch::Failed(_), _) => Some("Could not read the session's models."),
            (_, crate::areas::fleet::policy::Policy::Failed) => {
                Some("Could not read which models are allowed.")
            }
            (Fetch::Loading, _) | (_, crate::areas::fleet::policy::Policy::Loading) => {
                Some("Reading models\u{2026}")
            }
            _ => None,
        };
        row(ui, "Base model", &mut |ui| {
            if let Some(why) = waiting {
                SMALL.line_label(ui, why, l.txt_4);
                return;
            }
            let mut value = self.maker().unwrap_or_default().to_owned();
            if !models.iter().any(|m| m.value == value) {
                value = models.first().map(|m| m.value.clone()).unwrap_or_default();
                // The session's model is not offered here: the first allowed one runs.
                self.with.model = Some(value.clone()).filter(|v| !v.is_empty());
            }
            if select(ui, "Base model", &mut value, &models, ui.available_width()) {
                self.with.model = Some(value);
            }
        });
        if let Some((_, think)) = self.with.config.ready()
            && !think.options.is_empty()
        {
            let options: Vec<Choice> = think
                .options
                .iter()
                .map(|o| Choice {
                    value: o.value.clone(),
                    label: pretty_level(&o.label),
                })
                .collect();
            let mut value = self
                .with
                .thinking
                .clone()
                .unwrap_or_else(|| think.current.clone());
            row(ui, "Thinking", &mut |ui| {
                if select(ui, "Thinking", &mut value, &options, ui.available_width()) {
                    self.with.thinking = Some(value.clone());
                }
            });
        }
        let skills = self.skill_choices();
        row(ui, "Skill", &mut |ui| {
            select(
                ui,
                "Skill",
                &mut self.with.skill,
                &skills,
                ui.available_width(),
            );
        });
        if !self.with.personas.is_empty() {
            let mut options = vec![Choice {
                value: String::new(),
                label: "None".into(),
            }];
            options.extend(self.with.personas.iter().cloned());
            let mut value = self
                .with
                .persona
                .clone()
                .unwrap_or_else(|| self.with.persona_now.clone());
            row(ui, "Persona", &mut |ui| {
                if select(ui, "Persona", &mut value, &options, ui.available_width()) {
                    self.with.persona = Some(value.clone());
                }
            });
        }
    }

    /// None, the skills a loop may run with, and one of the user's own that is on.
    fn skill_choices(&self) -> Vec<Choice> {
        let choice = |value: &str, label: &str| Choice {
            value: value.to_owned(),
            label: label.to_owned(),
        };
        let mut skills = vec![choice("", "None")];
        skills.extend(skill_list().map(|s| choice(s.name, s.name)));
        let on = &self.with.skill_on;
        if !on.is_empty() && installed_skills(Flavor::Agent).all(|s| s.name != *on) {
            skills.push(choice(on, on));
        }
        skills
    }

    fn step_effort(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.guided {
            PANEL_TITLE.line_label(ui, "Effort and grading", look(ui.ctx()).txt);
        }
        note(
            ui,
            "Cap how many rounds it may take, and pick who grades each round. A cheaper checker keeps cost low.",
        );
        ui.horizontal(|ui| {
            section(ui, "Max iterations");
            let r = ui.add(TextInput::new(&mut self.max, "Max iterations").width(80.0));
            if self.focus && self.guided {
                r.request_focus();
            }
        });
        heading(
            ui,
            "Budget cap",
            "optional $ ceiling; stops the loop if spend hits it",
        );
        ui.add(
            TextInput::new(&mut self.budget, "Budget cap")
                .hint("no cap")
                .width(80.0),
        );
        heading(
            ui,
            "Checker model",
            "grades each round; a cheaper model is fine",
        );
        match &mut self.checker {
            Fetch::Loading => note(ui, "Reading the checker model\u{2026}"),
            Fetch::Failed(why) => note(ui, &format!("Could not read the checker model: {why}")),
            Fetch::Ready(c) => {
                let rec = c
                    .options
                    .iter()
                    .find(|o| o.value == c.recommended)
                    .map_or_else(|| wire::model_name(&c.recommended, ""), |o| o.label.clone());
                let mut options = vec![Choice {
                    value: String::new(),
                    label: format!("Auto (recommended: {rec})"),
                }];
                options.extend(c.options.iter().cloned());
                let width = ui.available_width();
                if select(ui, "Checker model", &mut c.selected, &options, width) {
                    let body = json!({ "value": c.selected }).to_string();
                    let call = EngineCall::post("/api/checker-model", body);
                    self.ask
                        .data(ctx, call, |f, d, ctx| match Fetch::of(d, wire::checker) {
                            Fetch::Ready(c) => f.checker = Fetch::Ready(c),
                            Fetch::Failed(why) => {
                                warn(ctx, "Checker model not saved", why);
                                f.ask.data(
                                    ctx,
                                    EngineCall::get("/api/checker-model"),
                                    |f, d, _| {
                                        f.checker = Fetch::of(d, wire::checker);
                                    },
                                );
                            }
                            Fetch::Loading => {}
                        });
                }
                if c.selected.is_empty() && !c.why.is_empty() {
                    note(ui, &c.why);
                }
            }
        }
        self.dial_ui(ui, ctx);
    }

    /// The per-command-type Speed/Risk dial (P-GOAL.13).
    fn dial_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        egui::CollapsingHeader::new("Speed vs risk \u{b7} per-command auto-run ceiling")
            .id_salt("goal-dial")
            .show(ui, |ui| {
                // Without the mode the rows would promise limits that may not apply.
                if self.auto.ready().is_none() {
                    note(ui, MODE_FIRST);
                    return;
                }
                let auto = self.seen().on;
                for (key, name, default, row_tier) in DIAL_ROWS {
                    let mut tier = if auto {
                        4
                    } else {
                        self.dial
                            .get(key)
                            .and_then(|t| TIERS.iter().position(|(id, _)| id == t))
                            .unwrap_or(default)
                    };
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(90.0, ui.spacing().interact_size.y),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_width(90.0);
                                SMALL.line_label(ui, name, l.txt_2);
                            },
                        );
                        ui.spacing_mut().slider_width = (ui.available_width() - 110.0).max(80.0);
                        let slider = egui::Slider::new(&mut tier, 0..=4).show_value(false);
                        let r = ui.add_enabled(!auto, slider);
                        ui.ctx().accesskit_node_builder(r.id, |n| {
                            n.set_label(format!("{name} auto-run ceiling"));
                        });
                        if r.changed() {
                            self.dial
                                .insert(key.to_owned(), TIERS[tier.min(4)].0.to_owned());
                            let _ = ctx.prefs().set(DIAL_KEY, &json!(self.dial).to_string());
                        }
                        let (id, mut word) = TIERS[tier.min(4)];
                        // Only a shell command has a tier of its own: any other row's stop is yes or no.
                        if let Some(needs) = row_tier.filter(|_| tier < 4) {
                            word = if tier >= needs { "allowed" } else { "blocked" };
                        }
                        CAPTION.line_label(ui, &format!("{id} {word}"), l.txt_2);
                    });
                }
                note(ui, if auto { FULL_AUTO_FOOT } else { DIAL_FOOT });
            });
    }

    fn step_schedule(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.guided {
            PANEL_TITLE.line_label(ui, "Run now or on a schedule?", look(ui.ctx()).txt);
        }
        note(
            ui,
            "Run once now, or save it as an automation that runs on a cadence while the app is open.",
        );
        heading(ui, "Schedule", "save as an automation");
        ui.horizontal(|ui| {
            let options = [
                ("off", "Run once now"),
                ("interval", "Every\u{2026}"),
                ("daily", "Daily at\u{2026}"),
            ]
            .map(|(v, t)| Choice {
                value: v.into(),
                label: t.into(),
            });
            let mut kind = match (self.scheduled, self.schedule.sched) {
                (false, _) => "off",
                (true, Sched::Every) => "interval",
                (true, Sched::Daily) => "daily",
            }
            .to_owned();
            if select(ui, "Schedule", &mut kind, &options, 130.0) {
                self.scheduled = kind != "off";
                self.schedule.sched = if kind == "daily" {
                    Sched::Daily
                } else {
                    Sched::Every
                };
            }
            if !self.scheduled {
                return;
            }
            if self.schedule.sched == Sched::Daily {
                ui.add(TextInput::new(&mut self.schedule.hhmm, "Time (HH:MM)").width(70.0));
            } else {
                ui.add(TextInput::new(&mut self.schedule.every, "Every how many").width(64.0));
                let units = [("min", "minutes"), ("hour", "hours")].map(|(v, t)| Choice {
                    value: v.into(),
                    label: t.into(),
                });
                let mut unit = if self.schedule.unit == Unit::Hours {
                    "hour"
                } else {
                    "min"
                }
                .to_owned();
                if select(ui, "Unit", &mut unit, &units, 100.0) {
                    self.schedule.unit = if unit == "hour" {
                        Unit::Hours
                    } else {
                        Unit::Minutes
                    };
                }
            }
        });
        if self.scheduled && self.seen().state.allowed {
            let mut on = self.run_auto.unwrap_or(self.seen().on);
            if ui.checkbox(&mut on, RUN_AUTO).changed() {
                self.run_auto = Some(on);
            }
            note(ui, RUN_AUTO_WHAT);
        }
        self.brief.ui(ui, &self.ask, ctx);
    }

    /// What is said of a mode that is being read or could not be.
    fn mode_line(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        let waits = self.run_checked || matches!(self.auto, Fetch::Loading);
        let (words, ink) = match &self.auto {
            _ if waits => ("Reading the mode\u{2026}".to_owned(), l.txt_3),
            Fetch::Failed(why) if why == LOOP_ANSWERED => {
                (format!("Couldn't read the mode: {why}"), l.red_txt)
            }
            Fetch::Failed(_) => ("Couldn't read the mode".to_owned(), l.red_txt),
            _ => return,
        };
        // A read that hangs has no timeout of its own.
        let late = ctx.time() - self.mode_read_at >= MODE_PATIENCE_S;
        if waits && !late {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(MODE_PATIENCE_S));
        }
        let retry = ui
            .horizontal(|ui| {
                SMALL.line_label(ui, &words, ink);
                (!waits || late) && ui.button("Retry").clicked()
            })
            .inner;
        if retry {
            if self.run_checked {
                self.fetch_mode(ctx);
            } else {
                self.read_mode(ctx);
            }
        }
    }

    /// The estimate, Back, Cancel, Save automation, Next and Run loop.
    fn actions(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Option<Launch> {
        let l = look(ui.ctx());
        self.estimate(ui);
        if self.apply.is_some() {
            SMALL.line_label(ui, "Applying your choices\u{2026}", l.txt_3);
        }
        let last = !self.guided || self.step == STEPS;
        let mut run = None;
        if std::mem::take(&mut self.go) {
            run = self.press_run(ctx);
            // A queued setting is sent on the next frame.
            ui.ctx().request_repaint();
        }
        let ready = self.auto.ready().is_some();
        self.mode_line(ui, ctx);
        let full_auto = if !last {
            None
        } else if self.scheduled {
            self.save_in_full_auto()
                .then_some("Full auto: each scheduled run will use every tool without asking.")
        } else {
            self.seen()
                .on
                .then_some("Full auto is on: this loop will use every tool without asking.")
        };
        if let Some(words) = full_auto {
            SMALL.label(ui, words, l.amber_txt);
        }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // A schedule has its own main button; "Run loop" would leave the schedule out.
                if last && !self.scheduled && self.apply.is_none() {
                    let b = Button::new("Run loop").icon("bolt").kind(ButtonKind::Ok);
                    if ui.add_enabled(ready && !self.run_checked, b).clicked() {
                        // The mode may have changed since the form read it.
                        self.run_checked = true;
                        self.fetch_mode(ctx);
                        ui.ctx().request_repaint();
                    }
                }
                if !last
                    && ui
                        .add(Button::new("Next").icon("chevron").kind(ButtonKind::Ok))
                        .clicked()
                {
                    if self.step == 1 && self.goal.trim().is_empty() {
                        warn(
                            ctx,
                            "Add a goal",
                            "Describe what the loop should accomplish.",
                        );
                    } else {
                        self.step += 1;
                        self.focus = true;
                    }
                }
                if last && self.scheduled {
                    let save = Button::new("Save automation")
                        .icon("clock")
                        .kind(ButtonKind::Ok);
                    let r = ui.add_enabled(ready && !self.saving, save);
                    // Checked before the note: an accept must not end in "Add a goal".
                    if r.clicked() && self.savable(ctx) {
                        if self.save_in_full_auto() && !self.seen().state.accepted {
                            self.note = Some((RiskNote::opened_by(r.id), Noted::Save));
                        } else {
                            self.save(ctx);
                        }
                    }
                }
                if ui.add(Button::new("Cancel")).clicked() {
                    self.closing = true;
                }
                if self.guided && self.step > 1 && ui.add(Button::new("Back")).clicked() {
                    self.step -= 1;
                    self.focus = true;
                }
            });
        });
        run
    }

    fn estimate(&self, ui: &mut Ui) {
        // With no model known yet the list price of an unknown model stands in, as in the original.
        let maker = self.maker().unwrap_or_default();
        #[expect(clippy::cast_precision_loss, clippy::as_conversions, reason = "1..=20")]
        let max = iterations(&self.max) as f64;
        let checker = self.checker.ready().map_or(maker, |c| {
            if c.selected.is_empty() {
                c.recommended.as_str()
            } else {
                c.selected.as_str()
            }
        });
        let ledger = self.ledger.as_ref();
        let (maker_price, maker_from) = price_for(maker, ledger);
        let (checker_price, checker_from) = price_for(checker, ledger);
        let rate = assumed_cache_rate(ledger);
        let tok = estimate_goal_tokens(max);
        let per_m = |p: lucid_models::model_pricing::Price| Price {
            in_per_m: p.in_per_m,
            out_per_m: p.out_per_m,
        };
        let cost = estimate_goal_cost(max, per_m(maker_price), per_m(checker_price), rate);
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "small counts"
        )]
        let tokens = format_tokens(tok.total as f64);
        let loops = if tok.iters == 1 { "loop" } else { "loops" };
        let text = format!(
            "~{} \u{b7} ~{tokens} tokens \u{b7} {} {loops}",
            format_usd(cost.net),
            tok.iters
        );
        let r = CAPTION.line_label(ui, &text, look(ui.ctx()).txt_3);
        let priced = if maker_from == PriceSource::Actual || checker_from == PriceSource::Actual {
            "your actual metered prices"
        } else {
            "list-price estimates"
        };
        #[expect(
            clippy::cast_precision_loss,
            clippy::as_conversions,
            reason = "small constants"
        )]
        let (per_maker, per_checker) = (
            format_tokens(MAKER_TOKENS_PER_ITER as f64),
            format_tokens(CHECKER_TOKENS_PER_ITER as f64),
        );
        tooltip(
            r,
            &format!(
                "Estimated run cost|Up to ~{} and ~{tokens} tokens: maker {} (~{per_maker}/iter), checker {} (~{per_checker}/iter). Priced with {priced}, after ~{:.0}% prompt-cache savings (about {} saved). This is a ceiling; a loop usually stops earlier the moment its condition holds.",
                format_usd(cost.net),
                if maker.is_empty() {
                    "your model".to_owned()
                } else {
                    wire::model_name(maker, "")
                },
                wire::model_name(checker, ""),
                rate * 100.0,
                format_usd(cost.savings),
            ),
        );
    }

    /// The iteration cap and the budget of the fields.
    fn limits(&self) -> Result<(u64, f64), Unread> {
        if number(&self.max).is_err() {
            return Err(MAX_UNREAD);
        }
        if number(&self.budget).is_err() {
            return Err(BUDGET_UNREAD);
        }
        Ok((iterations(&self.max), budget(&self.budget)))
    }

    fn press_run(&mut self, ctx: &AreaCtx<'_>) -> Option<Launch> {
        let goal = self.goal.trim();
        if goal.is_empty() {
            warn(
                ctx,
                "Add a goal",
                "Describe what the loop should accomplish.",
            );
            return None;
        }
        let (max, cap) = match self.limits() {
            Ok(limits) => limits,
            Err((title, words)) => {
                warn(ctx, title, words);
                return None;
            }
        };
        let command = self.command.trim();
        let mut body = json!({
            "goal": goal,
            "condition": if command.is_empty() { goal } else { command },
            "maxIters": max,
            "budgetUsd": cap,
            "dial": self.dial,
        });
        if !command.is_empty() {
            body["command"] = command.into();
        }
        if !self.criteria.is_empty() {
            body["criteria"] = self.criteria.as_str().into();
        }
        let launch = Launch {
            path: "/api/goal",
            body,
            line: user_line("/goal", false, goal, command, max),
            goal: goal.to_owned(),
        };
        let steps = self.changes();
        if steps.is_empty() {
            return Some(launch);
        }
        self.apply = Some(Apply {
            steps,
            launch,
            ready: true,
        });
        None
    }

    /// What differs from the session and must be set before the run.
    fn changes(&self) -> VecDeque<(&'static str, Want, EngineCall)> {
        let mut out = VecDeque::new();
        let set = |id: &str, v: &str| {
            let body = json!({ "configId": id, "value": v }).to_string();
            EngineCall::post("/api/setConfig", body)
        };
        if let Some((model, think)) = self.with.config.ready() {
            let pick = self.with.model.as_deref();
            let pick = pick.filter(|v| !v.is_empty() && *v != model.current);
            if let Some(v) = pick {
                let want = Want::Config("model", v.to_owned());
                out.push_back(("model", want, set("model", v)));
            }
            // The level the form shows is the one that runs, whatever a new model brings with it:
            // app.ts reads the config again after the model and sends the shown level if it differs.
            let level = self.with.thinking.as_deref().unwrap_or(&think.current);
            if !think.options.is_empty()
                && !level.is_empty()
                && (pick.is_some() || level != think.current)
            {
                let want = if self.with.thinking.is_some() {
                    Want::Config("thinking", level.to_owned())
                } else {
                    Want::Level(level.to_owned())
                };
                out.push_back(("thinking level", want, set("thinking", level)));
            }
        }
        let pick = &self.with.skill;
        if *pick != self.with.skill_on {
            let body = skill_list().find(|s| s.name == *pick).map_or_else(
                || json!({ "clear": true }),
                |s| json!({ "name": s.name, "prompt": s.system_prompt }),
            );
            let call = EngineCall::post("/api/skill", body.to_string());
            out.push_back(("skill", Want::Skill(pick.clone()), call));
        }
        if let Some(p) = self
            .with
            .persona
            .as_deref()
            .filter(|p| *p != self.with.persona_now)
        {
            let body = if p.is_empty() {
                json!({ "clear": true })
            } else {
                json!({ "id": p })
            };
            let call = EngineCall::post("/api/asksage/persona", body.to_string());
            out.push_back(("persona", Want::Persona(p.to_owned()), call));
        }
        out
    }

    /// Whether a save asks for the schedule's full auto.
    fn save_in_full_auto(&self) -> bool {
        let seen = self.seen();
        seen.state.allowed && self.run_auto.unwrap_or(seen.on)
    }

    /// Whether the form can be saved; says why not.
    fn savable(&self, ctx: &AreaCtx<'_>) -> bool {
        if self.goal.trim().is_empty() {
            warn(ctx, "Add a goal", "An automation needs a goal to pursue.");
            return false;
        }
        if number(&self.max).is_err() {
            warn(ctx, MAX_UNREAD.0, MAX_UNREAD.1);
            return false;
        }
        true
    }

    fn save(&mut self, ctx: &AreaCtx<'_>) {
        let goal = self.goal.trim();
        let command = self.command.trim();
        let mut body = json!({
            "goal": goal,
            "condition": if command.is_empty() { goal } else { command },
            "maxIters": iterations(&self.max),
            "cadence": self.schedule.cadence(),
        });
        let auto = self.save_in_full_auto();
        body["fullAuto"] = auto.into();
        body["acceptRisk"] = auto.into();
        if !command.is_empty() {
            body["command"] = command.into();
        }
        let call = EngineCall::post("/api/automations", body.to_string());
        self.saving = true;
        let goal = self.goal.clone();
        self.ask.data(ctx, call, move |f, d, ctx| {
            f.saving = false;
            if d.is_ok() {
                f.saved = Some(goal);
            }
            match d {
                // The engine saves the schedule also when it refuses its full auto.
                Ok(saved) if auto && saved["fullAuto"] != true => warn(
                    ctx,
                    "Automation saved",
                    "Full auto was not turned on for it: it keeps to the limits a /goal has by default.",
                ),
                Ok(_) => ctx.toast(
                    ToastOpts::new(
                        "Automation saved",
                        "It's disabled until you enable it below.",
                    )
                    .timeout(2600.0),
                ),
                Err(why) => warn(ctx, "Could not save", why),
            }
            History::load_automations(&f.ask, ctx);
        });
    }
}

/// The skills a loop may run with: the Agent build's built-ins, minus the planning ones.
fn skill_list() -> impl Iterator<Item = &'static BundledSkill> {
    installed_skills(Flavor::Agent).filter(|s| !SKILL_DENY.contains(&s.command))
}

/// `prettyLevel`.
fn pretty_level(name: &str) -> String {
    let v = name.to_lowercase();
    if v == "xhigh" {
        return "X-High".into();
    }
    let mut c = v.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// `personaTitle`: the first few words of the description, without its boilerplate start.
fn persona_title(desc: &str, id: &str) -> String {
    const STARTS: [&str; 10] = [
        "use this persona when exploring ",
        "use this persona when ",
        "use this persona to ",
        "use this persona for ",
        "use this persona if ",
        "this persona acts as ",
        "this persona is an ",
        "this persona is a ",
        "this is an ",
        "this is a ",
    ];
    let d = desc.trim();
    let d = STARTS
        .iter()
        .find(|p| d.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)))
        .map_or(d, |p| &d[p.len()..]);
    let first = d.split(['.', '\n']).next().unwrap_or_default();
    let words: Vec<&str> = first.split_whitespace().take(6).collect();
    let mut t = words.join(" ");
    if t.is_empty() {
        return format!("Persona {id}");
    }
    if t.chars().count() > 36 {
        let cut: String = t.chars().take(35).collect();
        t = format!("{}\u{2026}", cut.trim_end());
    }
    let mut c = t.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iteration_and_budget_fields_read_as_the_original() {
        for text in ["$5", "5$", "2,50", "5 usd", "3 rounds", "inf", "NaN"] {
            assert_eq!(number(text), Err(()), "{text}");
        }
        assert_eq!(number(" "), Ok(None));
        assert_eq!(number(" 2.50 "), Ok(Some(2.5)));
        for (text, n) in [("", 6), ("0", 6), ("-3", 1), ("99", 20), ("4", 4), ("x", 6)] {
            assert_eq!(iterations(text), n, "{text}");
        }
        assert!(budget("-1").abs() < f64::EPSILON);
        assert!((budget("0.5") - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn persona_titles_and_levels() {
        assert_eq!(
            persona_title("This is a careful reviewer. More.", "7"),
            "Careful reviewer"
        );
        assert_eq!(persona_title("  ", "7"), "Persona 7");
        assert_eq!(pretty_level("xhigh"), "X-High");
        assert_eq!(pretty_level("low"), "Low");
    }
}
