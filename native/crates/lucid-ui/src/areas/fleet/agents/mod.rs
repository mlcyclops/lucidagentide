// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agents rail inside the Fleet area (`desktop/renderer/agents_rail.ts`): a mini Lucid
//! toggle flips a right rail between collapsed and the Agents list, one tile per folder the user
//! works in, with the hover module (color, rename, Activate, remove with Undo) and the add flow.
//!
//! Data: lanes come from the Fleet area's own status poll; Main's folder and the recents from
//! `GET /api/workspace`, Main's busy flag from `GET /api/session/busy`, both every 2.5 s while
//! the rail shows Agents, every 15 s while no turn runs. The list lives in egui memory under the
//! TS storage key.

mod art;
mod geom;
mod motion;
mod store;
mod view;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Context, Id};
use serde_json::Value as Json;

use super::super::seen::Seen;
use super::super::{AreaCtx, EngineCall, ShellEvent};
use super::MainMoved;
use super::activate::folder::{FolderForm, FolderMode, FolderOutcome};
use super::activate::takeover::{
    ALREADY_MOVING, BusyChoice, STOP_FAILED, TakeoverQueue, same_folder,
};
use super::wire::FleetStatus;
use crate::areas::lucid_art::Suit;
use crate::areas::settings::security::perf_tier::{PerfTier, base_tier, tier_of};
use crate::shell::signals;
use lucid_ui_kit::look::reduced_motion;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use store::{AgentRecord, AgentsDoc, LaneLike, LaneMemo, Relocate, RemovedAgent};

pub(super) use art::hsl;
pub(super) use store::norm_folder;

pub(crate) use art::theme_palette;
pub(crate) use store::{Purpose, Theme};

/// The Agents the rail keeps.
fn stored_agents(ctx: &Context) -> Vec<AgentRecord> {
    let raw = ctx.data_mut(|d| d.get_persisted::<String>(Id::unique(store::AGENTS_KEY)));
    store::load_doc(raw.as_deref()).agents
}

/// What the Agents rail was told `folder` is for (`purposeOf`).
pub(crate) fn purpose_of(ctx: &Context, folder: &str) -> Option<Purpose> {
    let id = store::norm_folder(folder);
    let agent = stored_agents(ctx).into_iter().find(|a| a.id == id)?;
    agent.purpose
}

/// The colors of the Agent of `folder`, else of its main checkout's, else that checkout's default theme; the brand's
/// with no folder (`paletteFor`).
pub(super) fn suit_of(ctx: &Context, folder: &str) -> Suit {
    if folder.is_empty() {
        return theme_palette(Theme::Lucid).suit();
    }
    let ids = store::lane_folder_ids(folder);
    let agents = stored_agents(ctx);
    ids.iter()
        .find_map(|id| agents.iter().find(|a| a.id == *id))
        .map_or_else(
            || {
                let main = ids.last().map_or("", String::as_str);
                theme_palette(store::default_theme(main))
            },
            art::palette_of,
        )
        .suit()
}

/// `LANE_POLL_MS`: the workspace and busy reads while the view shows.
const POLL_S: f64 = 2.5;
/// The same while no turn runs.
const REST_S: f64 = 15.0;
/// `stopMainTurn`: the time between two busy reads.
const STOP_READ_S: f64 = 0.25;
/// `stopMainTurn`: the busy reads before it gives up.
const STOP_READS: u8 = 40;
/// An idle answer first seen after a longer break than this between frames (the area was not
/// drawn) can be old: Main is read again.
const STOP_STALE_S: f64 = 1.0;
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
    /// The answer to [`StopMain`]'s last request: the cancel was taken, or Main is idle.
    stop: Option<bool>,
    /// Finished activations: agent id, kind, and the new lane id or the failure reason.
    activated: Vec<(String, Activate, Outcome)>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where [`StopMain`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopStep {
    /// The cancel is out.
    Cancel,
    /// A busy read is out.
    Read,
    /// Main was still busy: the next read waits for its time.
    Wait,
}

/// "Move it now": Main's turn is being stopped, then Main moves (`stopMainTurn`).
#[derive(Debug)]
struct StopMain {
    /// The agent taking over.
    id: String,
    /// Its folder, where Main goes.
    path: String,
    step: StopStep,
    /// Busy reads so far.
    reads: u8,
    /// When the last request went out.
    asked_at: f64,
    /// The last frame that looked for the answer.
    seen_at: f64,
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
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of one view (loaded, first run, shown, ...)"
)]
#[derive(Debug, Default)]
pub(super) struct Agents {
    loaded: bool,
    /// The first-run role step just ended.
    first_run: bool,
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
    /// A turn ran in the conversation last frame ([`signals::turn_runs`]).
    turn: Option<bool>,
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
    /// What the figures do besides their state.
    motion: motion::Motion,
    /// The tile that was dropped, how far from its place, and when.
    dropped: Option<(String, f32, f64)>,
    /// When the toggle was first drawn, and since when the pointer is over it.
    toggle_since: Option<f64>,
    toggle_hover: Option<f64>,
    /// Take over asked while Main is busy: the agent id the busy sheet is open for.
    takeover: Option<String>,
    /// "After this turn": the agent id waiting for Main's turn to end.
    queued: TakeoverQueue<String>,
    /// "Move it now": the takeover waiting for Main to stop.
    stopping: Option<StopMain>,
    /// The Change folder form: the agent id and the form.
    folder: Option<(String, FolderForm)>,
    /// Forms that left the screen while their change ran, kept until its result has landed.
    changing: Vec<(String, FolderForm)>,
}

/// The add tile's focus id.
const ADD_ID: &str = "\u{1}add";

impl Agents {
    /// Whether the rail shows the Agents (`view === "agents"`).
    pub(super) fn is_shown(&self) -> bool {
        self.shown
    }

    /// The first-run role step ended: the rail lands on the Agents unless a view was already chosen.
    /// Everyone else keeps what they have, which is the metrics until they flip the toggle.
    pub(super) fn adopt_first_run_default(&mut self) {
        self.first_run = true;
    }

    /// Reads the stored Agents and view once, then takes the first-run default if one is due.
    fn load(&mut self, egui_ctx: &Context) {
        let stored = |key| egui_ctx.data_mut(|d| d.get_persisted::<String>(Id::unique(key)));
        if !self.loaded {
            self.loaded = true;
            self.doc = store::load_doc(stored(store::AGENTS_KEY).as_deref());
            self.shown = geom::read_view(stored(store::VIEW_KEY).as_deref());
        }
        if std::mem::take(&mut self.first_run) && stored(store::VIEW_KEY).is_none() {
            self.flip_view(egui_ctx);
        }
    }

    /// Draws the toggle and the list into the right rail `ui` and runs its polls. `status` is the Fleet poll's last
    /// answer.
    pub(super) fn ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &AreaCtx<'_>,
        status: Option<&FleetStatus>,
    ) {
        let now = ui.input(|i| i.time);
        self.load(ui.ctx());
        // A queued take over waits for Main's turn to end, with the rail hidden too.
        if self.shown || self.queued.pending().is_some() {
            // Main's folder and turn change with what this window does; a queued take over is waited for.
            let turn = signals::turn_runs(ui.ctx());
            if std::mem::replace(&mut self.turn, turn) != turn {
                self.polled_at = None;
            }
            let queued = self.queued.pending().is_some();
            let seen = if queued { Seen::Front } else { Seen::of(ui) };
            let rests = turn == Some(false) && !queued;
            let every = if rests { REST_S } else { POLL_S };
            if seen.due(ui, self.polled_at, every) {
                self.poll(now, ctx);
            }
        }
        self.land(ui.ctx(), ctx, status, now);
        signals::set_agents_view(ui.ctx(), self.shown);
        let tier = tier_of(ctx.prefs());
        let reduced = reduced_motion(ui.ctx());
        self.motion.still = reduced || tier == PerfTier::Minimal;
        self.motion.glances = !reduced && base_tier(tier) == PerfTier::Full;
        view::draw(ui, ctx, self, now);
    }

    /// Main may work in another folder now.
    pub(super) fn main_moved(&mut self) {
        self.polled_at = None;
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
        if lock(&self.inbox).pending > 0 {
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
                if let Some(b) = r.ok().as_deref().and_then(parse_busy) {
                    i.busy = Some(b);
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
        self.land_changes(egui_ctx, ctx);
        self.stop_main(egui_ctx, ctx, now);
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
        self.park_folder();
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
        if kind == Activate::Takeover {
            if self.stopping.is_some() {
                self.activated(ctx, &m.id, kind, Err(ALREADY_MOVING.to_owned()));
                return;
            }
            let agent = self.doc.agents.iter().find(|a| a.id == m.id);
            // Main already works here (`planTakeover`): nothing to ask, [`Self::start`] says so.
            if self.main_busy && !same_folder(self.main.as_deref(), agent.map(|a| a.path.as_str()))
            {
                self.takeover = Some(m.id);
                return;
            }
        }
        self.start(ctx, &m.id, kind);
    }

    /// The busy sheet's answer. ponytail: "Move it now" stops Main's turn and moves Main, but
    /// does not hand the session to a lane; that part of `runTakeover` belongs to the shell's
    /// Main composer, which this area cannot reach.
    fn answer_takeover(&mut self, ctx: &AreaCtx<'_>, choice: BusyChoice, now: f64) {
        let Some(id) = self.takeover.take() else {
            return;
        };
        match choice {
            BusyChoice::Now => {
                self.queued.cancel();
                self.stop_then_move(ctx, id, now);
            }
            BusyChoice::After => {
                self.queued.queue(id);
            }
            BusyChoice::Stay => {}
        }
    }

    /// Cancels Main's turn (a goal loop too: the chat cancel ends the loop);
    /// [`Self::stop_main`] moves Main to agent `id`'s folder once it is idle.
    fn stop_then_move(&mut self, ctx: &AreaCtx<'_>, id: String, now: f64) {
        let Some(a) = self.doc.agents.iter().find(|a| a.id == id) else {
            return;
        };
        let path = a.path.clone();
        announce(ctx, moving_title(&self.name_of(&id)));
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::post("/api/chat/cancel", "{}"),
            Box::new(move |r| {
                let taken = r.ok().as_deref().and_then(data).is_some();
                lock(&inbox).stop = Some(taken);
            }),
        );
        self.stopping = Some(StopMain {
            id,
            path,
            step: StopStep::Cancel,
            reads: 0,
            asked_at: now,
            seen_at: now,
        });
    }

    /// Takes "Move it now" one step on: the cancel's answer, busy reads until Main is idle, then
    /// the move. Nothing moves when the cancel fails or Main stays busy (`stopMainTurn`).
    fn stop_main(&mut self, egui_ctx: &Context, ctx: &AreaCtx<'_>, now: f64) {
        let Some(mut stop) = self.stopping.take() else {
            return;
        };
        let fresh = now - stop.seen_at < STOP_STALE_S;
        stop.seen_at = now;
        let answer = lock(&self.inbox).stop.take();
        let next = match (stop.step, answer) {
            (StopStep::Read, Some(true)) if fresh => {
                let call = move_main(&stop.path);
                self.post(ctx, stop.id, Activate::Takeover, stop.path, call);
                return;
            }
            (StopStep::Read, Some(_)) if stop.reads >= STOP_READS => None,
            (StopStep::Read, Some(_)) => Some(StopStep::Wait),
            (StopStep::Cancel, Some(false)) => None,
            (StopStep::Cancel, Some(true)) => Some(StopStep::Read),
            (StopStep::Wait, _) if now - stop.asked_at >= STOP_READ_S => Some(StopStep::Read),
            (waiting, _) => Some(waiting),
        };
        let Some(next) = next else {
            let why = Err(STOP_FAILED.to_owned());
            self.activated(ctx, &stop.id, Activate::Takeover, why);
            return;
        };
        if next == StopStep::Read && stop.step != StopStep::Read {
            stop.reads += 1;
            stop.asked_at = now;
            let inbox = Arc::clone(&self.inbox);
            ctx.engine().call(
                EngineCall::get("/api/session/busy"),
                Box::new(move |r| {
                    // No answer is not idle: Main is read again.
                    let idle = r.ok().as_deref().and_then(parse_busy) == Some(false);
                    lock(&inbox).stop = Some(idle);
                }),
            );
        }
        stop.step = next;
        self.stopping = Some(stop);
        egui_ctx.request_repaint_after(std::time::Duration::from_secs_f64(STOP_READ_S));
    }

    /// Opens the Change folder form for the module's agent; one whose change still runs gets its
    /// own form back.
    fn open_folder(&mut self) {
        let Some(m) = self.module.take() else { return };
        self.park_folder();
        let Some(a) = self.doc.agents.iter().find(|a| a.id == m.id) else {
            return;
        };
        let form = match self.changing.iter().position(|(id, _)| *id == m.id) {
            Some(i) => self.changing.swap_remove(i).1,
            None => FolderForm::new(a.path.clone(), self.name_of(&a.id)),
        };
        self.folder = Some((m.id, form));
    }

    /// Keeps the open form when its change still runs: it leaves the screen, but its result has
    /// to land ([`Self::land_changes`]).
    fn park_folder(&mut self) {
        if self.folder.as_ref().is_some_and(|(_, f)| f.is_running()) {
            self.changing.extend(self.folder.take());
        }
    }

    /// Lands the changes whose form is not on screen: the record follows the folder, and a toast
    /// tells the result.
    fn land_changes(&mut self, egui_ctx: &Context, ctx: &AreaCtx<'_>) {
        for (id, mut form) in std::mem::take(&mut self.changing) {
            let out = form.settle();
            if form.is_running() {
                self.changing.push((id, form));
                continue;
            }
            form.toast(ctx);
            if let FolderOutcome::Changed { path, mode } = out {
                self.relocate(egui_ctx, ctx, &id, &path, mode);
            }
        }
    }

    /// Agent `id` now uses the folder `path` (`runFold`'s `relocateAgent`).
    fn relocate(
        &mut self,
        egui_ctx: &Context,
        ctx: &AreaCtx<'_>,
        id: &str,
        path: &str,
        mode: FolderMode,
    ) {
        // Main may have worked in that folder.
        ctx.raise(ShellEvent::of(MainMoved));
        let how = match mode {
            FolderMode::Copy => Relocate::Copy,
            FolderMode::Move => Relocate::Move,
            FolderMode::Point => Relocate::Point,
        };
        let next = store::relocate_agent(&self.doc, id, path, how);
        self.commit(egui_ctx, next);
    }

    /// Posts an Activate choice for agent `id`.
    fn start(&mut self, ctx: &AreaCtx<'_>, id: &str, kind: Activate) {
        let Some(a) = self.doc.agents.iter().find(|a| a.id == id) else {
            return;
        };
        let name = self.name_of(&a.id);
        let id = a.id.clone();
        let path = a.path.clone();
        if kind == Activate::Takeover && same_folder(self.main.as_deref(), Some(&path)) {
            // Electron only brings Main forward here; a switch would restart it.
            ctx.toast(
                ToastOpts::new(format!("Main is already in {name}"), "")
                    .tone(ToastTone::Info)
                    .timeout(4000.0),
            );
            return;
        }
        let (call, title) = match kind {
            Activate::Takeover => (move_main(&path), moving_title(&name)),
            Activate::Fleet => (
                EngineCall::post(
                    "/api/fleet/spawn",
                    serde_json::json!({ "cwd": path, "name": name }).to_string(),
                ),
                format!("Starting {name} in the Fleet"),
            ),
        };
        announce(ctx, title);
        self.post(ctx, id, kind, path, call);
    }

    /// Sends an Activate call for agent `id`; the answer lands in [`Self::activated`].
    fn post(
        &mut self,
        ctx: &AreaCtx<'_>,
        id: String,
        kind: Activate,
        path: String,
        call: EngineCall,
    ) {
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
                if kind == Activate::Takeover {
                    ctx.raise(ShellEvent::of(MainMoved));
                }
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

/// Main opens `path`.
fn move_main(path: &str) -> EngineCall {
    EngineCall::post(
        "/api/workspace",
        Json::from_iter([("path", path)]).to_string(),
    )
}

/// What a takeover by the agent `name` says while it runs.
fn moving_title(name: &str) -> String {
    format!("Moving Main to {name}")
}

/// Says at once what an Activate choice started.
fn announce(ctx: &AreaCtx<'_>, title: String) {
    ctx.toast(
        ToastOpts::new(title, "")
            .tone(ToastTone::Info)
            .timeout(4000.0),
    );
}

/// Whether Main is busy, from `/api/session/busy` (`busy` is the reason or null); `None` without
/// a good answer.
fn parse_busy(body: &str) -> Option<bool> {
    data(body).map(|d| {
        d.get("busy")
            .is_some_and(|b| !b.is_null() && b != "" && b != false)
    })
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
            if same_folder(d.get("current").and_then(Json::as_str), Some(asked)) {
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

    /// The first-run role step.
    #[derive(Clone, Copy)]
    enum RoleStep {
        Done,
        NotShown,
    }

    /// Whether the rail shows the Agents, and what is stored, after a start with `stored` as the view.
    fn view_after(stored: Option<&str>, step: RoleStep) -> (bool, Option<String>) {
        let ctx = Context::default();
        let key = Id::unique(store::VIEW_KEY);
        if let Some(v) = stored {
            ctx.data_mut(|d| d.insert_persisted(key, v.to_owned()));
        }
        let mut a = Agents::default();
        // The rail is on screen behind the role step.
        a.load(&ctx);
        if matches!(step, RoleStep::Done) {
            a.adopt_first_run_default();
        }
        a.load(&ctx);
        (a.shown, ctx.data_mut(|d| d.get_persisted(key)))
    }

    #[test]
    fn a_fresh_profile_lands_on_the_agents_after_the_role_step() {
        assert_eq!(
            view_after(None, RoleStep::Done),
            (true, Some("agents".to_owned()))
        );
        assert_eq!(
            view_after(None, RoleStep::NotShown),
            (false, None),
            "metrics otherwise"
        );
    }

    #[test]
    fn a_chosen_view_stays_through_the_role_step() {
        for (view, agents) in [("metrics", false), ("agents", true)] {
            let after = view_after(Some(view), RoleStep::Done);
            assert_eq!(after, (agents, Some(view.to_owned())));
        }
    }

    #[test]
    fn a_worktree_lane_wears_its_main_checkouts_colors() {
        let lane = "/w/repo.lucid-worktrees/api-1";
        let suit = |t: Theme| theme_palette(t).suit();
        let ctx = Context::default();
        let keep = |agents: Json| {
            let doc = serde_json::json!({ "v": 1, "agents": agents }).to_string();
            ctx.data_mut(|d| d.insert_persisted(Id::unique(store::AGENTS_KEY), doc));
        };
        let main = serde_json::json!({ "path": "/w/repo", "theme": "orchid" });
        keep(serde_json::json!([main]));
        assert_eq!(suit_of(&ctx, lane), suit(Theme::Orchid));
        // A record of its own comes first.
        keep(serde_json::json!([main, { "path": lane, "theme": "solar" }]));
        assert_eq!(suit_of(&ctx, lane), suit(Theme::Solar));
        // Without any record: the main checkout's default theme.
        keep(serde_json::json!([]));
        assert_eq!(suit_of(&ctx, lane), suit(store::default_theme("/w/repo")));
        assert_eq!(suit_of(&ctx, ""), suit(Theme::Lucid));
    }

    /// Whether the rail's one idle Agent glances within two minutes in performance mode `mode`.
    fn glances_in(mode: &str) -> bool {
        use crate::areas::lucid_art::Doing;
        use crate::areas::{MemPrefs, NoEngine, Requests};
        let prefs = MemPrefs::from_entries([("lucid.perfMode".to_owned(), mode.to_owned())].into());
        let doc = r#"{"v":1,"agents":[{"path":"/w/a","theme":"lucid"}]}"#;
        let rail = Agents {
            loaded: true,
            shown: true,
            doc: store::load_doc(Some(doc)),
            ..Agents::default()
        };
        let palette = lucid_ui_kit::theme::palette("lucid-dark").expect("theme");
        let mut h = egui_kittest::Harness::builder()
            .with_step_dt(0.25)
            .build_ui_state(
                |ui, (rail, seen): &mut (Agents, bool)| {
                    if !lucid_ui_kit::look::enabled(ui.ctx()) {
                        // The fonts are there from the next frame on.
                        lucid_ui_kit::theme::apply(ui.ctx(), palette);
                        // The harness starts with reduced motion.
                        ui.ctx().all_styles_mut(|s| s.animation_time = 0.1);
                        return;
                    }
                    let requests = Requests::default();
                    let ctx = AreaCtx::new(palette, &requests, &NoEngine).with_prefs(&prefs);
                    rail.ui(ui, &ctx, None);
                    let now = ui.input(|i| i.time);
                    let doing = rail.motion.doing("/w/a", art::ArtState::Idle, None, now);
                    *seen |= matches!(doing, Doing::Glance(_));
                },
                (rail, false),
            );
        h.run_steps(480);
        h.state().1
    }

    #[test]
    fn glances_need_the_full_performance_tier() {
        assert!(glances_in("full"));
        assert!(glances_in("cinematic"), "full outside Visualize");
        assert!(!glances_in("reduced"));
        assert!(!glances_in("minimal"));
    }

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
        let moved = r#"{"ok":true,"data":{"current":"/w/a/"}}"#;
        assert_eq!(
            activate_outcome(moved, Activate::Takeover, "/w/a"),
            Ok(None)
        );
        // Another folder where paths are case-sensitive; the same one on a Windows drive.
        let other = r#"{"ok":true,"data":{"current":"/W/A"}}"#;
        assert_eq!(
            activate_outcome(other, Activate::Takeover, "/w/a"),
            Err(String::new())
        );
        let drive = r#"{"ok":true,"data":{"current":"C:/W/A/"}}"#;
        assert_eq!(
            activate_outcome(drive, Activate::Takeover, "c:\\w\\a"),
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
