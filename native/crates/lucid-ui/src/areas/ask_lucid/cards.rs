// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Action cards under an answer (`addAction` in `desktop/renderer/ask_lucid_panel.ts`, labels and
//! detail rows from `desktop/ask_lucid_actions.ts`, the edit image card from
//! `desktop/renderer/ask_image_card.ts`, and `runAskAction` in `desktop/renderer/app.ts`).
//!
//! The engine already validated and scanned every action it sends; a card shows it, and only
//! Confirm makes the call, the same route the renderer calls. The area holds no policy.

use std::hash::{BuildHasher as _, RandomState};
use std::sync::{Arc, Mutex};

use egui::{Button, Color32, Frame, Id, Margin, RadioButton, RichText, TextWrapMode, Ui};
use lucid_ui_kit::widgets::{button, one_line_label, tooltip};
use serde_json::{Value as Json, json};

use super::image_card::{
    ActionImage, IMAGE_MODEL_KEY, ImageCardState, ImageModelOption, ImageModelsView,
    image_card_state, image_for_action, read_saved_image_model,
};
use super::wire::Reply;
use crate::areas::preview::Offer;
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError, ShellEvent};

/// The edit image card while the models are read.
pub const CHECKING_LINE: &str = "Checking which image models are connected";
/// How long "Copied" or "Not found" stays on a button (s).
const FLASH_S: f64 = 1.4;

/// Width of the detail rows' label column.
const DETAIL_KEY_W: f32 = 96.0;

type Slot = Arc<Mutex<Option<Result<String, EngineError>>>>;

/// What an action does (`AskActionKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// `spawn_lane`.
    SpawnLane,
    /// `prompt_lane`.
    PromptLane,
    /// `add_orbit_task`.
    AddOrbitTask,
    /// `open_view`.
    OpenView,
    /// `set_setting`.
    SetSetting,
    /// `edit_image`.
    EditImage,
}

impl Kind {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "spawn_lane" => Self::SpawnLane,
            "prompt_lane" => Self::PromptLane,
            "add_orbit_task" => Self::AddOrbitTask,
            "open_view" => Self::OpenView,
            "set_setting" => Self::SetSetting,
            "edit_image" => Self::EditImage,
            _ => return None,
        })
    }

    /// The card's kind label (`ASK_KIND_LABEL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::SpawnLane => "Start a fleet agent",
            Self::PromptLane => "Send a prompt to an agent",
            Self::AddOrbitTask => "Add a Fleet Orbit task",
            Self::OpenView => "Open a view",
            Self::SetSetting => "Change a setting",
            Self::EditImage => "Edit image",
        }
    }
}

/// How much an action changes (`AskRisk`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Risk {
    /// `low`.
    Low,
    /// `setting`.
    Setting,
    /// `write`.
    Write,
    /// `command`.
    Command,
    /// `external`.
    External,
}

impl Risk {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "low" => Self::Low,
            "setting" => Self::Setting,
            "write" => Self::Write,
            "command" => Self::Command,
            "external" => Self::External,
            _ => return None,
        })
    }

    /// The card's risk label (`ASK_RISK_LABEL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Only changes what you see",
            Self::Setting => "Changes one preference",
            Self::Write => "Starts agent work",
            Self::Command => "Starts agent work and runs a command",
            Self::External => "Sends your image to an outside model",
        }
    }
}

/// One proposed action as the engine sent it (`AskAction`).
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    /// What it does.
    pub kind: Kind,
    /// The card's title.
    pub label: String,
    /// Why Lucid proposes it; may be empty.
    pub why: String,
    /// How much it changes.
    pub risk: Risk,
    /// The kind's params, as sent.
    pub params: Json,
}

impl Action {
    /// Reads one entry of a reply's `actions`; `None` for a shape the panel does not know.
    pub fn from_json(v: &Json) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Json::as_str);
        Some(Self {
            kind: Kind::parse(s("kind")?)?,
            label: s("label").unwrap_or_default().to_owned(),
            why: s("why").unwrap_or_default().to_owned(),
            risk: Risk::parse(s("risk")?)?,
            params: v.get("params").filter(|p| p.is_object())?.clone(),
        })
    }

    fn p(&self, k: &str) -> &str {
        self.params
            .get(k)
            .and_then(Json::as_str)
            .unwrap_or_default()
    }

    fn list(&self, k: &str) -> Vec<&str> {
        self.params
            .get(k)
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .collect()
    }

    fn image(&self) -> f64 {
        self.params
            .get("image")
            .and_then(Json::as_f64)
            .unwrap_or(0.0)
    }
}

/// The holiday and event theme ids (`SEASONS` in `seasons.ts`; a test holds the two together).
pub const SEASON_IDS: [&str; 21] = [
    "new-year",
    "mlk-day",
    "super-bowl",
    "valentines",
    "presidents-day",
    "st-patricks",
    "easter",
    "mothers-day",
    "memorial-day",
    "fathers-day",
    "juneteenth",
    "world-cup",
    "independence-day",
    "olympics",
    "labor-day",
    "indigenous-peoples",
    "elections",
    "halloween",
    "veterans-day",
    "thanksgiving",
    "christmas",
];

/// The label of a setting key Lucid may change (`ASK_SETTINGS[key].label`).
pub fn setting_label(key: &str) -> &str {
    match key {
        "season.follow" => "Follow the holiday calendar",
        "season.theme" => "Holiday theme",
        "theme" => "Color theme",
        "mini.presence" => "Mini Lucid",
        "suggest.enabled" => "Lucid may suggest things",
        "sessions.autoArchive" => "Auto-archive old sessions",
        "toolOutput.window" => "Tool output window",
        other => other,
    }
}

/// Exactly what Confirm will do, as labeled rows (`actionDetails`).
pub fn details(a: &Action) -> Vec<(&'static str, String)> {
    let p = |k| a.p(k).to_owned();
    match a.kind {
        Kind::SpawnLane => vec![("New agent", p("name")), ("First prompt", p("prompt"))],
        Kind::PromptLane => vec![("Agent", p("laneId")), ("Prompt", p("text"))],
        Kind::AddOrbitTask => {
            let checks: Vec<String> = a
                .list("checks")
                .iter()
                .map(|c| {
                    c.strip_prefix("$ ")
                        .map_or_else(|| (*c).to_owned(), |cmd| format!("command: {cmd}"))
                })
                .collect();
            let mut rows = vec![
                ("Task", p("title")),
                ("Runs on agent", p("assignee")),
                ("Prompt", p("prompt")),
                ("Must deliver", p("outputContract")),
                ("Checks", checks.join("\n")),
            ];
            let after = a.list("dependsOn");
            if !after.is_empty() {
                rows.push(("After", after.join(", ")));
            }
            rows
        }
        Kind::SetSetting => vec![
            ("Setting", setting_label(a.p("key")).to_owned()),
            ("New value", p("value")),
        ],
        Kind::EditImage => vec![
            ("Image", format!("Image {} you attached", a.image())),
            ("Change", p("instruction")),
            ("Model", "Chosen when you confirm".to_owned()),
            (
                "Sends",
                "This image and the change go to the image model's provider, which may charge for it"
                    .to_owned(),
            ),
        ],
        Kind::OpenView => vec![("View", p("view"))],
    }
}

/// The note under the cards when some proposals were not turned into cards (`droppedLine`).
pub fn dropped_line(n: f64) -> String {
    if n <= 0.0 || n.is_nan() {
        return String::new();
    }
    #[expect(clippy::float_cmp, reason = "JS `n === 1`")]
    let one = n == 1.0;
    let (head, they) = if one {
        ("One proposed action was".to_owned(), "it was")
    } else {
        (format!("{n} proposed actions were"), "they were")
    };
    format!(
        "{head} not shown: {they} not valid, named something Lucid was not shown, or did not pass the security scan."
    )
}

/// The result of a confirmed action (`AskActionResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Done (true) or failed.
    pub ok: bool,
    /// What happened, in the user's words.
    pub message: String,
    /// The saved file of an image edit.
    pub image: Option<String>,
}

fn done(message: impl Into<String>) -> Outcome {
    Outcome {
        ok: true,
        message: message.into(),
        image: None,
    }
}

fn fail(message: impl Into<String>) -> Outcome {
    Outcome {
        ok: false,
        message: message.into(),
        image: None,
    }
}

fn failed(what: &str, why: Option<&str>) -> Outcome {
    let why = why
        .filter(|w| !w.is_empty())
        .unwrap_or("the engine did not answer");
    fail(format!("{what}: {why}."))
}

/// The `data` of an engine answer, as `getData`/`post` in bridge.ts read it (null = no answer).
fn data(r: Result<String, EngineError>) -> Option<Json> {
    let v: Json = serde_json::from_str(&r.ok()?).ok()?;
    v.get("data").filter(|d| !d.is_null()).cloned()
}

fn field<'a>(v: Option<&'a Json>, k: &str) -> Option<&'a str> {
    v?.get(k)?.as_str()
}

/// A fresh queue stage id: a dedup key for retries, 32 hex digits from two hashes of an
/// OS-seeded `RandomState`. Not the 16 crypto-random bytes of `newStageId`; it only has to differ
/// between stagings.
fn stage_id() -> String {
    let r = RandomState::new();
    format!("{:016x}{:016x}", r.hash_one(1u8), r.hash_one(2u8))
}

/// Where a confirmed action is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Workspace,
    Spawn,
    FirstPrompt(String),
    Prompt,
    Task,
    ArchiveRead,
    ArchiveSave,
    ResultWindow,
    Pref,
    Edit,
}

enum Next {
    Call(Step, EngineCall),
    Done(Outcome),
}

/// The first call of a confirmed action, or its result when it needs none.
fn start(a: &Action, model: Option<&str>, images: &[Arc<str>], ctx: &AreaCtx<'_>) -> Next {
    let call =
        |step, path: &str, body: Json| Next::Call(step, EngineCall::post(path, body.to_string()));
    match a.kind {
        Kind::OpenView => {
            let v = a.p("view");
            let id = match v {
                "fleet" => AreaId::Fleet,
                "orbit" => AreaId::Orbit,
                "knowledge" => AreaId::KnowledgeFlat,
                "preview" => AreaId::Preview,
                "skills" => AreaId::SkillsPlugins,
                "local-models" => AreaId::Providers,
                // quirk: "voice" opens Settings, as the renderer's last branch does (its voice section).
                _ => AreaId::Settings,
            };
            ctx.open(id);
            // ponytail: the features-found ledger (`markFeaturesSeen`) is the onboarding area's (ASK-097).
            Next::Done(done(format!("Opened the {v} view.")))
        }
        Kind::SpawnLane => Next::Call(Step::Workspace, EngineCall::get("/api/workspace")),
        Kind::PromptLane => call(
            Step::Prompt,
            "/api/fleet/queue",
            json!({"laneId": a.p("laneId"), "text": a.p("text"), "stageId": stage_id()}),
        ),
        Kind::AddOrbitTask => call(Step::Task, "/api/fleet/goal/task", a.params.clone()),
        Kind::SetSetting => {
            let (key, value) = (a.p("key"), a.p("value"));
            match key {
                "sessions.autoArchive" => Next::Call(
                    Step::ArchiveRead,
                    EngineCall::get("/api/sessions/archive-policy"),
                ),
                "toolOutput.window" => {
                    let setting = value
                        .parse::<f64>()
                        .ok()
                        .filter(|_| value != "auto")
                        .map_or_else(|| json!("auto"), |n| json!(n));
                    call(
                        Step::ResultWindow,
                        "/api/result-window",
                        json!({"setting": setting}),
                    )
                }
                // The engine-kept prefs (`ui_pref_keys.ts`), written as `setSeasonPref` and
                // `setSuggestEnabled` write them; null removes the key.
                // Refused here, as the renderer does (app.ts `runAskAction`): the engine only checks
                // the id's shape.
                "season.theme" if value != "none" && !SEASON_IDS.contains(&value) => Next::Done(
                    fail(format!("There is no holiday theme called \"{value}\".")),
                ),
                "season.follow" | "season.theme" | "suggest.enabled" => {
                    let (pref, v) = match key {
                        "season.follow" => ("lucid.season.auto", (value == "on").then_some("1")),
                        "season.theme" => ("lucid.season.pick", (value != "none").then_some(value)),
                        _ => ("lucid.suggest.enabled", (value == "off").then_some("0")),
                    };
                    call(
                        Step::Pref,
                        "/api/ui/prefs",
                        json!({"key": pref, "value": v}),
                    )
                }
                // ponytail: theme and mini.presence live in the renderer's localStorage, no Rust store yet.
                _ => Next::Done(fail(format!(
                    "{} cannot be changed from here yet. Change it in Settings.",
                    setting_label(key)
                ))),
            }
        }
        Kind::EditImage => {
            let Some(model) = model else {
                return Next::Done(fail("No image model was chosen for this edit."));
            };
            match image_for_action(Some(images), a.image()) {
                ActionImage::Err(e) => Next::Done(fail(e)),
                ActionImage::Ok {
                    data,
                    mime_type: mime,
                } => call(
                    Step::Edit,
                    "/api/image/edit",
                    json!({"modelId": model, "prompt": a.p("instruction"), "image": {"data": data, "mimeType": mime}}),
                ),
            }
        }
    }
}

#[expect(clippy::too_many_lines, reason = "one arm per step, as `runAskAction`")]
/// The next call or the result once `step` answered `r` (the rest of `runAskAction`).
fn advance(a: &Action, step: Step, r: Result<String, EngineError>, ctx: &AreaCtx<'_>) -> Next {
    let d = data(r);
    let d = d.as_ref();
    let ok = d.and_then(|d| d.get("ok")) == Some(&Json::Bool(true));
    let setting_done = || {
        done(format!(
            "{} is now {}. You can change it back in Settings.",
            setting_label(a.p("key")),
            a.p("value")
        ))
    };
    match step {
        Step::Workspace => match field(d, "current").filter(|c| !c.is_empty()) {
            None => Next::Done(fail(
                "There is no workspace folder open to start an agent in.",
            )),
            Some(cwd) => Next::Call(
                Step::Spawn,
                EngineCall::post(
                    "/api/fleet/spawn",
                    json!({"cwd": cwd, "name": a.p("name")}).to_string(),
                ),
            ),
        },
        Step::Spawn => {
            let lane = d.and_then(|d| d.get("lane"));
            match (ok, field(lane, "id")) {
                (true, Some(id)) => Next::Call(
                    Step::FirstPrompt(field(lane, "name").unwrap_or_default().to_owned()),
                    EngineCall::post(
                        "/api/fleet/queue",
                        json!({"laneId": id, "text": a.p("prompt"), "stageId": stage_id()})
                            .to_string(),
                    ),
                ),
                _ => Next::Done(failed("The agent could not start", field(d, "reason"))),
            }
        }
        Step::FirstPrompt(name) => {
            ctx.open(AreaId::Fleet);
            Next::Done(if ok {
                done(format!(
                    "Started agent \"{name}\" and staged its first prompt. The Fleet view is open: the prompt runs there."
                ))
            } else {
                failed(
                    &format!("Agent \"{name}\" started, but its first prompt could not be staged"),
                    field(d, "reason"),
                )
            })
        }
        Step::Prompt => Next::Done(if ok {
            ctx.open(AreaId::Fleet);
            done(format!(
                "Staged on agent {}. The Fleet view is open: it runs there when that agent is idle.",
                a.p("laneId")
            ))
        } else {
            failed("The prompt could not be staged", field(d, "reason"))
        }),
        Step::Task => Next::Done(if ok {
            done(format!(
                "Added \"{}\" to the Fleet Orbit goal, assigned to agent {}.",
                a.p("title"),
                a.p("assignee")
            ))
        } else {
            // quirk: `t && !t.ok ? t.error : undefined`: no answer and a refusal without text read the same.
            failed("The task could not be added", field(d, "error"))
        }),
        Step::ArchiveRead => match d.and_then(|d| d.get("policy")).and_then(Json::as_object) {
            None => Next::Done(fail("The archive rule could not be read.")),
            Some(policy) => {
                let mut policy = policy.clone();
                policy.insert("auto".to_owned(), Json::Bool(a.p("value") == "on"));
                Next::Call(
                    Step::ArchiveSave,
                    EngineCall::post(
                        "/api/sessions/archive-policy",
                        Json::Object(policy).to_string(),
                    ),
                )
            }
        },
        Step::ArchiveSave => Next::Done(if d.is_some() {
            setting_done()
        } else {
            fail("The archive rule could not be saved.")
        }),
        Step::Pref => Next::Done(if d.is_some() {
            setting_done()
        } else {
            fail(format!("{} could not be saved.", setting_label(a.p("key"))))
        }),
        Step::ResultWindow => Next::Done(if d.is_some() {
            setting_done()
        } else {
            fail("The tool output window could not be saved.")
        }),
        Step::Edit => Next::Done(match d {
            None => fail("The image could not be edited: the engine did not answer."),
            // A refusal with no text reads as no answer, never an empty result.
            Some(_) if !ok => match field(d, "error").filter(|e| !e.is_empty()) {
                Some(e) => fail(e),
                None => fail("The image could not be edited: the engine did not answer."),
            },
            Some(_) => {
                let path = field(d, "path").unwrap_or_default().to_owned();
                show_in_preview(ctx, &path);
                let provider = match field(d, "provider").unwrap_or_default() {
                    "openai" => "OpenAI",
                    "google" => "Google",
                    "xai" => "xAI",
                    other => other,
                };
                let model = field(d, "model").unwrap_or_default();
                Outcome {
                    ok: true,
                    message: format!("Edited with {provider} ({model}). Saved to:"),
                    image: Some(path),
                }
            }
        }),
    }
}

/// The edit image card's model area.
#[derive(Debug)]
enum Models {
    /// Not asked yet (asked on the first frame the card is drawn).
    Unasked,
    Checking(Slot),
    Ready {
        state: ImageCardState,
        all: Vec<ImageModelOption>,
        chosen: Option<String>,
        /// The choice came from the chooser, so Confirm remembers it.
        picked: bool,
    },
}

#[derive(Debug)]
enum State {
    Open,
    Working(Step, Slot),
    Done(Outcome),
}

/// One card.
#[derive(Debug)]
struct Card {
    /// Its place in the reply: the widget ids carry it, so a dismissed card's focus never moves on
    /// to the next one.
    id: usize,
    action: Action,
    state: State,
    models: Models,
    copied_at: Option<f64>,
    dismissed: bool,
    /// The remembered model id, read from egui memory each frame.
    saved: Option<String>,
    /// The conversation note of a finished edit, not yet handed to the panel.
    note: Option<String>,
}

/// The cards under one answer.
#[derive(Debug)]
pub struct Cards {
    list: Vec<Card>,
    /// The data URLs of the question these answer, for `edit_image`.
    images: Vec<Arc<str>>,
}

impl Cards {
    /// The cards of `reply`; `images` are the data URLs attached to its question. `None` when there
    /// is nothing to show.
    pub fn new(reply: &Reply, images: Vec<Arc<str>>) -> Option<Self> {
        let list: Vec<Card> = reply
            .actions
            .iter()
            .filter_map(Action::from_json)
            .enumerate()
            .map(|(id, action)| Card {
                id,
                models: Models::Unasked,
                action,
                state: State::Open,
                copied_at: None,
                dismissed: false,
                saved: None,
                note: None,
            })
            .collect();
        (!list.is_empty()).then_some(Self { list, images })
    }

    /// Whether a card is waiting on the engine.
    pub fn is_working(&self) -> bool {
        self.list.iter().any(|c| {
            matches!(c.state, State::Working(..)) || matches!(c.models, Models::Checking(_))
        })
    }

    /// Runs the confirmed steps whose replies arrived, drawn or not: a confirmed action finishes
    /// with the panel closed (app.ts `runAskAction`).
    pub fn poll(&mut self, ctx: &AreaCtx<'_>) {
        for card in &mut self.list {
            card.poll(ctx);
        }
    }

    /// Draws the cards; returns the conversation notes of the image edits that just finished
    /// ("I saved the edited image to ...").
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, now: f64) -> Vec<String> {
        let pal = ctx.palette();
        let color = |t: &str, f: Color32| pal.color(t).unwrap_or(f);
        let line = color("line", ui.visuals().widgets.noninteractive.bg_stroke.color);
        let green = color("green-txt", Color32::from_rgb(60, 160, 90));
        let red = color("red-txt", ui.visuals().error_fg_color);
        let saved = ui.data(|d| d.get_temp::<String>(Id::unique(IMAGE_MODEL_KEY)));
        let mut notes = Vec::new();
        for card in &mut self.list {
            card.saved.clone_from(&saved);
            card.poll(ctx);
            let stroke = match &card.state {
                State::Done(o) if o.ok => green,
                State::Done(_) => red,
                _ => line,
            };
            ui.push_id(card.id, |ui| {
                Frame::new()
                    .stroke((1.0, stroke))
                    .corner_radius(10.0)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        card.ui(ui, ctx, &self.images, now);
                    });
            });
            notes.extend(card.note.take());
        }
        self.list.retain(|c| !c.dismissed);
        notes
    }
}

impl Card {
    fn poll(&mut self, ctx: &AreaCtx<'_>) {
        let checked = match &self.models {
            Models::Checking(slot) => slot.lock().expect("lock poisoned").take(),
            _ => None,
        };
        if let Some(r) = checked {
            let view = data(r).and_then(|v| ImageModelsView::from_json(&v));
            let state =
                image_card_state(view.as_ref(), read_saved_image_model(self.saved.as_deref()));
            let all = view.map(|v| v.options).unwrap_or_default();
            self.models = Models::Ready {
                chosen: match &state {
                    ImageCardState::Choice { option, .. } => Some(option.id.clone()),
                    ImageCardState::Ask { options: o } => o.first().map(|o| o.id.clone()),
                    ImageCardState::None { .. } => None,
                },
                picked: matches!(state, ImageCardState::Ask { .. }),
                state,
                all,
            };
        }
        while let State::Working(step, slot) = &self.state {
            let Some(r) = slot.lock().expect("lock poisoned").take() else {
                return;
            };
            let next = advance(&self.action, step.clone(), r, ctx);
            self.state = Self::dispatch(next, ctx);
            if let State::Done(Outcome {
                ok: true,
                image: Some(p),
                ..
            }) = &self.state
            {
                self.note = Some(saved_note(p));
            }
        }
    }

    fn dispatch(next: Next, ctx: &AreaCtx<'_>) -> State {
        match next {
            Next::Done(o) => State::Done(o),
            Next::Call(step, call) => {
                let slot: Slot = Arc::default();
                let sink = Arc::clone(&slot);
                ctx.engine().call(
                    call,
                    Box::new(move |r| *sink.lock().expect("lock poisoned") = Some(r)),
                );
                State::Working(step, slot)
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, images: &[Arc<str>], now: f64) {
        let kind = self.action.kind;
        {
            let a = &self.action;
            ui.horizontal(|ui| {
                one_line_label(ui, a.kind.label());
                one_line_label(ui, a.risk.label());
            });
            ui.add(egui::Label::new(RichText::new(a.label.as_str()).strong()).truncate());
            if !a.why.is_empty() {
                ui.label(RichText::new(a.why.as_str()).weak());
            }
            // All of it wraps: nothing the user confirms is cut off at the edge.
            let value_w =
                (ui.available_width() - DETAIL_KEY_W - ui.spacing().item_spacing.x).max(0.0);
            egui::Grid::new("details")
                .num_columns(2)
                .min_col_width(DETAIL_KEY_W)
                .show(ui, |ui| {
                    for (k, v) in details(a) {
                        // Both cells in a column, so the label lines up with the value's first line.
                        ui.vertical(|ui| ui.label(RichText::new(k).weak()));
                        ui.vertical(|ui| {
                            ui.set_max_width(value_w);
                            ui.add(egui::Label::new(v).wrap());
                        });
                        ui.end_row();
                    }
                });
        }
        let mut confirm_ok = true;
        if kind == Kind::EditImage {
            confirm_ok = self.models_ui(ui, ctx);
        }
        match &self.state {
            State::Done(o) => {
                let o = o.clone();
                ui.label(o.message.as_str());
                if let (true, Some(path)) = (o.ok, &o.image) {
                    self.result_row(ui, ctx, path, now);
                }
            }
            state => {
                let working = matches!(state, State::Working(..));
                let mut go = false;
                ui.horizontal(|ui| {
                    let label = if working { "Working" } else { "Confirm" };
                    go = ui
                        .add_enabled(!working && confirm_ok, Button::new(label))
                        .clicked();
                    if ui.add_enabled(!working, Button::new("Dismiss")).clicked() {
                        self.dismissed = true;
                    }
                });
                if go {
                    let model = self.commit_model(ui);
                    if kind != Kind::EditImage || model.is_some() {
                        let next = start(&self.action, model.as_deref(), images, ctx);
                        self.state = Self::dispatch(next, ctx);
                        self.poll(ctx);
                    }
                }
            }
        }
    }

    /// The model area; returns whether Confirm may run.
    fn models_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        if matches!(self.models, Models::Unasked) && matches!(self.state, State::Open) {
            let slot: Slot = Arc::default();
            let sink = Arc::clone(&slot);
            ctx.engine().call(
                EngineCall::get("/api/image/models"),
                Box::new(move |r| *sink.lock().expect("lock poisoned") = Some(r)),
            );
            self.models = Models::Checking(slot);
            self.poll(ctx);
        }
        let locked = !matches!(self.state, State::Open);
        let Models::Ready {
            state,
            all,
            chosen,
            picked,
        } = &mut self.models
        else {
            ui.label(RichText::new(CHECKING_LINE).weak());
            return false;
        };
        let mut change = false;
        match state {
            ImageCardState::None { line, settings } => {
                ui.label(RichText::new(line.as_str()).weak());
                if *settings {
                    let b = ui.add_enabled(!locked, Button::new("Open Settings"));
                    if tooltip(
                        b,
                        "Go to the Providers card to add an OpenAI, Google Gemini or xAI API key.",
                    )
                    .clicked()
                    {
                        ctx.open(AreaId::Settings);
                    }
                }
                return false;
            }
            ImageCardState::Choice { option, others } => {
                ui.horizontal(|ui| {
                    tooltip(one_line_label(ui, &format!("Uses {}", option.label)), &option.why);
                    if *others > 0 {
                        let b = ui.add_enabled(!locked, Button::new("Change"));
                        change = tooltip(b, "Pick another connected model for this edit. LUCID remembers your pick.").clicked();
                    }
                });
            }
            ImageCardState::Ask { options } => {
                ui.label(
                    RichText::new("Pick the image model for this edit. LUCID remembers your pick.")
                        .weak(),
                );
                for o in options.iter() {
                    let on = chosen.as_deref() == Some(o.id.as_str());
                    let r = ui.add_enabled(!locked, RadioButton::new(on, o.label.as_str()));
                    if tooltip(r, &o.why).clicked() {
                        *chosen = Some(o.id.clone());
                    }
                    if o.recommended {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Recommended").small().strong());
                            ui.add(
                                egui::Label::new(RichText::new(o.why.as_str()).small().weak())
                                    .wrap_mode(TextWrapMode::Truncate),
                            );
                        });
                    }
                }
            }
        }
        if change {
            // The chooser starts on the current model (after Change).
            *state = ImageCardState::Ask {
                options: all.clone(),
            };
            *picked = true;
        }
        chosen.is_some()
    }

    /// The model Confirm uses; a choice made in the chooser is remembered (`commit`).
    fn commit_model(&self, ui: &Ui) -> Option<String> {
        let Models::Ready { chosen, picked, .. } = &self.models else {
            return None;
        };
        if let (Some(id), true) = (chosen, picked) {
            // ponytail: remembered for this run of the app (egui memory); localStorage-like
            // persistence needs a prefs store in AreaCtx.
            ui.data_mut(|d| d.insert_temp(Id::unique(IMAGE_MODEL_KEY), id.clone()));
        }
        chosen.clone()
    }

    /// The saved file under a finished edit: its path (opens Preview), "Copy path".
    fn result_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, path: &str, now: f64) {
        let link = ui.add(
            Button::new(RichText::new(path).underline())
                .frame(false)
                .wrap_mode(TextWrapMode::Truncate),
        );
        if tooltip(
            link,
            "Show the edited image in the Preview panel's Ask Lucid tab.",
        )
        .clicked()
        {
            show_in_preview(ctx, path);
        }
        ui.add_space(4.0);
        let copied = self.copied_at.is_some_and(|at| now - at < FLASH_S);
        if tooltip(
            button(ui, if copied { "Copied" } else { "Copy path" }),
            "Copy the edited image's full path.",
        )
        .clicked()
        {
            ui.ctx().copy_text(path.to_owned());
            self.copied_at = Some(now);
        }
        if self.copied_at.is_some_and(|at| now - at < FLASH_S) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(FLASH_S));
        }
        // ponytail: no "Show in folder": it is the Electron shell's (`shell.showInFolder`), with no
        // engine route; the TS card shows no button either where the shell cannot.
    }
}

/// Opens the Preview panel on its Ask Lucid tab with the edited image (`showAskLucidImage`).
fn show_in_preview(ctx: &AreaCtx<'_>, path: &str) {
    ctx.raise(ShellEvent::of(Offer::AskLucid {
        path: path.to_owned(),
    }));
    ctx.open(AreaId::Preview);
}

/// The conversation note after a successful edit.
pub fn saved_note(path: &str) -> String {
    format!(
        "I saved the edited image to `{path}`. It is open in the Preview panel's Ask Lucid tab."
    )
}
