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

use super::wire::Reply;
use crate::areas::{AreaCtx, AreaId, EngineCall, EngineError};

/// Where a confirmed edit image card's model choice is remembered (`IMAGE_MODEL_KEY`).
pub const IMAGE_MODEL_KEY: &str = "lucid.asklucid.imageModel.v1";
/// The edit image card when no image model is connected (`NO_IMAGE_MODEL_LINE`).
pub const NO_IMAGE_MODEL_LINE: &str = "No image model is connected. Add an OpenAI, Google Gemini or xAI API key in Settings, Providers.";
/// The edit image card when the models could not be read (`IMAGE_MODELS_UNREAD_LINE`).
pub const IMAGE_MODELS_UNREAD_LINE: &str =
    "LUCID could not check which image models are connected. Try again in a moment.";
/// The edit image card while the models are read.
pub const CHECKING_LINE: &str = "Checking which image models are connected";
/// How long "Copied" or "Not found" stays on a button (s).
const FLASH_S: f64 = 1.4;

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

/// One image model the engine can edit with (`ImageModelOptionView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    /// Model id Confirm sends.
    pub id: String,
    /// Display name.
    pub label: String,
    /// Why it is offered.
    pub why: String,
    /// Shown first with "Recommended".
    pub recommended: bool,
}

/// What the edit image card offers (`ImageCardState`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageState {
    /// Confirm cannot run; `settings`: the fix is a key in Settings, Providers.
    None {
        /// Why.
        line: String,
        /// Offer "Open Settings".
        settings: bool,
    },
    /// Confirm runs with `option`; `others` could be picked instead.
    Choice {
        /// The model.
        option: ModelOption,
        /// How many others.
        others: usize,
    },
    /// Several models and nothing remembered: the card asks.
    Ask(Vec<ModelOption>),
}

/// What the card offers, from `GET /api/image/models`'s data (`imageCardState`). `view` is `None`
/// when no answer came.
pub fn image_state(view: Option<&Json>, saved: Option<&str>) -> ImageState {
    let Some(options) = view.and_then(|v| v.get("options")).and_then(Json::as_array) else {
        return ImageState::None {
            line: IMAGE_MODELS_UNREAD_LINE.to_owned(),
            settings: false,
        };
    };
    if let Some(b) = view.and_then(|v| v.get("blocked")).and_then(Json::as_str)
        && !b.is_empty()
    {
        return ImageState::None {
            line: b.to_owned(),
            settings: false,
        };
    }
    let options: Vec<ModelOption> = options
        .iter()
        .map(|o| {
            let s = |k: &str| {
                o.get(k)
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            ModelOption {
                id: s("id"),
                label: s("label"),
                why: s("why"),
                recommended: o.get("recommended") == Some(&Json::Bool(true)),
            }
        })
        .collect();
    if options.is_empty() {
        return ImageState::None {
            line: NO_IMAGE_MODEL_LINE.to_owned(),
            settings: true,
        };
    }
    let others = options.len() - 1;
    if let Some(kept) = saved.and_then(|id| options.iter().find(|o| o.id == id)) {
        return ImageState::Choice {
            option: kept.clone(),
            others,
        };
    }
    if let [only] = options.as_slice() {
        return ImageState::Choice {
            option: only.clone(),
            others: 0,
        };
    }
    ImageState::Ask(options)
}

/// The image a card names, 1-based among the data URLs of its question, as `(base64, mimeType)`
/// (`imageForAction`).
///
/// # Errors
/// The card's message when the image is gone or cannot be read.
pub fn image_for_action(urls: &[String], n: f64) -> Result<(String, String), &'static str> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "checked integral and >= 1"
    )]
    let url = (n.fract() == 0.0 && n >= 1.0)
        .then(|| urls.get(n as usize - 1))
        .flatten()
        .filter(|u| !u.is_empty())
        .ok_or("The image this card names is no longer in the conversation. Attach it again and ask once more.")?;
    parse_image_data_url(url).ok_or("That image could not be read.")
}

/// `parseImageDataUrl`: `data:image/(png|jpe?g|webp|gif);base64,<b64>`, case-insensitive.
fn parse_image_data_url(url: &str) -> Option<(String, String)> {
    let u = url.trim();
    let rest = u.get(..5).filter(|p| p.eq_ignore_ascii_case("data:"))?;
    let rest = &u[rest.len()..];
    let at = rest.to_ascii_lowercase().find(";base64,")?;
    let mime = rest[..at].to_ascii_lowercase();
    let b64 = &rest[at + 8..];
    let ok_mime = matches!(
        mime.as_str(),
        "image/png" | "image/jpg" | "image/jpeg" | "image/webp" | "image/gif"
    );
    let ok_b64 = !b64.is_empty()
        && b64
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='));
    if !ok_mime || !ok_b64 {
        return None;
    }
    let mime = if mime == "image/jpg" {
        "image/jpeg".to_owned()
    } else {
        mime
    };
    Some((b64.to_owned(), mime))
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

/// A fresh queue stage id (`newStageId`: 16 random bytes as hex).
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
fn start(a: &Action, model: Option<&str>, images: &[String], ctx: &AreaCtx<'_>) -> Next {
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
                // quirk: a holiday theme id is not checked against the app's list here (no list in
                // Rust); the engine checks its shape.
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
            match image_for_action(images, a.image()) {
                Err(e) => Next::Done(fail(e)),
                Ok((data, mime)) => call(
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
            Some(_) if !ok => fail(field(d, "error").unwrap_or_default()),
            Some(_) => {
                let path = field(d, "path").unwrap_or_default().to_owned();
                // ponytail: the Preview area takes no path yet; it opens, and the Ask Lucid tab is ASK-092.
                ctx.open(AreaId::Preview);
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
        state: ImageState,
        all: Vec<ModelOption>,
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

/// The cards and the dropped note under one answer.
#[derive(Debug)]
pub struct Cards {
    list: Vec<Card>,
    dropped: String,
    /// The data URLs of the question these answer, for `edit_image`.
    images: Vec<String>,
}

impl Cards {
    /// The cards of `reply`; `images` are the data URLs attached to its question. `None` when there
    /// is nothing to show.
    pub fn new(reply: &Reply, images: Vec<String>) -> Option<Self> {
        let list: Vec<Card> = reply
            .actions
            .iter()
            .filter_map(Action::from_json)
            .map(|action| Card {
                models: Models::Unasked,
                action,
                state: State::Open,
                copied_at: None,
                dismissed: false,
                saved: None,
                note: None,
            })
            .collect();
        let dropped = dropped_line(reply.actions_dropped);
        (!list.is_empty() || !dropped.is_empty()).then_some(Self {
            list,
            dropped,
            images,
        })
    }

    /// Whether a card is waiting on the engine.
    pub fn is_working(&self) -> bool {
        self.list.iter().any(|c| {
            matches!(c.state, State::Working(..)) || matches!(c.models, Models::Checking(_))
        })
    }

    /// Draws the cards; returns the conversation note of an image edit that just finished
    /// ("I saved the edited image to ...").
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, now: f64) -> Option<String> {
        let pal = ctx.palette();
        let color = |t: &str, f: Color32| pal.color(t).unwrap_or(f);
        let line = color("line", ui.visuals().widgets.noninteractive.bg_stroke.color);
        let green = color("green-txt", Color32::from_rgb(60, 160, 90));
        let red = color("red-txt", ui.visuals().error_fg_color);
        let saved = ui.data(|d| d.get_temp::<String>(Id::unique(IMAGE_MODEL_KEY)));
        let mut note = None;
        for (i, card) in self.list.iter_mut().enumerate() {
            card.saved.clone_from(&saved);
            card.poll(ctx);
            let stroke = match &card.state {
                State::Done(o) if o.ok => green,
                State::Done(_) => red,
                _ => line,
            };
            ui.push_id(i, |ui| {
                Frame::new()
                    .stroke((1.0, stroke))
                    .corner_radius(10.0)
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        card.ui(ui, ctx, &self.images, now);
                    });
            });
            if let Some(n) = card.note.take() {
                note = Some(n);
            }
        }
        self.list.retain(|c| !c.dismissed);
        if !self.dropped.is_empty() {
            ui.label(RichText::new(self.dropped.as_str()).small().weak());
        }
        note
    }
}

impl Card {
    fn poll(&mut self, ctx: &AreaCtx<'_>) {
        let checked = match &self.models {
            Models::Checking(slot) => slot.lock().expect("lock poisoned").take(),
            _ => None,
        };
        if let Some(r) = checked {
            let view = data(r);
            let all = image_state(view.as_ref(), None);
            let all = match all {
                ImageState::Ask(o) => o,
                ImageState::Choice { option, .. } => vec![option],
                ImageState::None { .. } => Vec::new(),
            };
            let state = image_state(view.as_ref(), self.saved.as_deref());
            self.models = Models::Ready {
                chosen: match &state {
                    ImageState::Choice { option, .. } => Some(option.id.clone()),
                    ImageState::Ask(o) => o.first().map(|o| o.id.clone()),
                    ImageState::None { .. } => None,
                },
                picked: matches!(state, ImageState::Ask(_)),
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

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, images: &[String], now: f64) {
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
            egui::Grid::new("details").num_columns(2).show(ui, |ui| {
                for (k, v) in details(a) {
                    ui.label(RichText::new(k).weak());
                    ui.label(v);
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
            ImageState::None { line, settings } => {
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
            ImageState::Choice { option, others } => {
                ui.horizontal(|ui| {
                    tooltip(one_line_label(ui, &format!("Uses {}", option.label)), &option.why);
                    if *others > 0 {
                        let b = ui.add_enabled(!locked, Button::new("Change"));
                        change = tooltip(b, "Pick another connected model for this edit. LUCID remembers your pick.").clicked();
                    }
                });
            }
            ImageState::Ask(options) => {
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
            *state = ImageState::Ask(all.clone());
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
            ctx.open(AreaId::Preview);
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

/// The conversation note after a successful edit.
pub fn saved_note(path: &str) -> String {
    format!(
        "I saved the edited image to `{path}`. It is open in the Preview panel's Ask Lucid tab."
    )
}
