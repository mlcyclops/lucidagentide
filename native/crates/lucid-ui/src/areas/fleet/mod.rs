// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `fleet` area: the Fleet grid dock (`desktop/renderer/fleet_grid.ts`).
//!
//! It polls `GET /api/fleet/status` every 2.5 s and `GET /api/fleet/boards` every 10 s, as
//! `refresh()` does, and draws the header HUD, the board tabs and one card per lane. The card and
//! header controls write through `actions`; board writes, minimize, groups and layouts live in
//! `dock`; the `shots` automations panel posts its own. Notes on what is kept, changed and left
//! out: `PORTING.md` in this folder.

mod actions;
pub(crate) use actions::{RiskBox, RiskPress, risk_dialog};
pub mod activate;
mod agents;
pub(crate) use agents::{Purpose, Theme, purpose_of, theme_palette};
pub(crate) mod allowed;
pub mod builder;
pub(crate) mod card_models;
mod dock;
mod headroom;
mod lane;
mod model;
pub(crate) mod policy;
mod review;
pub mod sched;
pub mod shots;
mod skin;
mod spawn;
pub(crate) use spawn::parse_spawn;
pub mod status;
mod view;
mod wire;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use egui::Ui;
use lucid_ui_kit::look::reduced_motion;

use super::providers::ModelsRefreshed;
use super::seen::Seen;
use super::settings::security::perf_tier::{PerfTier, tier_of};
use super::{Area, AreaCtx, AreaId, EngineCall, ShellEvent};
use model::boards::{BoardsView, EVERYTHING, find_board};
use wire::FleetStatus;

use crate::old_window::Returned;
use crate::shell::AtRisk;

/// `POLL_MS`: the status poll.
const POLL: Duration = Duration::from_millis(2500);
/// After this long (s) without the dock being drawn the lockdown rules are read again. Longer than
/// the slowest beat of a window behind another one, which draws it every four polls.
const RULES_OLD_S: f64 = 60.0;
/// `BOARDS_MS`: boards change rarely, so they are read less often.
const BOARDS_EVERY: Duration = Duration::from_secs(10);

/// Replies that landed since the last frame, written from the engine's reply callbacks.
#[derive(Debug, Default)]
struct Inbox {
    /// A status poll that answered `ok`.
    status: Option<(FleetStatus, f64)>,
    /// A status poll answered but failed (the fleet is offline).
    status_failed: bool,
    /// A boards read that answered `ok`.
    boards: Option<BoardsView>,
    status_pending: bool,
    boards_pending: bool,
}

/// What the grid shows, kept between frames.
#[derive(Debug, Default)]
struct Fleet {
    /// The last status that answered. An offline poll keeps it, as `refresh()` returns before
    /// touching the cards.
    last: Option<FleetStatus>,
    /// The latest poll failed: the header says "fleet offline".
    offline: bool,
    /// The last boards read that answered.
    boards: Option<BoardsView>,
    /// The board tab shown (`currentBoard`); [`EVERYTHING`] or a board id.
    current: String,
    /// The dock chrome, boards writes, groups and layout ([`dock`]).
    dock: dock::Dock,
    /// When each route was last asked, in `egui` input time (s).
    status_at: Option<f64>,
    boards_at: Option<f64>,
    /// The Goal panel's scheduled automations (opened from the header).
    automations: shots::automations::Automations,
    /// The Jobs sheet (scheduled jobs that wake a lane).
    jobs: sched::JobsSheet,
    /// The More menu's Agent Builder row was picked: the shell opens its side panel.
    builder_asked: bool,
    /// The New agent form.
    spawn: spawn::SpawnForm,
    /// The settings that decide which models the form and the cards offer.
    policy: policy::PolicyReads,
    /// The models a card can change to.
    card_models: card_models::CardModels,
    /// The card and header actions.
    acts: actions::Actions,
    /// Wall clock in epoch ms for the quiet chip and Check in; `None` reads the system clock.
    clock: Option<fn() -> f64>,
    /// Each lane card's transcript state.
    lanes: lane::Lanes,
    /// Spin-up walkers over starting lanes.
    spinups: activate::spinup::Spinups,
    /// When the area was last drawn, and in which pass, to tell a return from another area.
    drawn_at: Option<f64>,
    drawn_in: u64,
    /// The same by the computer's clock: frame time stands still while it sleeps.
    drawn_wall: Option<SystemTime>,
}

#[derive(Debug, Default)]
struct FleetArea {
    fleet: Fleet,
    inbox: Arc<Mutex<Inbox>>,
    /// The Agents rail (`agents_rail.ts`) at the right.
    agents: agents::Agents,
    review: review::Review,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl FleetArea {
    /// Asks each route whose interval has passed. Replies land in the inbox; the lock is never
    /// held across `call`, since an engine may answer synchronously.
    fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let now = ui.input(|i| i.time);
        // This window starts the staged prompts of its agents, so while one waits it reads on as in front.
        let staged = self
            .fleet
            .last
            .iter()
            .any(|s| s.lanes.iter().any(|l| !l.acts.queued.is_empty()));
        let seen = if staged { Seen::Front } else { Seen::of(ui) };
        let due = |at: Option<f64>, every: Duration| seen.due(ui, at, every.as_secs_f64());
        let (status_busy, boards_busy) = {
            let i = lock(&self.inbox);
            (i.status_pending, i.boards_pending)
        };
        if !boards_busy && due(self.fleet.boards_at, BOARDS_EVERY) {
            self.fleet.boards_at = Some(now);
            lock(&self.inbox).boards_pending = true;
            let inbox = Arc::clone(&self.inbox);
            ctx.engine().call(
                EngineCall::get("/api/fleet/boards"),
                Box::new(move |r| {
                    let mut i = lock(&inbox);
                    i.boards_pending = false;
                    // A failed read keeps the boards shown, as `loadBoards` does.
                    if let Some(b) = r.ok().as_deref().and_then(wire::parse_boards) {
                        i.boards = Some(b);
                    }
                }),
            );
        }
        // Deliberate: one status poll in flight at a time. The TS lets polls overlap and sorts
        // them by ask time (P-FLEET.DRAIN1); with no stream here, the newest answer is enough.
        if !status_busy && due(self.fleet.status_at, POLL) {
            self.fleet.status_at = Some(now);
            lock(&self.inbox).status_pending = true;
            let inbox = Arc::clone(&self.inbox);
            ctx.engine().call(
                EngineCall::get("/api/fleet/status"),
                Box::new(move |r| {
                    let mut i = lock(&inbox);
                    i.status_pending = false;
                    match r.ok().as_deref().and_then(wire::parse_status) {
                        // Arrival order wins: a success clears an older failure not yet landed.
                        Some(st) => {
                            i.status = Some((st, now));
                            i.status_failed = false;
                        }
                        None => i.status_failed = true,
                    }
                }),
            );
        }
    }

    /// Moves landed replies into the shown state.
    fn land(&mut self) {
        let mut i = lock(&self.inbox);
        if let Some(b) = i.boards.take() {
            // `setBoards`: a shown board that is gone (deleted elsewhere) falls back to Everything.
            if self.fleet.current != EVERYTHING
                && find_board(Some(&b), &self.fleet.current).is_none()
            {
                EVERYTHING.clone_into(&mut self.fleet.current);
            }
            self.fleet.boards = Some(b);
        }
        if let Some((mut st, asked)) = i.status.take() {
            self.fleet
                .acts
                .keep_drained(&mut st, asked, self.fleet.last.as_ref());
            self.fleet.lanes.status_landed(Some(asked));
            dock::status_landed(&mut self.fleet, &st.lanes);
            self.fleet.last = Some(st);
            self.fleet.offline = false;
        }
        if std::mem::take(&mut i.status_failed) {
            self.fleet.offline = true;
        }
    }
}

impl Area for FleetArea {
    fn id(&self) -> AreaId {
        AreaId::Fleet
    }

    fn at_risk(&self) -> Vec<AtRisk> {
        let name = |id: &str| {
            let lanes = self.fleet.last.iter().flat_map(|s| &s.lanes);
            let mut named = lanes.filter(|l| l.id == id).map(|l| l.name.clone());
            named.next().unwrap_or_default()
        };
        let drafts = self.fleet.lanes.unsent();
        let lanes = self.fleet.last.as_ref().map_or(&[][..], |s| &s.lanes);
        let staged = self.fleet.lanes.has_staged(lanes).then_some(AtRisk::Staged);
        drafts
            .map(|id| AtRisk::FleetAgent(name(id)))
            .chain(staged)
            .collect()
    }

    fn on_event(&mut self, event: &ShellEvent, _ctx: &AreaCtx<'_>) {
        if matches!(event, ShellEvent::FirstRoleChosen) {
            self.agents.adopt_first_run_default();
        }
        if matches!(
            event,
            ShellEvent::WorkspaceOpened(_) | ShellEvent::SessionOpened { .. }
        ) {
            self.agents.main_moved();
        }
        if event.get::<ModelsRefreshed>().is_some() {
            self.fleet.card_models.reread();
        }
        if event.get::<Returned>().is_some() || event.get::<MainMoved>().is_some() {
            self.agents.main_moved();
        }
        if event.get::<ShowDock>().is_some() {
            dock::show(&mut self.fleet);
        }
    }

    /// The Agents view of the window's right rail: the toggle in its head and, when it is on, the
    /// Agents in place of the metrics. It works with the Fleet panel closed too.
    fn metrics_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // An Activate can put its lane on a board before the panel was ever shown.
        dock::restore(&mut self.fleet, ctx);
        let now = ui.input(|i| i.time);
        let panel_polls = self
            .fleet
            .drawn_at
            .is_some_and(|t| now - t <= 2.0 * POLL.as_secs_f64());
        if self.agents.is_shown() && !panel_polls {
            self.poll(ui, ctx);
            self.land();
        }
        if self.fleet.offline {
            self.agents.lanes_loaded = agents::LanesLoaded::Yes;
        }
        self.agents.ui(ui, ctx, self.fleet.last.as_ref());
        if let Some(lane) = self.agents.take_reveal() {
            dock::reveal(&mut self.fleet, &lane, now);
            ctx.open(AreaId::Fleet);
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        dock::restore(&mut self.fleet, ctx);
        if self.fleet.current.is_empty() {
            EVERYTHING.clone_into(&mut self.fleet.current);
        }
        let now = ui.input(|i| i.time);
        // Back from another area: nothing polled meanwhile, so the last cards may be stale.
        // Electron builds the dock fresh and shows no cards until a poll answers; do the same.
        // Only when passes went by without it: a window that drew nothing at all for a while (covered,
        // or the computer asleep) keeps its cards, and the prompt being typed in one.
        let pass = ui.ctx().cumulative_pass_nr();
        let away = pass > std::mem::replace(&mut self.fleet.drawn_in, pass) + 1;
        let wall = SystemTime::now();
        let since = self.fleet.drawn_at.map_or(0.0, |t| now - t);
        let slept = policy::long_since(self.fleet.drawn_wall.replace(wall), wall, RULES_OLD_S);
        if away && since > 2.0 * POLL.as_secs_f64() {
            self.fleet.last = None;
            self.fleet.offline = false;
            self.fleet.status_at = None;
            // Lockdown and the providers may have changed there.
            self.fleet.policy.reset();
            self.fleet.card_models.reread();
        } else if since > RULES_OLD_S || slept {
            // Nor is it known what changed while nothing was drawn at all.
            self.fleet.policy.reset();
            self.fleet.card_models.reread();
        }
        self.fleet.drawn_at = Some(now);
        self.poll(ui, ctx);
        self.land();
        if self.fleet.spawn.opening() {
            self.fleet.policy.reset();
        }
        self.fleet.policy.pump(now, ctx);
        self.fleet.card_models.pump(now, ctx, &self.fleet.policy);
        if self.fleet.spawn.pump(now, ctx, &self.fleet.policy) {
            self.fleet.status_at = None;
        }
        if let Some(st) = &self.fleet.last {
            self.fleet.lanes.poll(ctx, st, now);
            if self.fleet.lanes.take_wake() {
                self.fleet.status_at = None;
            }
            self.fleet.spinups.sync(&st.lanes, now * 1000.0);
        }
        self.fleet.spinups.calm =
            reduced_motion(ui.ctx()) || tier_of(ctx.prefs()) == PerfTier::Minimal;
        if let Some(st) = self.fleet.last.as_ref().filter(|s| !s.restoring) {
            self.review
                .prune(st.lanes.iter().map(|l| l.id.as_str()), ctx);
        }
        // The review dialog takes Esc before the dock reads it as minimize.
        self.review.ui(ui, ctx);
        dock::land(&mut self.fleet, ctx);
        if dock::minimized(&self.fleet) {
            dock::pill(ui, &mut self.fleet);
        } else {
            view::draw(ui, ctx.palette(), &mut self.fleet);
        }
        let lanes = self.fleet.last.as_ref().map_or(&[][..], |s| &s.lanes);
        self.fleet.lanes.links_ui(ui, ctx, lanes);
        dock::apply(&mut self.fleet, ctx, now);
        let mut acts = std::mem::take(&mut self.fleet.acts);
        acts.run(&mut self.fleet, ctx, ui.ctx(), now);
        self.fleet.acts = acts;
        dock::remember(&mut self.fleet, ctx);
        crate::shell::signals::set_dock_pill(ui.ctx(), dock::minimized(&self.fleet));
        self.fleet.jobs.show(ui, ctx);
        self.fleet.automations.show(ui, ctx);
        if std::mem::take(&mut self.fleet.builder_asked) {
            ctx.open(AreaId::AgentBuilder);
        }
        // Preview opens one page today; the lane id goes along once it hosts one per agent.
        if shots::take_open_preview(ui.ctx()).is_some() {
            ctx.open(super::AreaId::Preview);
        }
    }
}

/// Main may work in another folder, on another session and model now: a takeover or a folder change
/// of the Agents rail went through.
#[derive(Debug, PartialEq, Eq)]
pub struct MainMoved;

/// The Fleet was asked for: a minimized dock comes back ([`model::dock::FleetButtonAction::RestoreGrid`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ShowDock;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(FleetArea::default())
}

/// Creates this area on a fixed wall clock (epoch ms), so ages it prints are reproducible.
pub fn area_at(clock: fn() -> f64) -> Box<dyn Area> {
    let mut a = FleetArea::default();
    a.fleet.clock = Some(clock);
    Box::new(a)
}
