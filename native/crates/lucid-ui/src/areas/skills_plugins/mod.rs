// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `skills_plugins` area: the Skills directory overlay (`#skillsDir` in app.ts), its inspect
//! modal and Skill Studio, and the Plugins drawer (`plugins_flyout.ts`). The original opens them
//! from two places; here they are two tabs of the one overlay this area owns.
//!
//! Ported from `desktop/renderer/skills_dir.ts`, `skills.ts`, `desktop/skills_gov.ts` and the
//! wiring in `desktop/renderer/app.ts` (`openSkills` through `runStudioCodify`). Row ids and the
//! deliberate differences are in `PORTING.md` next to this file. The area shows what the engine
//! decided (trust labels, scan verdicts, refusals); it holds no security policy of its own.

pub mod bundled;
pub mod catalog;
pub mod dir;
pub mod gov;
mod json;
mod left_out;
pub mod market;
pub mod plugins;
pub mod restore;
mod view;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use egui::Ui;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::{Area, AreaCtx, AreaId, EngineCall, EngineError, ShellEvent};
use bundled::{Flavor, installed_skills};
use dir::{Gate, Overrides, SkillDirRow, SkillView, rows_from};
use gov::{SkillRoot, Trust};
use json::{Value, quote};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(SkillsArea::default())
}

/// A reply landed by an engine callback, read on a later frame.
#[derive(Debug)]
enum Msg {
    Skills(Result<Option<Value>, EngineError>),
    BuildInfo(Option<Value>),
    Inspect(String, Option<Value>),
    Rescan(String, Option<Value>),
    Remove(String, Option<Value>),
    Analyze(Option<Value>),
    /// A Codify answer for candidate `index` of analysis `run`. `name` is what was sent, so the
    /// result can be shown after that analysis is gone. `Err` says why there is no answer.
    Draft {
        run: u64,
        index: usize,
        name: String,
        reply: Result<Value, String>,
    },
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// Where the directory list stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Load {
    /// Never loaded: the cold first open shows "Loading skills...".
    #[default]
    Cold,
    /// A load is in flight over a cached list: the "updating..." chip shows.
    Updating,
    /// The last load finished.
    Ready,
    /// The last load failed; the cached list (if any) still shows.
    Failed(String),
}

/// The inspect modal (`#skInspectModal`).
#[derive(Debug, Clone, PartialEq)]
enum Inspect {
    Loading(String),
    Shown(InspectView),
}

/// `SkillInspectView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InspectView {
    pub(crate) ok: bool,
    pub(crate) name: String,
    pub(crate) root: Option<SkillRoot>,
    pub(crate) trust: Option<Trust>,
    pub(crate) body: Option<String>,
    pub(crate) resources: Vec<(String, Vec<String>)>,
    pub(crate) provenance: Option<String>,
    pub(crate) reason: Option<String>,
    pub(crate) scan_again: bool,
}

impl InspectView {
    /// What the card's trust label means.
    fn tip(&self) -> &'static str {
        if self.scan_again {
            gov::SCAN_AGAIN_TIP
        } else {
            gov::trust_tip(self.trust.unwrap_or(Trust::Untrusted))
        }
    }

    fn failed(name: &str, reason: &str) -> Self {
        Self {
            ok: false,
            name: name.to_owned(),
            root: None,
            trust: None,
            body: None,
            resources: Vec::new(),
            provenance: None,
            reason: Some(reason.to_owned()),
            scan_again: false,
        }
    }

    fn from_value(name: &str, v: Option<&Value>) -> Self {
        let Some(v) = v else {
            return Self::failed(name, "unavailable");
        };
        let opt = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Self {
            ok: v.get("ok").and_then(Value::as_bool) == Some(true),
            name: opt("name").unwrap_or_else(|| name.to_owned()),
            root: v
                .get("root")
                .and_then(Value::as_str)
                .and_then(SkillRoot::parse),
            trust: v
                .get("trust")
                .and_then(Value::as_str)
                .and_then(Trust::parse),
            body: opt("body"),
            resources: v
                .get("resources")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|r| {
                    let files = r
                        .get("files")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                    (json::str_or_empty(r, "dir"), files)
                })
                .collect(),
            provenance: opt("provenance").filter(|p| !p.is_empty()),
            reason: opt("reason"),
            scan_again: v.get("scanAgain").and_then(Value::as_bool) == Some(true),
        }
    }
}

/// Skill Studio's time window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Window {
    #[default]
    Today,
    Week,
}

impl Window {
    fn wire(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Week => "week",
        }
    }
}

/// One Skill Studio candidate card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) rationale: Option<String>,
    pub(crate) body: String,
    pub(crate) codified: bool,
    pub(crate) busy: bool,
}

/// What the Studio body shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum StudioBody {
    #[default]
    Intro,
    Analyzing(Window),
    Empty(Option<String>),
    Candidates(String, Vec<Candidate>),
}

/// The Skill Studio modal (`#skStudioModal`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Studio {
    window: Window,
    body: StudioBody,
    /// Which analysis filled `body` (`SkillsArea::studio_runs` when it landed).
    run: u64,
}

/// A pending Remove confirmation (the TS confirm toast with Remove and Cancel actions).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Confirm {
    name: String,
}

/// The Skills directory overlay.
#[derive(Debug, Default)]
pub struct SkillsArea {
    inbox: Inbox,
    discovered: Option<Vec<SkillView>>,
    load: Load,
    rows: Vec<SkillDirRow>,
    overrides: Overrides,
    flavor: Flavor,
    inspect: Option<Inspect>,
    studio: Option<Studio>,
    /// Analyses landed so far, across Studio opens, so a late Codify answer finds only its own card.
    studio_runs: u64,
    confirm: Option<Confirm>,
    last_frame: Option<u64>,
    surface: Surface,
    plugins: plugins::PluginsDrawer,
    /// The overlay reopened on Plugins: the skills list reloads when the user switches to it.
    skills_stale: bool,
    /// A [`ShowSurface`] came since the last frame drawn: the next open shows that surface, any other open
    /// shows the skills.
    asked: bool,
    left_out: left_out::LeftOut,
}

/// Which surface of the overlay shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Surface {
    #[default]
    Skills,
    Plugins,
}

/// The rail's Skills or Plugins button was pressed: the overlay shows that surface.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ShowSurface(pub(crate) Surface);

impl SkillsArea {
    /// Draws the Skills | Plugins switch.
    fn surface_tabs(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            for (s, label) in [(Surface::Skills, "Skills"), (Surface::Plugins, "Plugins")] {
                if ui.selectable_label(self.surface == s, label).clicked() && self.surface != s {
                    self.surface = s;
                    if s == Surface::Plugins {
                        self.plugins.open();
                    } else {
                        self.plugins.close();
                    }
                }
            }
        });
    }

    /// The Plugins drawer, for the shell's other entry points (`plugins.open_tab`).
    pub fn plugins_mut(&mut self) -> &mut plugins::PluginsDrawer {
        self.surface = Surface::Plugins;
        self.asked = true;
        &mut self.plugins
    }

    /// The rows the directory draws now.
    pub fn rows(&self) -> &[SkillDirRow] {
        &self.rows
    }

    fn send(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Result<String, EngineError>) -> Msg + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox.lock().expect("inbox lock poisoned").push(wrap(r));
            }),
        );
    }

    /// `renderSkills`: paint the cached list with the chip (or the cold loading line), then
    /// `GET /api/skills`. It never posts: `POST /api/skills` replaces the engine's whole map of
    /// disabled built-in skills, and this app cannot read that map.
    fn refresh(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(kept) = Overrides::stored(ctx.prefs()) {
            self.overrides = kept;
        }
        self.load = if self.discovered.is_some() {
            Load::Updating
        } else {
            Load::Cold
        };
        self.list(ctx);
    }

    fn list(&self, ctx: &AreaCtx<'_>) {
        self.send(ctx, EngineCall::get("/api/skills"), |r| {
            Msg::Skills(r.map(|b| json::envelope_data(&b)))
        });
    }

    fn recompose(&mut self) {
        self.rows = rows_from(
            self.discovered.as_deref().unwrap_or_default(),
            self.flavor,
            &self.overrides,
        );
    }

    fn on_msg(&mut self, msg: Msg, ctx: &AreaCtx<'_>) {
        match msg {
            Msg::Skills(r) => {
                match r {
                    // `getData` turns any failure into null and the list into `[]`.
                    Ok(data) => {
                        self.discovered =
                            Some(data.as_ref().map(SkillView::list_from).unwrap_or_default());
                        self.load = Load::Ready;
                    }
                    Err(e) => {
                        self.load = Load::Failed(format!("Could not load skills: {e}"));
                    }
                }
                self.recompose();
            }
            Msg::BuildInfo(v) => {
                let creator = v
                    .as_ref()
                    .and_then(|v| v.get("creatorBuild"))
                    .and_then(Value::as_bool)
                    == Some(true);
                let flavor = if creator {
                    Flavor::Creator
                } else {
                    Flavor::Agent
                };
                if flavor != self.flavor {
                    self.flavor = flavor;
                    self.recompose();
                }
            }
            Msg::Inspect(asked, v) => {
                // A reply for a modal that was closed and reopened on another skill is dropped.
                if let Some(Inspect::Loading(name)) = &self.inspect
                    && *name == asked
                {
                    self.inspect = Some(Inspect::Shown(InspectView::from_value(name, v.as_ref())));
                }
            }
            Msg::Rescan(name, v) => {
                if let Some(v) = v {
                    ctx.toast(rescan_toast(&name, &v));
                }
                self.refresh(ctx);
            }
            Msg::Remove(name, v) => {
                let ok = v
                    .as_ref()
                    .and_then(|v| v.get("ok"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if ok {
                    ctx.toast(
                        ToastOpts::new(format!("Removed: {name}"), "The skill folder was deleted.")
                            .timeout(2600.0),
                    );
                } else {
                    let reason = v
                        .as_ref()
                        .and_then(|v| v.get("reason"))
                        .and_then(Value::as_str)
                        .unwrap_or("unavailable")
                        .to_owned();
                    ctx.toast(
                        ToastOpts::new(format!("Could not remove {name}"), reason)
                            .tone(ToastTone::Warn)
                            .timeout(3200.0),
                    );
                }
                self.refresh(ctx);
            }
            Msg::Analyze(v) => {
                if let Some(studio) = &mut self.studio {
                    self.studio_runs += 1;
                    studio.run = self.studio_runs;
                    studio.body = studio_body(v.as_ref());
                }
            }
            Msg::Draft {
                run,
                index,
                name,
                reply,
            } => self.on_draft(run, index, &name, reply, ctx),
        }
    }

    /// The rest of `runStudioCodify`: marks the card that was sent, if its analysis still shows, and
    /// always says how it went.
    fn on_draft(
        &mut self,
        run: u64,
        index: usize,
        name: &str,
        reply: Result<Value, String>,
        ctx: &AreaCtx<'_>,
    ) {
        let ok = reply
            .as_ref()
            .is_ok_and(|v| v.get("ok").and_then(Value::as_bool) == Some(true));
        if let Some(Studio {
            body: StudioBody::Candidates(_, cands),
            run: shown,
            ..
        }) = &mut self.studio
            && *shown == run
            && let Some(c) = cands.get_mut(index)
        {
            c.busy = false;
            c.codified = ok;
        }
        if ok {
            ctx.toast(
                ToastOpts::new(
                    format!("Codified: {name}"),
                    "Scanned clean + saved. It's in your Skills directory (untrusted until you re-scan).",
                )
                .timeout(3400.0),
            );
            self.refresh(ctx);
        } else {
            // Only what the gate blocked is called flagged, and only an answer can say that it did.
            let (title, why) = match reply {
                Ok(v) => {
                    let why = v.get("reason").and_then(Value::as_str);
                    let blocked = v.get("blocked").and_then(Value::as_bool) == Some(true);
                    let unsaid = if blocked {
                        "flagged by the scanner - not saved."
                    } else {
                        "not saved."
                    };
                    (format!("Blocked: {name}"), why.unwrap_or(unsaid).to_owned())
                }
                Err(why) => (format!("Not saved: {name}"), why),
            };
            ctx.toast(
                ToastOpts::new(title, why)
                    .tone(ToastTone::Warn)
                    .timeout(3800.0),
            );
        }
    }

    fn act(&mut self, act: view::Act, ctx: &AreaCtx<'_>) {
        use view::Act;
        match act {
            Act::Toggle(i) => {
                let Some(r) = self.rows.get(i) else { return };
                if r.root == SkillRoot::Builtin {
                    // The engine keeps these switches and only takes the whole map, which no reply
                    // carries. Sending one key would turn every other disabled skill back on.
                    ctx.toast(
                        ToastOpts::new(
                            "Skill setting not changed",
                            "LUCID cannot read which built-in skills are turned off, so changing one here could turn the others back on. Nothing was changed.",
                        )
                        .tone(ToastTone::Warn)
                        .timeout(6000.0),
                    );
                    return;
                }
                let (key, gate) = (r.key.clone(), Gate::from(r.enableable));
                let next = self.overrides.state(&key, gate).flip();
                self.overrides.switch(&key, gate, next);
                // The "/" list reads them there. A store that fails keeps the value for this run.
                drop(self.overrides.keep(ctx.prefs()));
                self.recompose();
                self.list(ctx);
            }
            Act::Inspect(i) => self.open_inspect(i, ctx),
            Act::Rescan(i) => {
                let Some(r) = self.rows.get(i) else { return };
                let name = r.name.clone();
                self.send(ctx, name_call("/api/skills/rescan", &name), move |r| {
                    Msg::Rescan(name, data_of(r))
                });
            }
            Act::AskRemove(i) => {
                if let Some(r) = self.rows.get(i) {
                    self.confirm = Some(Confirm {
                        name: r.name.clone(),
                    });
                }
            }
            Act::Remove => {
                if let Some(Confirm { name }) = self.confirm.take() {
                    self.send(ctx, name_call("/api/skills/remove", &name), move |r| {
                        Msg::Remove(name, data_of(r))
                    });
                }
            }
            Act::CancelRemove => self.confirm = None,
            Act::OpenStudio => {
                if self.studio.is_none() {
                    self.studio = Some(Studio::default());
                }
            }
            Act::CloseInspect => self.inspect = None,
            Act::CloseStudio => self.studio = None,
            Act::Window(w) => {
                if let Some(s) = &mut self.studio {
                    s.window = w;
                }
            }
            Act::Analyze => {
                if let Some(s) = &mut self.studio {
                    let w = s.window;
                    s.body = StudioBody::Analyzing(w);
                    let body = format!("{{\"window\":{}}}", quote(w.wire()));
                    self.send(
                        ctx,
                        EngineCall::post("/api/skill-studio/analyze", body),
                        |r| Msg::Analyze(data_of(r)),
                    );
                }
            }
            Act::Codify(i) => self.codify(i, ctx),
        }
    }

    /// `openSkillInspect`: bundled bodies come from the inline corpus, the rest from the engine.
    fn open_inspect(&mut self, i: usize, ctx: &AreaCtx<'_>) {
        let Some(r) = self.rows.get(i) else { return };
        if self.inspect.is_some() {
            return;
        }
        if r.root == SkillRoot::Bundled {
            let s = installed_skills(self.flavor).find(|s| s.command == r.name);
            self.inspect = Some(Inspect::Shown(s.map_or_else(
                || InspectView::failed(&r.name, "unknown built-in skill"),
                |s| InspectView {
                    ok: true,
                    name: r.name.clone(),
                    root: Some(SkillRoot::Bundled),
                    trust: Some(Trust::Trusted),
                    body: Some(s.system_prompt.to_owned()),
                    resources: Vec::new(),
                    provenance: None,
                    reason: None,
                    scan_again: false,
                },
            )));
        } else {
            let name = r.name.clone();
            self.inspect = Some(Inspect::Loading(name.clone()));
            self.send(ctx, name_call("/api/skills/inspect", &name), move |r| {
                Msg::Inspect(name, data_of(r))
            });
        }
    }

    /// `runStudioCodify`: sends the edited draft through the engine's gate.
    fn codify(&mut self, i: usize, ctx: &AreaCtx<'_>) {
        let Some(Studio {
            body: StudioBody::Candidates(_, cands),
            run,
            ..
        }) = &mut self.studio
        else {
            return;
        };
        let run = *run;
        let Some(c) = cands.get_mut(i) else { return };
        if c.codified || c.busy {
            return;
        }
        c.busy = true;
        let name = c.name.clone();
        let body = format!(
            "{{\"candidate\":{{\"name\":{},\"description\":{},\"body\":{}}}}}",
            quote(&c.name),
            quote(&c.description),
            quote(&c.body)
        );
        self.send(
            ctx,
            EngineCall::post("/api/skill-studio/draft", body),
            move |r| Msg::Draft {
                run,
                index: i,
                name,
                reply: answer_of(r),
            },
        );
    }
}

/// The JSON body `{"name": <name>}`, posted to `path`.
fn name_call(path: &str, name: &str) -> EngineCall {
    EngineCall::post(path, format!("{{\"name\":{}}}", quote(name)))
}

/// The renderer's `post()`: the envelope's `data`, `None` on any failure.
fn data_of(r: Result<String, EngineError>) -> Option<Value> {
    r.ok().and_then(|b| json::envelope_data(&b))
}

/// [`data_of`] with why there is none: the call's error, or what the engine says in place of data.
fn answer_of(r: Result<String, EngineError>) -> Result<Value, String> {
    let body = r.map_err(|e| e.to_string())?;
    json::envelope_data(&body).ok_or_else(|| {
        let said = serde_json::from_str::<Value>(&body).ok();
        said.and_then(|v| v.get("error")?.as_str().map(str::to_owned))
            .unwrap_or_else(|| "the engine's answer could not be read".to_owned())
    })
}

/// The "Re-scanned" toast. A reply without `trust` reads `trust = undefined`.
fn rescan_toast(name: &str, v: &Value) -> ToastOpts {
    let blocked = v.get("blocked").and_then(Value::as_bool) == Some(true);
    let mut desc = format!(
        "trust = {}",
        v.get("trust")
            .and_then(Value::as_str)
            .unwrap_or("undefined")
    );
    if blocked {
        desc.push_str(" · flagged");
    }
    let findings = v.get("findings").and_then(Value::as_f64).unwrap_or(0.0);
    if findings != 0.0 && !findings.is_nan() {
        let _ = write!(desc, " · {findings} finding(s)");
    }
    let t = ToastOpts::new(format!("Re-scanned: {name}"), desc).timeout(3200.0);
    if blocked { t.tone(ToastTone::Warn) } else { t }
}

/// The Studio body after Analyze (`runStudioAnalyze`).
fn studio_body(v: Option<&Value>) -> StudioBody {
    let model = v
        .and_then(|v| v.get("model"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let cands: Vec<Candidate> = v
        .and_then(|v| v.get("candidates"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|c| Candidate {
            name: json::str_or_empty(c, "name"),
            description: json::str_or_empty(c, "description"),
            rationale: c
                .get("rationale")
                .and_then(Value::as_str)
                .filter(|r| !r.is_empty())
                .map(str::to_owned),
            body: json::str_or_empty(c, "body"),
            codified: false,
            busy: false,
        })
        .collect();
    if cands.is_empty() {
        // `res ? (model: X) : ""`: a reply without a model still names it, as `undefined`.
        StudioBody::Empty(v.map(|_| model.unwrap_or_else(|| "undefined".to_owned())))
    } else {
        StudioBody::Candidates(model.unwrap_or_else(|| "undefined".to_owned()), cands)
    }
}

impl Area for SkillsArea {
    fn id(&self) -> AreaId {
        AreaId::SkillsPlugins
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if self.left_out.tick(ctx) {
            self.plugins.close();
            self.surface = Surface::Skills;
            ctx.open(AreaId::SkillsPlugins);
        }
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if matches!(event, ShellEvent::WorkspaceOpened(_)) {
            self.left_out.ask(ctx);
        }
        if let Some(ShowSurface(s)) = event.get() {
            if *s == Surface::Plugins {
                self.plugins.open();
            } else if self.surface == Surface::Plugins {
                self.plugins.close();
                self.skills_stale = true;
            }
            self.surface = *s;
            self.asked = true;
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // A gap in frames means the overlay was closed and is opening again: `openSkills`.
        let frame = ui.ctx().cumulative_frame_nr();
        let opened = self.last_frame.is_none_or(|f| frame > f + 1);
        self.last_frame = Some(frame);
        let asked = std::mem::take(&mut self.asked);
        if opened && !asked && self.surface == Surface::Plugins {
            // An open that names no surface (the composer's "+", Ask Lucid) is an open of Skills.
            self.plugins.close();
            self.surface = Surface::Skills;
        }
        if opened && self.surface == Surface::Plugins {
            // A reopen refreshes the drawer the way every drawer open does.
            self.plugins.close();
            self.plugins.open();
            self.skills_stale = true;
        }
        self.surface_tabs(ui);
        if self.surface == Surface::Plugins {
            self.plugins.ui(ui, ctx);
            if !self.plugins.is_open() {
                self.surface = Surface::Skills;
            }
            return;
        }
        if opened || std::mem::take(&mut self.skills_stale) {
            if self.discovered.is_none() {
                self.send(ctx, EngineCall::get("/api/build-info"), |r| {
                    Msg::BuildInfo(data_of(r))
                });
            }
            self.recompose();
            self.refresh(ctx);
            self.left_out.ask(ctx);
        }
        // A reply can start the next call (save, then list), and a fake or local engine may answer
        // at once: drain until nothing new landed.
        loop {
            let msgs = std::mem::take(&mut *self.inbox.lock().expect("inbox lock poisoned"));
            if msgs.is_empty() {
                break;
            }
            for m in msgs {
                self.on_msg(m, ctx);
            }
        }

        let acts = view::draw(
            ui,
            ctx,
            &mut view::State {
                rows: &self.rows,
                left_out: &self.left_out,
                load: &self.load,
                confirm: self.confirm.as_ref().map(|c| c.name.as_str()),
                inspect: self.inspect.as_ref(),
                studio: self.studio.as_mut(),
            },
        );
        if self.load == Load::Ready {
            self.left_out.reveal = false; // the list has its place now
        }
        for a in acts {
            self.act(a, ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescan_toast_keeps_undefined_trust() {
        let t = rescan_toast(
            "x",
            &serde_json::from_str::<Value>(r#"{"blocked":true,"findings":2}"#).expect("json"),
        );
        assert_eq!(t.title, "Re-scanned: x");
        assert_eq!(t.desc, "trust = undefined · flagged · 2 finding(s)");
        assert_eq!(t.tone, ToastTone::Warn);
        let t = rescan_toast(
            "x",
            &serde_json::from_str::<Value>(r#"{"trust":"trusted","findings":0}"#).expect("json"),
        );
        assert_eq!(t.desc, "trust = trusted");
    }
}
