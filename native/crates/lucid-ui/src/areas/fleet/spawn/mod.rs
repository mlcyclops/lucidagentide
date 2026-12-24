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

use egui::{Checkbox, Color32, ComboBox, Frame, Key, Label, RichText, Role, Stroke, Ui};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{
    button, icon_button, one_line_label, secret_field, text_field, text_field_hint, tooltip,
};
use serde_json::{Map, Value as Json};

use super::super::omp_lists::{FRESH_CONFIG, list_is_old};
use super::super::{AreaCtx, EngineCall};
use super::policy::{Policy, PolicyReads};
use git_url::{Scheme, git_auth_hint, git_cred_ref, parse_git_remote, provider_label};
use lucid_api::workspace::GithubVia;
use models::{ModelOption, fleet_model_options, start_model};
use repo_picker::{Pick, RepoPicker, keep_newest};

/// `.fleet-spawn-card`: `width: 360px; max-width: 100%`.
const CARD_W: f32 = 360.0;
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
const BROWSE_NOTE: &str =
    "Type or paste the path. The OS folder dialog (Browse) belongs to the app shell.";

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
}

/// Every model of `/api/config` and the master's model; `Err` when the read failed.
type Catalog = Result<(Vec<ModelOption>, String), ()>;

/// Replies written from engine callbacks.
#[derive(Default)]
struct Inbox {
    /// `/api/workspace`, by request number.
    workspace: Option<(u64, String)>,
    config: Option<Catalog>,
    /// The list is from an earlier run of omp: ask for its own.
    config_old: bool,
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

fn c(p: &Palette, token: &str) -> Color32 {
    p.color(token).unwrap_or(Color32::GRAY)
}

impl SpawnForm {
    /// The header's "+ Agent" button (`data-fleet-add`): toggles the form.
    pub(crate) fn add_button(&mut self, ui: &mut Ui) {
        let resp = button(ui, "+ Agent");
        if self.focus == Some(Focus::Add) {
            self.focus = None;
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
        if std::mem::take(&mut self.load) {
            self.send_loads(ctx);
        }
        self.picker.pump(ctx);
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
        self.ask_again(ctx);
        let config = lock(&self.inbox).config.take();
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

    /// A token belongs to the host it was typed for: without that https host, it is dropped.
    fn keep_token(&mut self, remote: Option<&git_url::Remote>) {
        let same = remote.is_some_and(|rm| rm.scheme == Scheme::Https && rm.host == self.pat_host);
        if !same {
            self.pat.clear();
        }
    }

    /// The https token field and its Remember checkbox; returns the field.
    fn token_row(&mut self, ui: &mut Ui, p: &Palette, host: &str) -> egui::Response {
        let dim = |t: &str| RichText::new(t).size(11.0).color(c(p, "txt-3"));
        // Deliberate: the TS placeholder "Personal access token (private repos)" is a label
        // here, since a masked egui field shows no hint text.
        ui.label(dim("Personal access token (private repos)"));
        let r = secret_field(
            ui,
            &mut self.pat,
            "Personal access token for this repository host",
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
        ui.add_enabled_ui(enabled, |ui| {
            labeled_check(ui, &mut on, "Remember this token", &text)
        });
        if enabled {
            self.vault = Vault::On(on);
        }
        r
    }

    /// Reads the folder, the model list and the vault state for a newly opened form.
    fn send_loads(&mut self, ctx: &AreaCtx<'_>) {
        self.picker.load(ctx);
        self.ws_wanted += 1;
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/config"),
            Box::new(move |r| {
                let body = r.ok();
                let mut i = lock(&inbox);
                i.config_old = body.as_deref().is_some_and(list_is_old);
                i.config = Some(body.and_then(|b| parse_models(&b)).ok_or(()));
            }),
        );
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
        // The engine starts the agents' runtime copy now; the form neither waits for it nor shows how it ends.
        ctx.engine().call(
            EngineCall::post("/api/fleet/runtime/prepare", "{}"),
            Box::new(|_| {}),
        );
    }

    /// The list that came is from before omp's start: asks for omp's own, which takes its place.
    fn ask_again(&self, ctx: &AreaCtx<'_>) {
        if !std::mem::take(&mut lock(&self.inbox).config_old) {
            return;
        }
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get(FRESH_CONFIG),
            Box::new(move |r| {
                if let Some(list) = r.ok().and_then(|b| parse_models(&b)) {
                    lock(&inbox).config = Some(Ok(list));
                }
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

    /// Draws the card at the top of the grid when open.
    pub(crate) fn card(&mut self, ui: &mut Ui, p: &Palette, lanes: usize) {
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
        let w = CARD_W.min(ui.available_width());
        Frame::new()
            .fill(c(p, "bg-2"))
            .stroke(Stroke::new(1.0, c(p, "line")))
            .corner_radius(10)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.set_width(w - 20.0);
                ui.spacing_mut().text_edit_width = w - 20.0;
                ui.horizontal(|ui| {
                    ui.add(Label::new(RichText::new("New agent").strong()).selectable(false));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, "x", "Close the new-agent form").clicked() {
                            self.close();
                        }
                    });
                });
                if self.open {
                    self.fields(ui, p, lanes, now);
                }
            });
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

    fn fields(&mut self, ui: &mut Ui, p: &Palette, lanes: usize, now: f64) {
        let remote = parse_git_remote(&self.repo);
        let dim = |t: &str| RichText::new(t).size(11.0).color(c(p, "txt-3"));
        let mut enter = false;
        let mut submit_on = |r: &egui::Response, ui: &Ui| {
            enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        };
        ui.label(dim(if remote.is_some() {
            "Clone into"
        } else {
            "Folder"
        }));
        let r = text_field(ui, &mut self.cwd, "The folder this agent works in");
        if self.focus == Some(Focus::Cwd) {
            self.focus = None;
            r.request_focus();
        }
        submit_on(&r, ui);
        if !self.cwd.is_empty() {
            r.on_hover_text(&self.cwd);
        }
        ui.add(
            Label::new(dim(BROWSE_NOTE))
                .truncate()
                .show_tooltip_when_elided(true),
        );
        if let Some(pick) = self.picker.ui(ui, p, &self.cwd) {
            self.take_pick(pick);
            // The fields changed under this frame's `remote`.
            ui.ctx().request_repaint();
        }
        self.keep_token(remote.as_ref());
        let signed_in = self
            .gh_pick
            .as_ref()
            .filter(|pick| pick.url == self.repo && pick.cwd == self.cwd)
            .map(GhPick::note);
        let gh = signed_in.is_some();
        if let Some(note) = signed_in {
            hint_line(ui, note, c(p, "txt-3"));
        } else if !self.repo.trim().is_empty() {
            repo_hint(ui, p, remote.as_ref(), &self.cwd);
        }
        egui::CollapsingHeader::new("Clone from a URL")
            .id_salt("fleet-spawn-more")
            .show(ui, |ui| {
                ui.label(dim("Repo URL (optional)"));
                let r = text_field_hint(
                    ui,
                    &mut self.repo,
                    "A GitHub, GitLab or Azure DevOps repository URL to clone",
                    "https://github.com/org/repo.git or git@github.com:org/repo.git",
                );
                submit_on(&r, ui);
            });
        // An ssh remote hides the token row: it authenticates with keys. So does a repo picked
        // from the GitHub list, which clones with the sign-in that listed it.
        if !gh && remote.as_ref().is_some_and(|rm| rm.scheme == Scheme::Https) {
            let r = self.token_row(ui, p, remote.as_ref().map_or("", |rm| rm.host.as_str()));
            submit_on(&r, ui);
        }
        let wt = labeled_check(ui, &mut self.worktree, "Own worktree", WT_TEXT);
        tooltip(wt, WT_TIP);
        ui.label(dim("Name (optional)"));
        let blank = format!("agent-{}", lanes + 1);
        let hint = if self.picked_name.is_empty() {
            &blank
        } else {
            &self.picked_name
        };
        text_field_hint(ui, &mut self.name, "A name for this agent", hint);
        ui.label(dim("Model"));
        self.model_combo(ui);
        let slow = self.busy.is_some_and(|(at, _)| now - at >= SLOW_S);
        let err = if slow {
            Some(SLOW_NOTE)
        } else {
            self.err.as_deref()
        };
        if let Some(e) = err {
            ui.add(Label::new(RichText::new(e).size(11.0).color(c(p, "red"))).wrap());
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
        let clicked = ui
            .add_enabled_ui(ready, |ui| button(ui, go))
            .inner
            .on_disabled_hover_text(blocked.unwrap_or_default())
            .clicked();
        if (clicked || enter) && ready {
            self.submit();
        }
    }

    /// The Model select: the offered list once `/api/config` answered.
    fn model_combo(&mut self, ui: &mut Ui) {
        let shown = match &self.models {
            Models::Loading => "Loading models...".to_owned(),
            Models::Failed => "Engine default (the model list did not load)".to_owned(),
            Models::NoPolicy | Models::NoneAllowed => "No model offered".to_owned(),
            Models::Ready(o) => o
                .iter()
                .find(|m| m.value == self.model)
                .map_or_else(|| "Engine default".to_owned(), |m| m.label.clone()),
        };
        let combo = ComboBox::from_id_salt("fleet-spawn-model")
            .width(ui.available_width())
            .truncate()
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if let Models::Ready(opts) = &self.models {
                    for o in opts {
                        ui.selectable_value(&mut self.model, o.value.clone(), &o.label);
                    }
                }
            });
        combo.response.widget_info(|| {
            egui::WidgetInfo::labeled(Role::ComboBox, true, "The model this agent runs")
        });
        match self.models {
            Models::NoPolicy => {
                one_line_label(ui, NO_POLICY);
            }
            Models::NoneAllowed => {
                one_line_label(ui, NONE_ALLOWED);
            }
            Models::Loading | Models::Ready(_) | Models::Failed => {}
        }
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

/// A checkbox whose words toggle it too, as a `<label>` around an input does. `name` is the
/// accessible name; the words wrap (`.fleet-spawn-save span`). Returns the words' response for
/// a tooltip.
fn labeled_check(ui: &mut Ui, on: &mut bool, name: &str, text: &str) -> egui::Response {
    ui.horizontal(|ui| {
        let enabled = ui.is_enabled();
        let shown = *on;
        ui.add(Checkbox::new(on, ""))
            .widget_info(|| egui::WidgetInfo::selected(Role::CheckBox, enabled, shown, name));
        let words = ui.add(Label::new(text).wrap().sense(egui::Sense::click()));
        if words.clicked() {
            *on = !*on;
        }
        words
    })
    .inner
}

/// `paintRepoHint`: what was recognized, where the clone lands and which credential it needs.
fn repo_hint(ui: &mut Ui, p: &Palette, remote: Option<&git_url::Remote>, cwd: &str) {
    let (text, color) = match remote {
        None => (BAD_URL_NOTE.to_owned(), c(p, "amber")),
        Some(rm) => {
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
            (note, c(p, "txt-3"))
        }
    };
    hint_line(ui, text, color);
}

/// `.fleet-spawn-note`: a wrapping block, so the credential hint at its end is read in full.
fn hint_line(ui: &mut Ui, text: String, color: Color32) {
    ui.add(Label::new(RichText::new(text).size(11.0).color(color)).wrap());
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
