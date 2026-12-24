// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet grid's New agent form (`toggleSpawnForm`, `paintRepoHint`, `submitSpawn` in
//! `desktop/renderer/fleet_grid.ts`). The header's "+ Agent" toggles it; Spawn POSTs
//! `/api/fleet/spawn` with the body the bridge's `fleetSpawn` sends. Refusals (headroom, clone,
//! worktree) are the engine's words, shown verbatim.

mod git_url;
mod models;
mod repo_picker;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, Id, Key, Rect, Role, Ui, pos2, vec2};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};
use lucid_ui_kit::type_scale::{CAPTION, TypeStyle};
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Map, Value as Json};

use super::super::{AreaCtx, DialogTicket, EngineCall, FileDialog, FileDialogResult};
use super::policy::{Policy, PolicyReads};
use super::skin::{IconBtn, at, check, line, line_in, mini, mini_width, select, text_width};
use crate::areas::providers::picker::cached_config;
use git_url::{Scheme, git_auth_hint, git_cred_ref, parse_git_remote, provider_label};
use lucid_api::workspace::GithubVia;
use models::{ModelOption, fleet_model_options, start_model};
use repo_picker::{Pick, RepoPicker, keep_newest};

/// `.fleet-spawn-card { width: 360px }` in the free layout; the others give it the whole row.
const CARD_W: f32 = 360.0;
/// `.fleet-spawn-lbl` and `.fleet-spawn-opt`.
const LABEL: TypeStyle = TypeStyle::new(10.0).weight(700.0).spacing(0.4).upper();
const OPTIONAL: TypeStyle = TypeStyle::new(10.0).spacing(0.0);
/// `.fleet-spawn-note`, `.fleet-spawn-save span`.
const NOTE: TypeStyle = CAPTION.line(1.45);
const CHECK: TypeStyle = CAPTION.line(1.4);
/// `.fleet-spawn { gap }`.
const GAP: f32 = 5.0;
/// The browser's own width of a text field.
const URL_W: f32 = 194.0;
/// P-FLEET.L16: after this long the button says it is still spawning and the `OneDrive` note shows.
const SLOW_S: f64 = 20.0;
const ADD_TIP: &str = "New agent|Start another headless LUCID engine on a folder or a repo URL.";
const BAD_URL_NOTE: &str = "Not a repo URL. Paste an https:// link, or a git@host:org/repo remote.";
const BAD_URL_ERR: &str =
    "That is not a repo URL. Paste an https:// link, or a git@host:org/repo remote.";
const NO_FOLDER_ERR: &str = "Pick the folder the agent works in, or paste a repo URL to clone.";
const SLOW_NOTE: &str = "Taking longer than usual. If this folder lives under OneDrive, open it in Explorer once (cloud placeholders can stall the engine while they hydrate); the engine window may name the holdup.";
const REFUSED: &str = "The engine refused the agent.";
/// Shown when `/api/vault/list` says the engine vault cannot store a token (`vaultAvailable()`).
const NO_VAULT: &str = "This build cannot store tokens - it will be used for this clone only";

/// A spawn asked for: the vault put to send first (Remember ticked), then the spawn body.
#[derive(Default)]
struct Pending {
    put: Option<String>,
    spawn: String,
    cloning: bool,
}
const WT_TEXT: &str = "Own worktree: this agent gets a new branch and its own copy of the repo, so it runs beside other agents here. I accept that merging it back can conflict.";
const WT_TIP: &str = "The worktree is created next to the repo, starts at its last commit (uncommitted edits in this folder are not copied), and is kept when the agent closes.";
const BROWSE_TIP: &str =
    "Open the OS folder dialog - browse anywhere on this machine, or create a new folder";

/// The OS folder dialog behind Browse.
#[derive(Debug, Default, Clone, Copy)]
enum Browse {
    #[default]
    Closed,
    /// Pressed; asked for at the next pump.
    Wanted,
    Open(DialogTicket),
}

/// The model list read on open.
#[derive(Debug, Default, Clone, PartialEq)]
enum Models {
    /// `GET /api/config` or the settings that filter it not answered yet.
    #[default]
    Loading,
    /// Offered models (labelled), all allowed.
    Ready(Vec<ModelOption>),
    /// The list did not load and lockdown is off; the engine picks its default.
    Failed,
    /// The lockdown setting could not be read: nothing is offered or sent.
    NoPolicy,
    /// No model is allowed: nothing is offered or sent.
    NoneAllowed,
}

/// The engine vault, read on open.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Vault {
    /// `/api/vault/list` not answered yet.
    #[default]
    Loading,
    /// The vault cannot store a token.
    Off,
    /// The vault can store one; whether Remember is ticked.
    On(bool),
}

const NO_POLICY: &str = "The lockdown setting could not be read. LUCID will try again.";
const NONE_ALLOWED: &str = "No allowed model. Check your providers and CUI lockdown.";
const LOADING: &str = "Loading the model list";
const VAULT_LOADING: &str = "Checking whether this machine can store the token\u{2026}";

/// A focus move asked for the next frame (focus moves into the form and returns on close).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    /// The Folder field.
    Cwd,
    /// The header's "+ Agent".
    Add,
    /// The same, unless the user has gone on to work elsewhere: only from this widget of the form.
    AddFrom(Option<Id>),
}

/// How long an open form waits before it asks again for a model list that was empty.
const MODELS_AGAIN_S: f64 = 1.5;
/// How often it asks at most.
const MODELS_TRIES: u32 = 10;

/// Every model of `/api/config` and the master's model; `Err` when the read failed.
type Catalog = Result<(Vec<ModelOption>, String), ()>;

/// Replies written from engine callbacks.
#[derive(Default)]
struct Inbox {
    /// `/api/workspace`, by request number.
    workspace: Option<(u64, String)>,
    config: Option<Catalog>,
    /// `fleetSpawn`'s answer: `Ok(())` or the refusal text.
    spawned: Option<Result<(), String>>,
    /// `/api/vault/list` answered: whether the engine vault can store a token.
    vault: Option<bool>,
    /// The vault put answered: "" when stored, else the warning to lead a refusal with.
    saved: Option<String>,
}

impl fmt::Debug for Inbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inbox").finish_non_exhaustive()
    }
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The form's state, kept on the fleet between frames. Its `Debug` never prints the token.
#[derive(Default)]
pub(crate) struct SpawnForm {
    open: bool,
    /// Ask `/api/workspace` and `/api/config` on the next pump.
    load: bool,
    cwd: String,
    repo: String,
    pat: String,
    /// The https host `pat` was typed for; it is dropped when the URL names another.
    pat_host: String,
    /// Forms closed and reopened while their spawn was on its way; they still finish it.
    unfinished: Vec<SpawnForm>,
    /// `/api/workspace` reads wanted, sent, and the newest one applied.
    ws_wanted: u64,
    ws_asked: u64,
    ws_seen: u64,
    browse: Browse,
    /// "Find repos".
    picker: RepoPicker,
    /// The workspace folder: a GitHub pick clones into it.
    workspace: String,
    /// The last GitHub pick; its sign-in note shows while the URL and folder are unchanged.
    gh_pick: Option<GhPick>,
    /// The picked repo's name, the Name placeholder.
    picked_name: String,
    worktree: bool,
    name: String,
    model: String,
    models: Models,
    /// The unfiltered list, once `/api/config` answered.
    catalog: Option<Catalog>,
    /// When the list was last asked for, and how often: an engine that just started has none yet.
    models_asked: (f64, u32),
    /// The [`PolicyReads::changes`] that `models` was filtered with.
    policy_seen: u64,
    /// `rememberedSpokeModel()`; held for this run only.
    remembered: String,
    err: Option<String>,
    /// Spawn in flight: started at (input time) and whether it clones.
    busy: Option<(f64, bool)>,
    /// The JSON body to POST on the next pump, and whether it clones.
    pending: Option<Pending>,
    /// The engine vault and the Remember tick.
    vault: Vault,
    /// `warn` in `submitSpawn`: a token that was not saved, said before the refusal.
    warn: String,
    /// Where focus moves on the next frame.
    focus: Option<Focus>,
    /// The widget of the form that had the focus when it was last drawn.
    focused: Option<Id>,
    inbox: Arc<Mutex<Inbox>>,
}

/// What a GitHub pick put in the form.
struct GhPick {
    url: String,
    /// The folder it filled in: Main's, as last read.
    cwd: String,
    slug: String,
    via: GithubVia,
}

impl GhPick {
    fn note(&self) -> String {
        let parent = match self.cwd.trim() {
            "" => "the shared LUCID workspaces folder",
            s => s,
        };
        let how = if self.via == GithubVia::Token {
            "your saved GitHub token"
        } else {
            "your GitHub CLI sign-in"
        };
        format!(
            "GitHub: {} - clones into {parent}, reusing it if already there. Uses {how}; no token needed here.",
            self.slug
        )
    }
}

impl fmt::Debug for SpawnForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnForm")
            .field("open", &self.open)
            .field("cwd", &self.cwd)
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

const ADD_ICON: (&str, f32) = ("plus", 12.0);

/// How wide the header's "+ Agent" button is.
pub(super) fn add_width(ui: &Ui) -> f32 {
    mini_width(ui, "Agent", ADD_ICON, ButtonKind::Default)
}

impl SpawnForm {
    /// The header's "+ Agent" button (`data-fleet-add`): toggles the form.
    pub(crate) fn add_button(&mut self, ui: &mut Ui) {
        let resp = mini(ui, "Agent", ADD_ICON, ButtonKind::Default, "+ Agent");
        let back = match self.focus {
            Some(Focus::Add) => true,
            Some(Focus::AddFrom(id)) => ui.memory(egui::Memory::focused) == id,
            _ => false,
        };
        if self.focus != Some(Focus::Cwd) {
            self.focus = None;
        }
        if back {
            resp.request_focus();
        }
        if tooltip(resp, ADD_TIP).clicked() {
            self.toggle();
        }
    }

    /// True while the form shows.
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    fn toggle(&mut self) {
        if self.open {
            self.close();
            return;
        }
        let mut unfinished = std::mem::take(&mut self.unfinished);
        if self.pending.is_some() || self.busy.is_some() {
            unfinished.push(std::mem::take(self));
        }
        *self = Self {
            open: true,
            unfinished,
            load: true,
            focus: Some(Focus::Cwd),
            remembered: std::mem::take(&mut self.remembered),
            inbox: Arc::default(),
            ..Self::default()
        };
    }

    fn close(&mut self) {
        self.open = false;
        self.pat.clear();
        self.focus = Some(Focus::Add);
    }

    /// True until the first pump after the form opened, which reads its lists.
    pub(crate) fn opening(&self) -> bool {
        self.load
    }

    /// `modelOptions` and `spawnModelDefault`: filters the catalog by what `policy` allows. A
    /// picked model stays picked while it is still offered.
    fn offer(&mut self, policy: &Policy) {
        let rules = match policy {
            Policy::Loading => {
                self.models = Models::Loading;
                return;
            }
            Policy::Failed => {
                self.models = Models::NoPolicy;
                return;
            }
            Policy::Known(rules) => rules,
        };
        self.models = match &self.catalog {
            None => Models::Loading,
            Some(Err(())) if rules.lockdown.is_some() => Models::NoneAllowed,
            Some(Err(())) => Models::Failed,
            Some(Ok((opts, master))) => {
                let mut all: Vec<ModelOption> = opts
                    .iter()
                    .filter(|o| rules.allows(&o.value))
                    .cloned()
                    .collect();
                let pick = if all.iter().any(|o| o.value == self.model) {
                    Some(std::mem::take(&mut self.model))
                } else {
                    start_model(rules, &all, &self.remembered, master)
                };
                if let Some(pick) = pick {
                    if !pick.is_empty() && !all.iter().any(|o| o.value == pick) {
                        all.insert(
                            0,
                            ModelOption {
                                value: pick.clone(),
                                label: pick.clone(),
                            },
                        );
                    }
                    self.model = pick;
                    Models::Ready(fleet_model_options(&all))
                } else {
                    Models::NoneAllowed
                }
            }
        };
    }

    /// Sends what the form asked for and lands replies. True once a spawn succeeded, so the
    /// grid refreshes at once (`await refresh()`).
    pub(crate) fn pump(&mut self, now: f64, ctx: &AreaCtx<'_>, policy: &PolicyReads) -> bool {
        self.load_lists(now, ctx);
        self.picker.pump(ctx);
        self.pump_browse(ctx);
        if self.ws_asked < self.ws_wanted {
            self.read_workspace(ctx);
        }
        // `submitSpawn` runs to its end after its form is gone: the clone is still asked for,
        // and a success still refreshes the grid and remembers the model.
        let mut spawned = false;
        let remembered = &mut self.remembered;
        self.unfinished.retain_mut(|old| {
            if old.pump(now, ctx, policy) {
                spawned = true;
                remembered.clone_from(&old.remembered);
            }
            old.pending.is_some() || old.busy.is_some()
        });
        if self.busy.is_none()
            && let Some(p) = self.pending.as_mut()
        {
            self.busy = Some((now, p.cloning));
            // The token is vaulted BEFORE the clone, under its host's ref; failing to store it is a
            // warning, not a stop.
            if let Some(put) = p.put.take() {
                let inbox = Arc::clone(&self.inbox);
                ctx.engine().call(
                    EngineCall::post("/api/vault/put", put),
                    Box::new(move |r| {
                        let warn = match r.map(|b| parse_put(&b)) {
                            Ok(Ok(())) => String::new(),
                            Ok(Err(e)) => e,
                            Err(e) => e.to_string(),
                        };
                        lock(&inbox).saved = Some(warn);
                    }),
                );
            } else {
                self.send_spawn(ctx);
            }
        }
        let saved = lock(&self.inbox).saved.take();
        if let Some(why) = saved {
            if !why.is_empty() {
                self.warn = format!("Token not saved ({why}) - used for this clone only.");
            }
            self.send_spawn(ctx);
        }
        // Until omp is ready the engine lists no model: that says nothing about the known ones.
        let config = lock(&self.inbox)
            .config
            .take()
            .filter(|c| self.catalog.is_none() || !matches!(c, Ok((o, _)) if o.is_empty()));
        if config.is_some() || self.policy_seen != policy.changes() {
            self.catalog = config.or(self.catalog.take());
            self.policy_seen = policy.changes();
            self.offer(policy.state());
        }
        let mut i = lock(&self.inbox);
        if let Some(on) = i.vault.take() {
            // Ticked by default only while no token is typed: an answer that lands after the
            // user typed one never turns storage on by itself.
            self.vault = if on {
                Vault::On(self.pat.is_empty())
            } else {
                Vault::Off
            };
        }
        if let Some((seq, cur)) = i.workspace.take()
            && seq > self.ws_seen
        {
            self.ws_seen = seq;
            // A folder the user did not type follows the answer, and so does a pick's.
            match &mut self.gh_pick {
                Some(pick) if pick.cwd == self.cwd => {
                    pick.cwd.clone_from(&cur);
                    self.cwd.clone_from(&cur);
                }
                _ if self.cwd.is_empty() => self.cwd.clone_from(&cur),
                _ => {}
            }
            self.workspace = cur;
        }
        let Some(out) = i.spawned.take() else {
            return spawned;
        };
        drop(i);
        self.busy = None;
        // Never leave the plaintext in the form, success or failure.
        self.pat.clear();
        match out {
            Ok(()) => {
                self.remembered.clone_from(&self.model);
                self.close();
                // The answer can take a minute; by then the user may be writing to the new agent.
                self.focus = Some(Focus::AddFrom(self.focused));
                true
            }
            // PORT-QUIRK: the token-save warning is shown as in `submitSpawn`.
            Err(reason) => {
                let warn = std::mem::take(&mut self.warn);
                self.err = Some(if warn.is_empty() {
                    reason
                } else {
                    format!("{warn} {reason}")
                });
                spawned
            }
        }
    }

    /// `browseSpawnFolder`: a cancel leaves what is typed alone.
    fn pump_browse(&mut self, ctx: &AreaCtx<'_>) {
        match self.browse {
            Browse::Closed => {}
            Browse::Wanted => {
                self.browse = Browse::Open(ctx.file_dialog(FileDialog::PickFolder {
                    title: "Choose or create the folder this agent works in".to_owned(),
                    default_path: None,
                    button_label: "Use this folder".to_owned(),
                }));
            }
            Browse::Open(t) => match ctx.dialog_result(t) {
                None => {}
                Some(FileDialogResult::Picked(path)) => {
                    self.browse = Browse::Closed;
                    self.cwd = path.to_string_lossy().into_owned();
                }
                Some(FileDialogResult::Failed(why)) => {
                    self.browse = Browse::Closed;
                    self.err = Some(format!("The folder dialog did not open: {why}"));
                }
                Some(FileDialogResult::Cancelled) => self.browse = Browse::Closed,
            },
        }
    }

    /// A token belongs to the host it was typed for: without that https host, it is dropped.
    fn keep_token(&mut self, remote: Option<&git_url::Remote>) {
        let same = remote.is_some_and(|rm| rm.scheme == Scheme::Https && rm.host == self.pat_host);
        if !same {
            self.pat.clear();
        }
    }

    /// The https token field and its Remember checkbox; returns the field.
    fn token_row(&mut self, ui: &mut Ui, host: &str) -> egui::Response {
        let l = look(ui.ctx());
        let r = ui.add(
            TextInput::new(
                &mut self.pat,
                "Personal access token for this repository host",
            )
            .part(&l.spawn_input)
            .hint("Personal access token (private repos)")
            .secret(),
        );
        if r.changed() {
            host.clone_into(&mut self.pat_host);
        }
        let text = match self.vault {
            Vault::Loading => VAULT_LOADING.to_owned(),
            Vault::Off => NO_VAULT.to_owned(),
            Vault::On(_) => format!("Remember this token for {host}, encrypted by this machine"),
        };
        let mut on = matches!(self.vault, Vault::On(true));
        let enabled = matches!(self.vault, Vault::On(_));
        ui.add_space(GAP);
        ui.add_enabled_ui(enabled, |ui| {
            let ink = if enabled { l.txt_3 } else { l.txt_4 };
            check(ui, &mut on, "Remember this token", &text, (CHECK, ink))
        });
        ui.add_space(GAP);
        if enabled {
            self.vault = Vault::On(on);
        }
        r
    }

    /// Reads what a newly opened form shows, and the model list again while it is empty.
    fn load_lists(&mut self, now: f64, ctx: &AreaCtx<'_>) {
        if std::mem::take(&mut self.load) {
            self.models_asked = (now, 1);
            self.send_loads(ctx);
        } else if self.wants_models() && now - self.models_asked.0 >= MODELS_AGAIN_S {
            self.models_asked = (now, self.models_asked.1 + 1);
            self.ask_models(ctx);
        }
    }

    /// The open form got a list without models, and may still get another.
    fn wants_models(&self) -> bool {
        self.open
            && self.models_asked.1 < MODELS_TRIES
            && match &self.catalog {
                None => false,
                Some(Ok((models, _))) => models.is_empty(),
                Some(Err(())) => true,
            }
    }

    fn ask_models(&self, ctx: &AreaCtx<'_>) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/config"),
            Box::new(move |r| {
                lock(&inbox).config = Some(r.ok().and_then(|b| parse_models(&b)).ok_or(()));
            }),
        );
    }

    /// Reads the folder, the model list and the vault state for a newly opened form.
    fn send_loads(&mut self, ctx: &AreaCtx<'_>) {
        self.picker.load(ctx);
        self.ws_wanted += 1;
        // `deps.getModelOptions`: the form offers what the window already knows. The engine answers this
        // read only once omp runs, several seconds after a cold start.
        self.catalog = cached_config(ctx).map(|c| {
            let options = c.options.into_iter().map(|o| ModelOption {
                value: o.value,
                label: o.name,
            });
            Ok((options.collect(), c.current))
        });
        self.ask_models(ctx);
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/vault/list"),
            Box::new(move |r| {
                let state = r.ok().and_then(|b| {
                    let d = data(&b)?;
                    d.get("status")?.get("state")?.as_str().map(str::to_owned)
                });
                lock(&inbox).vault = Some(state.as_deref() == Some("ok"));
            }),
        );
    }

    /// Reads Main's folder. A failed read changes nothing.
    fn read_workspace(&mut self, ctx: &AreaCtx<'_>) {
        self.ws_asked = self.ws_wanted;
        let (inbox, seq) = (Arc::clone(&self.inbox), self.ws_asked);
        ctx.engine().call(
            EngineCall::get("/api/workspace"),
            Box::new(move |r| {
                let cur = r.ok().and_then(|b| {
                    data(&b)?
                        .get("current")
                        .and_then(Json::as_str)
                        .map(str::to_owned)
                });
                if let Some(cur) = cur {
                    keep_newest(&mut lock(&inbox).workspace, seq, cur);
                }
            }),
        );
    }

    /// POSTs the pending spawn body.
    fn send_spawn(&mut self, ctx: &AreaCtx<'_>) {
        let Some(p) = self.pending.take() else { return };
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::post("/api/fleet/spawn", p.spawn),
            Box::new(move |r| {
                let out = match r {
                    Ok(b) => parse_spawn(&b),
                    Err(e) => Err(e.to_string()),
                };
                lock(&inbox).spawned = Some(out);
            }),
        );
    }

    /// Draws the card at the top of the grid when open, over the whole row unless `free` (the free layout).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "which of two widths the layout gives it"
    )]
    pub(crate) fn card(&mut self, ui: &mut Ui, lanes: usize, free: bool) {
        if !self.open {
            return;
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.close();
            return;
        }
        let now = ui.input(|i| i.time);
        if self.busy.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        let l = look(ui.ctx());
        let room = ui.available_width();
        let w = if free { CARD_W.min(room) } else { room };
        let slot = ui.painter().add(egui::Shape::Noop);
        let out = egui::Frame::new().inner_margin(1).show(ui, |ui| {
            ui.set_width(w - 2.0);
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            self.head(ui);
            if self.open {
                let pad = egui::Margin::symmetric(9, 8);
                egui::Frame::new().inner_margin(pad).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.fields(ui, lanes, now);
                });
            }
        });
        lucid_ui_kit::parts::set_face(ui, slot, out.response.rect, &l.lane.rest);
        let ctx = ui.ctx();
        self.focused = ctx.memory(egui::Memory::focused).filter(|id| {
            // Not `read_response`: that takes the focus from a field the pointer was not pressed on.
            let at = ctx.viewport(|v| v.this_pass.widgets.get(*id).map(|w| w.rect));
            at.is_some_and(|r| out.response.rect.contains_rect(r))
        });
    }

    /// The form's head: a card's, with its title and Close.
    fn head(&mut self, ui: &mut Ui) {
        let l = look(ui.ctx());
        let part = &l.lane_head;
        let pad = part.margin();
        let size = vec2(ui.available_width(), 26.0 + pad.sum().y + 1.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        super::skin::head_ground(ui, rect, part);
        let row = rect.with_max_y(rect.bottom() - 1.0) - pad;
        let dot = pos2(row.left() + 4.5, row.center().y);
        ui.painter().circle_filled(dot, 4.5, l.txt_4);
        let close = Rect::from_min_size(pos2(row.right() - 26.0, row.top()), vec2(26.0, 26.0));
        let words = Rect::from_min_max(pos2(row.left() + 16.0, row.top()), close.left_bottom());
        line_in(ui, words, l.lane_name.text, "New agent", l.txt);
        let btn = IconBtn {
            part: &l.lane_button,
            icon: ("close", 12.0),
            name: "Close the new-agent form",
            tip: "Close the new-agent form",
            ink: None,
        };
        if at(ui, close, "close", |ui| btn.show(ui)).clicked() {
            self.close();
        }
    }

    /// `onPick`: a local folder fills Folder; a GitHub repo fills the URL and clones into the
    /// workspace with the sign-in that listed it.
    fn take_pick(&mut self, pick: Pick) {
        match pick {
            Pick::Local { path, name } => {
                self.cwd = path;
                self.repo.clear();
                self.gh_pick = None;
                self.pat.clear();
                self.picked_name = name;
            }
            Pick::Github {
                clone_url,
                slug,
                name,
                via,
            } => {
                self.cwd.clone_from(&self.workspace);
                // Main may have moved since the form opened.
                self.ws_wanted += 1;
                self.pat.clear();
                self.repo.clone_from(&clone_url);
                self.gh_pick = Some(GhPick {
                    url: clone_url,
                    cwd: self.cwd.clone(),
                    slug,
                    via,
                });
                self.picked_name = name;
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one form drawn top to bottom, each field short"
    )]
    fn fields(&mut self, ui: &mut Ui, lanes: usize, now: f64) {
        let l = look(ui.ctx());
        let remote = parse_git_remote(&self.repo);
        let mut enter = false;
        let mut submit_on = |r: &egui::Response, ui: &Ui| {
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        };
        let folder = if remote.is_some() {
            "Clone into"
        } else {
            "Folder"
        };
        line(ui, LABEL, folder, l.txt_4, "");
        ui.add_space(GAP);
        let browse = Button::new("Browse").icon("folder");
        let r = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let w = ui.available_width() - browse.measure(ui) - 6.0;
                let r = ui.add(
                    TextInput::new(&mut self.cwd, "The folder this agent works in")
                        .part(&l.spawn_input)
                        .mono()
                        .width(w),
                );
                let idle = matches!(self.browse, Browse::Closed);
                if tooltip(ui.add_enabled(idle, browse), BROWSE_TIP).clicked() {
                    self.browse = Browse::Wanted;
                }
                r
            })
            .inner;
        if self.focus == Some(Focus::Cwd) {
            self.focus = None;
            r.request_focus();
        }
        submit_on(&r, ui);
        if !self.cwd.is_empty() {
            r.on_hover_text(&self.cwd);
        }
        ui.add_space(GAP);
        if let Some(pick) = self.picker.ui(ui, &self.cwd) {
            self.take_pick(pick);
            // The fields changed under this frame's `remote`.
            ui.ctx().request_repaint();
        }
        ui.add_space(GAP);
        self.keep_token(remote.as_ref());
        let signed_in = self
            .gh_pick
            .as_ref()
            .filter(|pick| pick.url == self.repo && pick.cwd == self.cwd)
            .map(GhPick::note);
        let gh = signed_in.is_some();
        let hint = match signed_in {
            Some(note) => Some((note, l.txt_3)),
            None if self.repo.trim().is_empty() => None,
            None => Some(repo_hint(l, remote.as_ref(), &self.cwd)),
        };
        if let Some((text, ink)) = hint {
            // `.fleet-spawn-note`: a wrapping block, so the credential hint at its end is read in full.
            NOTE.label(ui, &text, ink);
            ui.add_space(GAP);
        }
        if let Some(r) = self.clone_url(ui) {
            submit_on(&r, ui);
        }
        ui.add_space(GAP);
        // An ssh remote hides the token row: it authenticates with keys. So does a repo picked
        // from the GitHub list, which clones with the sign-in that listed it.
        if !gh && remote.as_ref().is_some_and(|rm| rm.scheme == Scheme::Https) {
            let r = self.token_row(ui, remote.as_ref().map_or("", |rm| rm.host.as_str()));
            submit_on(&r, ui);
        }
        let wt = check(
            ui,
            &mut self.worktree,
            "Own worktree",
            WT_TEXT,
            (CHECK, l.txt_3),
        );
        tooltip(wt, WT_TIP);
        ui.add_space(GAP);
        optional(ui, "Name");
        ui.add_space(GAP);
        let blank = format!("agent-{}", lanes + 1);
        let hint = if self.picked_name.is_empty() {
            &blank
        } else {
            &self.picked_name
        };
        let r = ui.add(
            TextInput::new(&mut self.name, "A name for this agent")
                .part(&l.spawn_input)
                .hint(hint),
        );
        submit_on(&r, ui);
        ui.add_space(GAP);
        line(ui, LABEL, "Model", l.txt_4, "");
        ui.add_space(GAP);
        self.model_combo(ui);
        ui.add_space(GAP + 1.0);
        let slow = self.busy.is_some_and(|(at, _)| now - at >= SLOW_S);
        let err = if slow {
            Some(SLOW_NOTE)
        } else {
            self.err.as_deref()
        };
        if let Some(e) = err {
            let part = &l.spawn_error;
            lucid_ui_kit::parts::surface(ui, part, &part.rest, |ui| {
                ui.set_width(ui.available_width());
                part.text.label(ui, e, l.red);
            });
            ui.add_space(GAP);
        }
        let go = match self.busy {
            None => "Spawn",
            Some(_) if slow => "Still spawning\u{2026}",
            Some((_, true)) => "Cloning\u{2026}",
            Some((_, false)) => "Spawning\u{2026}",
        };
        // Spawn waits for the model list, the lockdown setting and the vault state, so what is
        // sent is what is shown, and it stays off while no model may be sent.
        let blocked = match self.models {
            Models::Loading => Some(LOADING),
            Models::NoPolicy => Some(NO_POLICY),
            Models::NoneAllowed => Some(NONE_ALLOWED),
            Models::Ready(_) | Models::Failed => (self.vault == Vault::Loading).then_some(LOADING),
        };
        let ready = self.busy.is_none() && blocked.is_none();
        let icon = if matches!(self.busy, Some((_, true))) && !slow {
            "git"
        } else {
            "bolt"
        };
        let button = Button::new(go).icon(icon).kind(ButtonKind::Ok);
        let clicked = ui
            .horizontal(|ui| {
                ui.add_space((ui.available_width() - button.measure(ui)).max(0.0));
                ui.add_enabled(ready, button)
                    .on_disabled_hover_text(blocked.unwrap_or_default())
                    .clicked()
            })
            .inner;
        if (clicked || enter) && ready {
            self.submit();
        }
    }

    /// `.fleet-spawn-more`: "Clone from a URL" folds out the repository's address; returns that field.
    fn clone_url(&mut self, ui: &mut Ui) -> Option<egui::Response> {
        let l = look(ui.ctx());
        let part = &l.spawn_more;
        let id = Id::unique("fleet-spawn-more");
        let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        lucid_ui_kit::parts::surface(ui, part, &part.rest, |ui| {
            ui.set_width(ui.available_width());
            // `summary { padding: 2px 0 }`: 11 px beside the browser's triangle.
            let size = vec2(ui.available_width(), CAPTION.line_px() + 4.0);
            let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
            let text = "Clone from a URL";
            r.widget_info(|| egui::WidgetInfo::labeled(Role::DisclosureTriangle, true, text));
            ui.ctx()
                .accesskit_node_builder(r.id, |n| n.set_expanded(open));
            let mark = pos2(rect.left() + 4.0, rect.center().y);
            let points = if open {
                [vec2(-3.6, -2.4), vec2(3.6, -2.4), vec2(0.0, 3.2)]
            } else {
                [vec2(-2.4, -3.6), vec2(3.2, 0.0), vec2(-2.4, 3.6)]
            };
            let ink = if r.has_focus() { l.txt } else { l.txt_3 };
            let shape = egui::Shape::convex_polygon(
                points.iter().map(|v| mark + *v).collect(),
                ink,
                egui::Stroke::NONE,
            );
            ui.painter().add(shape);
            let label_g = CAPTION.one_line(ui.ctx(), text, ink, rect.width() - 12.0);
            let at = pos2(rect.left() + 11.6, rect.center().y - label_g.size().y / 2.0);
            ui.painter().galley(at, label_g, ink);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open = !open;
                ui.data_mut(|d| d.insert_temp(id, open));
            }
            if !open {
                return None;
            }
            // The summary's margin and the gap of the fold.
            ui.add_space(4.0 + GAP);
            ui.horizontal(|ui| {
                let words =
                    text_width(ui, LABEL, "Repo URL ") + text_width(ui, OPTIONAL, "optional");
                optional_in(ui, "Repo URL", vec2(words + 1.0, l.spawn_input.height()));
                ui.add_space(4.0);
                let w = URL_W.min(ui.available_width());
                Some(
                    ui.add(
                        TextInput::new(
                            &mut self.repo,
                            "A GitHub, GitLab or Azure DevOps repository URL to clone",
                        )
                        .part(&l.spawn_input)
                        .hint("https://github.com/org/repo.git or git@github.com:org/repo.git")
                        .width(w),
                    ),
                )
            })
            .inner
        })
        .inner
    }

    /// The Model select: the offered list once `/api/config` answered.
    fn model_combo(&mut self, ui: &mut Ui) {
        let l = look(ui.ctx());
        if self.wants_models() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(MODELS_AGAIN_S));
        }
        let shown = match &self.models {
            Models::Loading => "Loading models...".to_owned(),
            Models::Failed => "Engine default (the model list did not load)".to_owned(),
            Models::NoPolicy | Models::NoneAllowed => "No model offered".to_owned(),
            Models::Ready(o) => o
                .iter()
                .find(|m| m.value == self.model)
                .map_or_else(|| "Engine default".to_owned(), |m| m.label.clone()),
        };
        let size = (ui.available_width(), 28.0);
        let combo = select(
            ui,
            "fleet-spawn-model",
            &l.spawn_input,
            size,
            &shown,
            |ui| {
                if let Models::Ready(opts) = &self.models {
                    for o in opts {
                        ui.selectable_value(&mut self.model, o.value.clone(), &o.label);
                    }
                }
            },
        );
        combo.response.widget_info(|| {
            egui::WidgetInfo::labeled(Role::ComboBox, true, "The model this agent runs")
        });
        let why = match self.models {
            Models::NoPolicy => NO_POLICY,
            Models::NoneAllowed => NONE_ALLOWED,
            Models::Loading | Models::Ready(_) | Models::Failed => return,
        };
        ui.add_space(GAP);
        line(ui, NOTE, why, l.amber, why);
    }

    /// `submitSpawn`'s checks and body.
    fn submit(&mut self) {
        // Parsed here, from the text as it is now: a URL pasted in the same frame as Enter is
        // the one both the clone and the vault entry use.
        let parsed = parse_git_remote(&self.repo);
        let remote = parsed.as_ref();
        self.keep_token(remote);
        let cwd = self.cwd.trim();
        let repo = self.repo.trim();
        if !repo.is_empty() && remote.is_none() {
            self.err = Some(BAD_URL_ERR.to_owned());
            return;
        }
        if repo.is_empty() && cwd.is_empty() {
            self.err = Some(NO_FOLDER_ERR.to_owned());
            return;
        }
        self.err = None;
        let mut b = Map::new();
        b.insert("cwd".into(), cwd.into());
        if !self.model.is_empty() {
            b.insert("model".into(), self.model.clone().into());
        }
        let name = self.name.trim();
        if !name.is_empty() {
            b.insert("name".into(), name.into());
        }
        if remote.is_some() {
            b.insert("repoUrl".into(), repo.into());
            if !self.pat.is_empty() {
                b.insert("pat".into(), self.pat.clone().into());
            }
        }
        if self.worktree {
            b.insert("worktree".into(), true.into());
        }
        self.warn.clear();
        let save = remote
            .filter(|rm| rm.scheme == Scheme::Https && !self.pat.is_empty())
            .filter(|_| self.vault == Vault::On(true));
        let mut put = None;
        if let Some(rm) = save {
            // `saveGitToken`: always under the HOST it was typed for (`gitCredRef`).
            let r = git_cred_ref(&rm.host);
            if r.is_empty() {
                self.warn = format!(
                    "Token not saved (unusable host \"{}\") - used for this clone only.",
                    rm.host
                );
            } else {
                let label = format!("{} token ({})", provider_label(rm.provider), rm.host);
                let body = serde_json::json!({
                    "ref": r, "kind": "apikey", "value": self.pat, "label": label,
                });
                put = Some(body.to_string());
            }
        }
        self.pending = Some(Pending {
            put,
            spawn: Json::Object(b).to_string(),
            cloning: remote.is_some(),
        });
    }
}

/// `.fleet-spawn-lbl` with its quieter "optional".
fn optional(ui: &mut Ui, text: &str) {
    optional_in(ui, text, vec2(ui.available_width(), LABEL.line_px()));
}

fn optional_in(ui: &mut Ui, text: &str, size: egui::Vec2) {
    let l = look(ui.ctx());
    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(Role::Label, true, format!("{text} (optional)")));
    let mut job = LABEL.job(ui.ctx(), &format!("{text} "), l.txt_4, f32::INFINITY);
    job.append("optional", 0.0, OPTIONAL.format(ui.ctx(), l.txt_4));
    let g = ui.painter().layout_job(job);
    let at = pos2(rect.left(), rect.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, l.txt_4);
}

/// `paintRepoHint`: what was recognized, where the clone lands and which credential it needs.
fn repo_hint(l: &Look, remote: Option<&git_url::Remote>, cwd: &str) -> (String, Color32) {
    let Some(rm) = remote else {
        return (BAD_URL_NOTE.to_owned(), l.amber);
    };
    let parent = match cwd.trim() {
        "" => "the shared LUCID workspaces folder",
        s => s,
    };
    let owner = if rm.owner.is_empty() {
        String::new()
    } else {
        format!("{}/", rm.owner)
    };
    let note = format!(
        "{}: {owner}{} - clones into {parent}, reusing it if already there. {}",
        provider_label(rm.provider),
        rm.repo,
        git_auth_hint(rm)
    );
    (note, l.txt_3)
}

/// The `data` of an `{ ok: true, data }` reply.
fn data(body: &str) -> Option<Json> {
    let mut v: Json = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return None;
    }
    v.get_mut("data").map(Json::take)
}

/// `/api/config`: the `model` option's choices (labelled by `name`) and current value.
fn parse_models(body: &str) -> Option<(Vec<ModelOption>, String)> {
    let cfg = data(body)?;
    let model = cfg
        .as_array()?
        .iter()
        .find(|o| o.get("id").and_then(Json::as_str) == Some("model"));
    let Some(model) = model else {
        return Some((Vec::new(), String::new()));
    };
    let s = |v: &Json, k: &str| v.get(k).and_then(Json::as_str).unwrap_or("").to_owned();
    let opts = model
        .get("options")
        .and_then(Json::as_array)
        .map(|a| {
            a.iter()
                .map(|o| ModelOption {
                    value: s(o, "value"),
                    label: s(o, "name"),
                })
                .collect()
        })
        .unwrap_or_default();
    Some((opts, s(model, "currentValue")))
}

/// `/api/vault/put`: `Ok` when stored, else the engine's error (`the secret was not stored: ...`).
fn parse_put(body: &str) -> Result<(), String> {
    let v: Json = serde_json::from_str(body).map_err(|_| "vault unavailable".to_owned())?;
    if v.get("ok").and_then(Json::as_bool) == Some(true) {
        return Ok(());
    }
    Err(v
        .get("error")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("vault unavailable")
        .to_owned())
}

/// `/api/fleet/spawn`: `Ok` on `data.ok`, else the engine's reason verbatim.
pub(crate) fn parse_spawn(body: &str) -> Result<(), String> {
    let v: Json = serde_json::from_str(body).map_err(|_| REFUSED.to_owned())?;
    let err = || {
        v.get("error")
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
    };
    let Some(d) = v
        .get("data")
        .filter(|_| v.get("ok").and_then(Json::as_bool) == Some(true))
    else {
        return Err(err().unwrap_or(REFUSED).to_owned());
    };
    if d.get("ok").and_then(Json::as_bool) == Some(true) {
        return Ok(());
    }
    Err(d
        .get("reason")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(REFUSED)
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_reply_reason_is_verbatim() {
        let held = "system CPU has been at 93% for 34s (held 90%+ for 30s is not a burst) - let the current work drain before adding an agent";
        let body = format!(r#"{{"ok":true,"data":{{"ok":false,"reason":"{held}"}}}}"#);
        assert_eq!(parse_spawn(&body), Err(held.to_owned()));
        assert_eq!(
            parse_spawn(r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l1"}}}"#),
            Ok(())
        );
        assert_eq!(
            parse_spawn(r#"{"ok":true,"data":{"ok":false}}"#),
            Err(REFUSED.to_owned())
        );
        assert_eq!(
            parse_spawn(r#"{"ok":false,"error":"boom"}"#),
            Err("boom".to_owned())
        );
    }

    #[test]
    fn debug_never_prints_the_token() {
        let f = SpawnForm {
            pat: "ghp_secret".into(),
            pending: Some(Pending {
                put: Some("ghp_secret".into()),
                spawn: "ghp_secret".into(),
                cloning: true,
            }),
            ..SpawnForm::default()
        };
        assert!(!format!("{f:?}").contains("ghp_secret"));
    }
}
