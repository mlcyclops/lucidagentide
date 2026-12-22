// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agents rail inside the Fleet area (`desktop/renderer/agents_rail.ts`): a mini Lucid
//! toggle flips a right rail between collapsed and the Agents list, one tile per folder the user
//! works in, with the hover module (color, rename, Activate, remove with Undo) and the add flow.
//!
//! Data: lanes come from the Fleet area's own status poll; Main's folder and the recents from
//! `GET /api/workspace`, Main's busy flag from `GET /api/session/busy`, both every 2.5 s while
//! the rail shows Agents. The list lives in egui memory under the TS storage key.

mod art;
mod geom;
mod store;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Context, Id};
use serde_json::Value as Json;

use super::super::{AreaCtx, EngineCall};
use super::activate::folder::FolderForm;
use super::activate::takeover::{BusyChoice, TakeoverQueue, same_folder};
use super::wire::FleetStatus;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use store::{AgentsDoc, LaneLike, LaneMemo, Purpose, RemovedAgent};

/// `LANE_POLL_MS`: the workspace and busy reads while the view shows.
const POLL_S: f64 = 2.5;
/// `HOVER_INTENT_MS`.
const HOVER_INTENT_S: f64 = 0.14;
/// `HOVER_GRACE_MS`.
const HOVER_GRACE_S: f64 = 0.26;
/// `RING_MS`.
const RING_S: f64 = 1.6;
/// `TURN_DEDUPE_MS`.
const TURN_DEDUPE_S: f64 = 4.0;
/// The Undo toast's 6 s.
const UNDO_S: f64 = 6.0;

/// An Activate choice (`ActivateKind`). Deliberate: "Agent World session" is left out until
/// Agent Worlds is ported, since nothing here could show the lane it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Activate {
    /// Take over the main composer.
    Takeover,
    /// A new Fleet lane.
    Fleet,
}

/// How an Activate ended: `Ok` with the new lane id (none for a takeover), or the reason.
type Outcome = Result<Option<String>, String>;

/// Replies that landed since the last frame.
#[derive(Debug, Default)]
struct Inbox {
    /// `(current, recent paths)` from `/api/workspace`.
    workspace: Option<(Option<String>, Vec<String>)>,
    /// Main's busy flag.
    busy: Option<bool>,
    /// Reads in flight.
    pending: u8,
    /// Finished activations: agent id, kind, and the new lane id or the failure reason.
    activated: Vec<(String, Activate, Outcome)>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The open hover module.
#[derive(Debug, Clone, Default)]
struct Module {
    id: String,
    activate_open: bool,
    /// The rename field's text while renaming.
    rename: Option<String>,
    confirm_remove: bool,
    /// The message line (`showMsg`).
    msg: Option<String>,
    /// The pointer has been over the tile or module since it opened: only then does leaving
    /// arm the close grace (TS arms it on `pointerout` from a zone).
    entered: bool,
}

impl Module {
    /// A closed-submenu module on `id`.
    fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            ..Self::default()
        }
    }
}

/// The add popout (`adding`).
#[derive(Debug, Clone, Default)]
struct AddFlow {
    /// The chosen folder; `None` is step 1.
    path: Option<String>,
    /// Step 1's typed folder.
    typed: String,
    /// Step 2's name field.
    name: String,
    purpose: Option<Purpose>,
    /// Select the name field once when step 2 opens.
    select_name: bool,
}

/// Whether the first fleet poll has answered (`lanesLoaded`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LanesLoaded {
    /// Not yet: nothing merges.
    #[default]
    No,
    /// It answered, success or failure.
    Yes,
}

/// The rail's state, kept on the Fleet area.
#[derive(Debug, Default)]
pub(super) struct Agents {
    loaded: bool,
    doc: AgentsDoc,
    /// The rail shows Agents (`view === "agents"`).
    shown: bool,
    inbox: Arc<Mutex<Inbox>>,
    /// `None` until the workspace answered: nothing is pruned before then.
    recent: Option<Vec<String>>,
    main: Option<String>,
    main_busy: bool,
    lanes: Vec<LaneLike>,
    lane_names: HashMap<String, String>,
    memo: Option<HashMap<String, LaneMemo>>,
    working: HashSet<String>,
    polled_at: Option<f64>,
    rings: HashMap<String, f64>,
    module: Option<Module>,
    /// Tile hovered and since when.
    hover: Option<(String, f64)>,
    /// The pointer left the module zone at.
    away_since: Option<f64>,
    add: Option<AddFlow>,
    undo: Option<(RemovedAgent, f64)>,
    /// Scroll the list to this offset next frame.
    scroll_to: Option<f32>,
    /// Focus this tile id next frame (`ADD_ID` for the add tile).
    focus: Option<String>,
    /// The tile being dragged and the pointer y it started at.
    drag: Option<(String, f32)>,
    /// A lane an Activate started, for the Fleet to show.
    reveal: Option<String>,
    /// Whether the first fleet poll answered, success or failure (`lanesLoaded`).
    pub(super) lanes_loaded: LanesLoaded,
    /// Each tile's rect last frame, the add tile last; the popouts anchor on them.
    tile_rects: Vec<egui::Rect>,
    /// Take over asked while Main is busy: the agent id the busy sheet is open for.
    takeover: Option<String>,
    /// "After this turn": the agent id waiting for Main's turn to end.
    queued: TakeoverQueue<String>,
    /// The Change folder form: the agent id and the form.
    folder: Option<(String, FolderForm)>,
}

/// The add tile's focus id.
const ADD_ID: &str = "\u{1}add";

impl Agents {
    /// Draws the rail at the right of `ui` and runs its polls. `status` is the Fleet poll's last
    /// answer.
    pub(super) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &AreaCtx<'_>,
        status: Option<&FleetStatus>,
    ) {
        let now = ui.input(|i| i.time);
        if !self.loaded {
            self.loaded = true;
            let (doc, view) = ui.ctx().data_mut(|d| {
                (
                    d.get_persisted::<String>(Id::unique(store::AGENTS_KEY)),
                    d.get_persisted::<String>(Id::unique(store::VIEW_KEY)),
                )
            });
            self.doc = store::load_doc(doc.as_deref());
            self.shown = geom::read_view(view.as_deref());
        }
        if self.shown {
            self.poll(now, ctx);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(POLL_S));
        }
        self.land(ui.ctx(), ctx, status, now);
        view::draw(ui, ctx, self, now);
    }

    /// The lane an Activate just started, once (`revealFleetLane`).
    pub(super) fn take_reveal(&mut self) -> Option<String> {
        self.reveal.take()
    }

    /// Reads the lanes and plays the ring for turns that ended (`pollLanes`, `ring`). True when
    /// the lanes changed.
    fn lanes_from(&mut self, status: Option<&FleetStatus>, now: f64) -> bool {
        let Some(st) = status else { return false };
        let first = self.lanes_loaded == LanesLoaded::No;
        self.lanes_loaded = LanesLoaded::Yes;
        let lanes: Vec<LaneLike> = st
            .lanes
            .iter()
            .map(|l| LaneLike {
                id: l.id.clone(),
                cwd: l.cwd.clone(),
                status: l.status.clone(),
                turns: l.turns,
            })
            .collect();
        if lanes == self.lanes && !first {
            return false;
        }
        self.lane_names = st
            .lanes
            .iter()
            .map(|l| (l.id.clone(), l.name.clone()))
            .collect();
        if self.shown {
            let (ended, next) = store::lane_turn_ends(self.memo.as_ref(), &lanes);
            self.memo = Some(next);
            for f in ended {
                self.ring(&f, now);
            }
        } else {
            // A turn that ended while the view was away is not news.
            self.memo = None;
        }
        self.lanes = lanes;
        true
    }

    /// The tile's racing ring, deduped per folder (`ring`, `noteTurnEnd`).
    fn ring(&mut self, folder: &str, now: f64) {
        for id in store::lane_folder_ids(folder) {
            let fresh = self.rings.get(&id).is_none_or(|t| now - t >= TURN_DEDUPE_S);
            if fresh && self.doc.agents.iter().any(|a| a.id == id) {
                self.rings.insert(id, now);
            }
        }
    }

    fn poll(&mut self, now: f64, ctx: &AreaCtx<'_>) {
        if lock(&self.inbox).pending > 0 || self.polled_at.is_some_and(|t| now - t < POLL_S) {
            return;
        }
        self.polled_at = Some(now);
        lock(&self.inbox).pending = 2;
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/workspace"),
            Box::new(move |r| {
                let mut i = lock(&inbox);
                i.pending = i.pending.saturating_sub(1);
                if let Some(w) = r.ok().as_deref().and_then(parse_workspace) {
                    i.workspace = Some(w);
                }
            }),
        );
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/session/busy"),
            Box::new(move |r| {
                let mut i = lock(&inbox);
                i.pending = i.pending.saturating_sub(1);
                if let Some(d) = r.ok().as_deref().and_then(data) {
                    // `busy` is the busy reason or null.
                    i.busy = Some(
                        d.get("busy")
                            .is_some_and(|b| !b.is_null() && b != "" && b != false),
                    );
                }
            }),
        );
    }

    /// Lands replies and folds the sources in (`sync`).
    fn land(
        &mut self,
        egui_ctx: &Context,
        ctx: &AreaCtx<'_>,
        status: Option<&FleetStatus>,
        now: f64,
    ) {
        let lanes_changed = self.lanes_from(status, now);
        let (ws, busy, activated) = {
            let mut i = lock(&self.inbox);
            (
                i.workspace.take(),
                i.busy.take(),
                std::mem::take(&mut i.activated),
            )
        };
        // Only a landed reply or a lane change can change the merge (TS: once per tick).
        let landed = lanes_changed || ws.is_some() || busy.is_some();
        if let Some((main, recent)) = ws {
            self.main = main;
            self.recent = Some(recent);
        }
        if let Some(b) = busy {
            self.main_busy = b;
        }
        if let Some(id) = self.queued.on_turn_end(self.main_busy) {
            self.start(ctx, &id, Activate::Takeover);
        }
        // `lanesLoaded`: nothing merges before the first fleet poll answered, or lane-only Agents
        // would drop out and re-enter at the top.
        if let (true, true, Some(recent)) =
            (landed, self.lanes_loaded == LanesLoaded::Yes, &self.recent)
        {
            let lanes = store::lane_source_folders(&self.lanes);
            let next = store::merge_sources(
                &self.doc,
                &store::Sources {
                    main: self.main.as_deref(),
                    recent,
                    lanes: &lanes,
                },
            );
            self.commit(egui_ctx, next);
        }
        if landed {
            self.working = store::working_folders(
                self.main.as_deref().filter(|_| self.main_busy),
                &self.lanes,
            );
        }
        for (id, kind, failed) in activated {
            self.activated(ctx, &id, kind, failed);
        }
    }

    /// Stores a changed doc (`commit`).
    fn commit(&mut self, egui_ctx: &Context, next: AgentsDoc) {
        if next == self.doc {
            return;
        }
        self.doc = next;
        let raw = store::save_doc(&self.doc);
        egui_ctx.data_mut(|d| d.insert_persisted(Id::unique(store::AGENTS_KEY), raw));
    }

    /// Flips the view between metrics and Agents (`setView`).
    fn flip_view(&mut self, egui_ctx: &Context) {
        self.shown = !self.shown;
        let v = if self.shown { "agents" } else { "metrics" };
        egui_ctx.data_mut(|d| d.insert_persisted(Id::unique(store::VIEW_KEY), v.to_owned()));
        self.module = None;
        self.add = None;
        self.memo = None;
        self.polled_at = None;
    }

    fn name_of(&self, id: &str) -> String {
        store::display_names(&self.doc.agents)
            .remove(id)
            .unwrap_or_else(|| id.to_owned())
    }

    /// The module's live state line (`whereLine`).
    fn where_line(&self, id: &str) -> String {
        if !self.working.contains(id) {
            return "Meditating \u{b7} idle".to_owned();
        }
        if self.main_busy && self.main.as_deref().map(store::norm_folder).as_deref() == Some(id) {
            return "Typing \u{b7} Main composer".to_owned();
        }
        let lane = self.lanes.iter().find(|l| {
            store::is_lane_busy(&l.status) && store::lane_folder_ids(&l.cwd).iter().any(|f| f == id)
        });
        match lane {
            Some(l) => format!(
                "Typing \u{b7} Fleet lane {}",
                self.lane_names.get(&l.id).unwrap_or(&l.id)
            ),
            None => "Typing \u{b7} an agent".to_owned(),
        }
    }

    /// Starts an Activate choice (`runActivate`): the module gets out of the way at once. Take
    /// over while Main is busy in another folder asks first (`planTakeover`'s `ask`).
    fn activate(&mut self, ctx: &AreaCtx<'_>, kind: Activate) {
        let Some(m) = self.module.take() else { return };
        let path = self
            .doc
            .agents
            .iter()
            .find(|a| a.id == m.id)
            .map(|a| a.path.clone());
        if kind == Activate::Takeover
            && self.main_busy
            && !same_folder(self.main.as_deref(), path.as_deref())
        {
            self.takeover = Some(m.id);
            return;
        }
        self.start(ctx, &m.id, kind);
    }

    /// The busy sheet's answer. ponytail: "Move it now" moves Main without stopping its turn
    /// or handing the session to a lane first; that run (`runTakeover`) belongs to the shell's
    /// Main composer, which this area cannot reach.
    fn answer_takeover(&mut self, ctx: &AreaCtx<'_>, choice: BusyChoice) {
        let Some(id) = self.takeover.take() else {
            return;
        };
        match choice {
            BusyChoice::Now => {
                self.queued.cancel();
                self.start(ctx, &id, Activate::Takeover);
            }
            BusyChoice::After => {
                self.queued.queue(id);
            }
            BusyChoice::Stay => {}
        }
    }

    /// Opens the Change folder form for the module's agent.
    fn open_folder(&mut self) {
        let Some(m) = self.module.take() else { return };
        let Some(a) = self.doc.agents.iter().find(|a| a.id == m.id) else {
            return;
        };
        let form = FolderForm::new(a.path.clone(), self.name_of(&a.id));
        self.folder = Some((m.id, form));
    }

    /// Posts an Activate choice for agent `id`.
    fn start(&mut self, ctx: &AreaCtx<'_>, id: &str, kind: Activate) {
        let Some(a) = self.doc.agents.iter().find(|a| a.id == id) else {
            return;
        };
        let name = self.name_of(&a.id);
        let id = a.id.clone();
        let path = a.path.clone();
        if kind == Activate::Takeover
            && self.main.as_deref().map(store::norm_folder).as_deref() == Some(id.as_str())
        {
            // Electron only brings Main forward here; a switch would restart it.
            ctx.toast(
                ToastOpts::new(format!("Main is already in {name}"), "")
                    .tone(ToastTone::Info)
                    .timeout(4000.0),
            );
            return;
        }
        let (call, title) = match kind {
            Activate::Takeover => (
                EngineCall::post(
                    "/api/workspace",
                    Json::from_iter([("path", path.as_str())]).to_string(),
                ),
                format!("Moving Main to {name}"),
            ),
            Activate::Fleet => (
                EngineCall::post(
                    "/api/fleet/spawn",
                    serde_json::json!({ "cwd": path, "name": name }).to_string(),
                ),
                format!("Starting {name} in the Fleet"),
            ),
        };
        ctx.toast(
            ToastOpts::new(title, "")
                .tone(ToastTone::Info)
                .timeout(4000.0),
        );
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                let out = match r {
                    Err(e) => Err(e.to_string()),
                    Ok(body) => activate_outcome(&body, kind, &path),
                };
                lock(&inbox).activated.push((id, kind, out));
            }),
        );
        self.polled_at = None;
    }

    /// A failed Activate brings the module back with the reason, or warns by toast when the user
    /// has moved on.
    fn activated(&mut self, ctx: &AreaCtx<'_>, id: &str, kind: Activate, out: Outcome) {
        let reason = match out {
            Ok(lane) => {
                // The Fleet shows the new lane (`revealFleetLane`).
                self.reveal = lane;
                return;
            }
            Err(reason) => reason,
        };
        let fallback = if kind == Activate::Takeover {
            "Main did not move to this folder."
        } else {
            "That session could not start."
        };
        let reason = if reason.is_empty() {
            fallback.to_owned()
        } else {
            reason
        };
        let on_rail = self.doc.agents.iter().any(|a| a.id == id);
        if self.module.is_some() || !on_rail || !self.shown {
            let name = self.name_of(id);
            let title = if kind == Activate::Takeover {
                "Could not take over the main composer".to_owned()
            } else {
                format!("{name}: the session did not start")
            };
            ctx.toast(
                ToastOpts::new(title, reason)
                    .tone(ToastTone::Warn)
                    .timeout(8000.0),
            );
            return;
        }
        self.module = Some(Module {
            id: id.to_owned(),
            activate_open: true,
            msg: Some(reason),
            ..Module::default()
        });
    }

    /// Remove from rail > Yes (`doRemove`).
    fn remove(&mut self, egui_ctx: &Context, ctx: &AreaCtx<'_>, now: f64) {
        let Some(m) = self.module.take() else { return };
        let name = self.name_of(&m.id);
        let at = self
            .doc
            .agents
            .iter()
            .position(|a| a.id == m.id)
            .unwrap_or(0);
        let (next, removed) = store::remove_agent(&self.doc, &m.id);
        let Some(removed) = removed else { return };
        self.commit(egui_ctx, next);
        self.focus = Some(
            self.doc
                .agents
                .get(at.min(self.doc.agents.len().saturating_sub(1)))
                .map_or_else(|| ADD_ID.to_owned(), |a| a.id.clone()),
        );
        // Deliberate: kit toasts carry no actions, so Undo is a button on the rail for as long
        // as the toast shows.
        ctx.toast(
            ToastOpts::new(
                "Agent removed",
                format!("{name} is off the rail. Add its folder again any time."),
            )
            .tone(ToastTone::Info)
            .timeout(UNDO_S * 1000.0),
        );
        self.undo = Some((removed, now));
    }

    /// Add agent (`finishAdd`).
    fn finish_add(&mut self, egui_ctx: &Context, ctx: &AreaCtx<'_>) {
        let Some(AddFlow {
            path: Some(path),
            purpose: Some(purpose),
            name: typed,
            ..
        }) = self.add.take()
        else {
            return;
        };
        let id = store::norm_folder(&path);
        let auto = self.auto_name(&path);
        let name = (!typed.trim().is_empty() && typed.trim() != auto).then_some(typed.as_str());
        self.commit(
            egui_ctx,
            store::add_agent(&self.doc, &path, name, Some(purpose)),
        );
        let shown = self.name_of(&id);
        ctx.toast(
            ToastOpts::new(
                format!("{shown} is on your rail"),
                format!(
                    "{}. Hover it to color it, or Activate it to start working in its folder.",
                    purpose.label()
                ),
            )
            .timeout(6000.0),
        );
        self.scroll_to = Some(0.0);
        self.focus = Some(id);
    }

    /// The auto name a new folder would get next to the others (`kindHtml`'s `auto`).
    fn auto_name(&self, path: &str) -> String {
        let id = store::norm_folder(path);
        let mut list: Vec<store::AgentRecord> = self
            .doc
            .agents
            .iter()
            .filter(|a| a.id != id)
            .cloned()
            .collect();
        let mut rec = store::add_agent(&AgentsDoc::default(), path, None, None)
            .agents
            .remove(0);
        rec.name = None;
        list.push(rec);
        store::display_names(&list).remove(&id).unwrap_or_default()
    }

    /// Up to three recent folders not on the rail yet (`freshRecents`).
    fn fresh_recents(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        for p in self.recent.iter().flatten() {
            let id = store::norm_folder(p);
            let have = self
                .doc
                .agents
                .iter()
                .any(|a| a.id == id && !self.doc.hidden.contains(&a.id));
            if id.is_empty() || have || out.iter().any(|(o, _)| store::norm_folder(o) == id) {
                continue;
            }
            out.push((p.clone(), store::base_name(p).to_owned()));
            if out.len() == 3 {
                break;
            }
        }
        out
    }
}

/// The `data` of an `{ ok: true, data }` reply.
fn data(body: &str) -> Option<Json> {
    let mut v: Json = serde_json::from_str(body).ok()?;
    (v.get("ok").and_then(Json::as_bool) == Some(true))
        .then(|| v.get_mut("data").map(Json::take))?
}

/// `WorkspaceInfo`: `current` and the recent paths.
fn parse_workspace(body: &str) -> Option<(Option<String>, Vec<String>)> {
    let d = data(body)?;
    let current = d
        .get("current")
        .and_then(Json::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let recent = d
        .get("recent")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("path").and_then(Json::as_str).map(str::to_owned))
        .collect();
    Some((current, recent))
}

/// How an Activate reply ended. A spawn answers `{ ok, lane, reason }` inside `data`; a workspace
/// switch answers the resulting `WorkspaceInfo`, and only a `current` equal to the folder asked
/// for means Main moved (the engine answers ok with the old folder when the path is bad, as
/// `app.ts` checks).
fn activate_outcome(body: &str, kind: Activate, asked: &str) -> Outcome {
    let v: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    let reason = |o: &Json| {
        o.get("reason")
            .or_else(|| o.get("error"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_owned()
    };
    if v.get("ok").and_then(Json::as_bool) != Some(true) {
        return Err(reason(&v));
    }
    let d = v.get("data").unwrap_or(&Json::Null);
    match kind {
        Activate::Takeover => {
            let now = d
                .get("current")
                .and_then(Json::as_str)
                .map(store::norm_folder);
            if now.as_deref() == Some(store::norm_folder(asked).as_str()) {
                Ok(None)
            } else {
                Err(reason(d))
            }
        }
        Activate::Fleet => {
            let ok = d.get("ok").and_then(Json::as_bool) == Some(true);
            match d.pointer("/lane/id").and_then(Json::as_str) {
                Some(lane) if ok => Ok(Some(lane.to_owned())),
                _ => Err(reason(d)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_read() {
        let w = parse_workspace(
            r#"{"ok":true,"data":{"current":"/w/a","recent":[{"path":"/w/b"},{"x":1}]}}"#,
        );
        assert_eq!(w, Some((Some("/w/a".into()), vec!["/w/b".into()])));
        assert_eq!(parse_workspace(r#"{"ok":false}"#), None);
        let ok = r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l1"}}}"#;
        assert_eq!(
            activate_outcome(ok, Activate::Fleet, "/w"),
            Ok(Some("l1".into()))
        );
        let no = r#"{"ok":true,"data":{"ok":false,"reason":"No room"}}"#;
        assert_eq!(
            activate_outcome(no, Activate::Fleet, "/w"),
            Err("No room".into())
        );
        let moved = r#"{"ok":true,"data":{"current":"/W/A/"}}"#;
        assert_eq!(
            activate_outcome(moved, Activate::Takeover, "/w/a"),
            Ok(None)
        );
        // A bad path: the engine answers ok with the old folder.
        let stayed = r#"{"ok":true,"data":{"current":"/w/old"}}"#;
        assert_eq!(
            activate_outcome(stayed, Activate::Takeover, "/w/a"),
            Err(String::new())
        );
        assert_eq!(
            activate_outcome("nope", Activate::Takeover, "/w/a"),
            Err(String::new())
        );
    }
}
