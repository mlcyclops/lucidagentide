// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `repo_git` area (repository, git and sessions). Ported so far: the workspace bar, the
//! title bar repo chip with its details card (`desktop/renderer/repo_chip.ts`), the session list
//! (`desktop/renderer/app.ts` `renderSessions`), searching it, opening a session, starting a new
//! one, archiving, restoring and deleting, the Archived and ingest groups, history export and
//! import, the auto-archive rule, and the `.agents` setup offer. See `PORTING.md`.

mod archive;
mod auto_archive;
mod chip;
mod glyph;
mod repo;
mod search;
pub(crate) mod sessions;
mod setup;
mod switch;
mod transfer;
mod view;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{Rect, Ui};
use lucid_api::sessions::Lanes;
use serde_json::Value;

use self::archive::Shelf;
use self::auto_archive::AutoArchive;
use self::repo::RepoState;
use self::search::Search;
use self::sessions::{Listing, model_names, reply_data};
use self::setup::SetupOffer;
use self::switch::Switcher;
use self::transfer::Transfer;
use super::fleet::MainMoved;
use super::seen::Seen;
use super::{Area, AreaCtx, AreaId, EngineCall, FloatingDialog, ShellEvent};
use crate::old_window::Returned;

/// The list cache, under the renderer's `localStorage` key (`swr_cache.ts`).
const CACHE_KEY: &str = "lucid.sessions";
/// The renderer's "show agent sessions" preference.
const SPOKES_KEY: &str = "lucid.sessions.spokes";
/// `adaptivePoll(15000, renderSessions)`.
const POLL_S: f64 = 15.0;
/// How often a starting engine is checked.
const WAIT_S: f64 = 1.0;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(RepoGitArea::default())
}

/// The list request got no usable answer.
#[derive(Debug)]
struct LoadFailed;

/// Replies not yet landed. A refresh replaces the whole inbox, so a late reply to an older
/// request lands in the dropped one.
#[derive(Debug, Default)]
struct Inbox {
    /// List requests without an answer.
    listing: bool,
    list: Option<Result<Value, LoadFailed>>,
    /// The `data` of `/api/session/busy`.
    main: Option<Value>,
    names: Option<HashMap<String, String>>,
}

fn lock(inbox: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    inbox.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether agent sessions are listed.
fn spokes(ctx: &AreaCtx<'_>) -> Lanes {
    if ctx.prefs().get(SPOKES_KEY).as_deref() == Some("1") {
        Lanes::WithLanes
    } else {
        Lanes::MainOnly
    }
}

/// The repository and sessions area.
#[derive(Debug)]
pub struct RepoGitArea {
    /// The workspace and the repo Main works in.
    repo: RepoState,
    /// The title bar chip and its details card.
    chip: chip::Chip,
    inbox: Arc<Mutex<Inbox>>,
    /// Frame time of the last load; `None` loads on the next frame.
    polled_at: Option<f64>,
    list: Option<Listing>,
    /// The cached JSON `list` came from, so an unchanged reply is not written again.
    cached: Option<String>,
    cache_read: bool,
    failed: bool,
    main_session: Option<String>,
    switcher: Switcher,
    setup: SetupOffer,
    search: Search,
    shelf: Shelf,
    transfer: Transfer,
    auto_archive: AutoArchive,
    names: HashMap<String, String>,
    seen: Seen,
    /// A fixed "now" in epoch milliseconds, for tests and stills.
    now_ms: Option<f64>,
}

impl Default for RepoGitArea {
    fn default() -> Self {
        Self {
            repo: RepoState::default(),
            chip: chip::Chip::default(),
            inbox: Arc::default(),
            polled_at: None,
            list: None,
            cached: None,
            cache_read: false,
            failed: false,
            main_session: None,
            switcher: Switcher::default(),
            setup: SetupOffer::default(),
            search: Search::default(),
            shelf: Shelf::default(),
            transfer: Transfer::default(),
            auto_archive: AutoArchive::default(),
            names: HashMap::new(),
            seen: Seen::Front,
            now_ms: None,
        }
    }
}

impl RepoGitArea {
    /// The area with "now" fixed at `now_ms` (epoch milliseconds), so row ages do not move.
    pub fn with_clock(now_ms: f64) -> Self {
        Self {
            now_ms: Some(now_ms),
            ..Self::default()
        }
    }

    /// Drops what is in flight and loads again on the next drawn frame. The painted rows stay.
    fn refresh(&mut self) {
        self.inbox = Arc::default();
        self.polled_at = None;
    }

    /// Paints the cached list before the engine answers (P-PERF.1).
    fn read_cache(&mut self, ctx: &AreaCtx<'_>) {
        if std::mem::replace(&mut self.cache_read, true) {
            return;
        }
        self.cached = ctx.prefs().get(CACHE_KEY);
        self.list = self
            .cached
            .as_deref()
            .and_then(|raw| serde_json::from_str(raw).ok())
            .and_then(|data| Listing::parse(&data));
    }

    /// Asks for the list, and with `main` for the session Main holds.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether a second read goes along"
    )]
    fn load(&mut self, ctx: &AreaCtx<'_>, main: bool) {
        if std::mem::replace(&mut lock(&self.inbox).listing, true) {
            return;
        }
        let spokes = spokes(ctx);
        // Each reload of the list also repeats a search that is on screen.
        self.search.send(spokes, ctx);
        let path = if spokes == Lanes::WithLanes {
            "/api/sessions?spokes=1"
        } else {
            "/api/sessions"
        };
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get(path),
            Box::new(move |r| {
                let data = r.ok().as_deref().and_then(reply_data).ok_or(LoadFailed);
                let mut i = lock(&inbox);
                i.listing = false;
                i.list = Some(data);
            }),
        );
        if main {
            let inbox = Arc::clone(&self.inbox);
            ctx.engine().call(
                EngineCall::get("/api/session/busy"),
                Box::new(move |r| {
                    if let Some(data) = r.ok().as_deref().and_then(reply_data) {
                        lock(&inbox).main = Some(data);
                    }
                }),
            );
        }
        if self.names.is_empty() {
            let inbox = Arc::clone(&self.inbox);
            ctx.engine().call(
                EngineCall::get("/api/config"),
                Box::new(move |r| {
                    if let Some(names) = r
                        .ok()
                        .as_deref()
                        .and_then(reply_data)
                        .as_ref()
                        .and_then(model_names)
                    {
                        lock(&inbox).names = Some(names);
                    }
                }),
            );
        }
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let (list, main, names) = {
            let mut i = lock(&self.inbox);
            (i.list.take(), i.main.take(), i.names.take())
        };
        if let Some(main) = main {
            let id = main.get("sessionId").and_then(Value::as_str);
            self.main_session = id.map(str::to_owned);
        }
        if let Some(names) = names {
            self.names = names;
        }
        let Some(data) = list else { return };
        let data = data.ok();
        let parsed = data.as_ref().and_then(Listing::parse);
        // A failed load keeps the painted list.
        self.failed = parsed.is_none();
        let (Some(parsed), Some(data)) = (parsed, data) else {
            return;
        };
        self.list = Some(parsed);
        let raw = data.to_string();
        if self.cached.as_deref() != Some(&raw) {
            // Best effort, as `cacheSet`: a full or missing store only costs the instant paint.
            let _ = ctx.prefs().set(CACHE_KEY, &raw);
            self.cached = Some(raw);
        }
    }

    /// Loads when due and schedules the next frame that could be.
    fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let seen = Seen::of(ui);
        if seen == Seen::Front && std::mem::replace(&mut self.seen, seen) != Seen::Front {
            self.polled_at = None;
        }
        self.seen = seen;
        // While the engine starts, keep the skeleton (or the cache) instead of an error.
        if !ctx.engine().is_running() {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(WAIT_S));
        } else if seen.due(ui, self.polled_at, POLL_S) {
            // Which session Main holds changes with what `on_event` hears of, not by itself.
            let main = self.polled_at.is_none() || self.main_session.is_none();
            self.polled_at = Some(ui.input(|i| i.time));
            self.load(ctx, main);
        }
    }

    /// The Agents toggle: remembered, and both lists are asked again.
    fn toggle_spokes(&mut self, ctx: &AreaCtx<'_>) {
        let value = if spokes(ctx) == Lanes::WithLanes {
            "0"
        } else {
            "1"
        };
        // Best effort, as the renderer: a store that refuses keeps the old choice.
        let _ = ctx.prefs().set(SPOKES_KEY, value);
        // The counts belong to the other choice.
        if let Some(list) = &mut self.list {
            list.hidden_spokes = 0;
        }
        if let Some(Some(found)) = &mut self.search.answer {
            found.listing.hidden_spokes = 0;
        }
        self.refresh();
    }

    /// Every listing a row on screen can come from.
    fn known<'a>(
        list: Option<&'a Listing>,
        search: &'a Search,
        shelf: &'a Shelf,
    ) -> switch::Known<'a> {
        let archived = shelf.archived.as_ref().and_then(|a| a.as_ref().ok());
        [list, search.hits(), archived]
    }

    /// The row to highlight: Main's session when listed, else the newest (the first).
    fn active<'a>(&'a self, list: &'a Listing) -> Option<&'a str> {
        let main = self.main_session.as_deref();
        list.rows
            .iter()
            .find(|r| Some(r.id.as_str()) == main)
            .or_else(|| list.rows.first())
            .map(|r| r.id.as_str())
    }
}

impl Area for RepoGitArea {
    fn id(&self) -> AreaId {
        AreaId::RepoGit
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.read_cache(ctx);
        self.poll(ui, ctx);
        self.land(ctx);
        self.repo.poll_repo(ui, ctx);
        self.repo.poll_workspace(ui, ctx);
        let ws_bar = self.repo.bar();
        if view::workspace_bar(ui, ctx.palette(), &ws_bar) {
            ctx.open(AreaId::Settings);
            ctx.raise(ShellEvent::SettingsTarget("workspace"));
            ui.ctx().request_repaint();
        }
        if ws_bar != view::WsBar::Hidden {
            // `.ws-bar` margin and `.side-head` padding.
            ui.add_space(2.0 + 13.0);
        }
        let now_ms = self.now_ms.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
        });
        let show_spokes = spokes(ctx);
        self.search.tick(ui, show_spokes, ctx);
        // Lent to the view while `state` borrows the rest of the area.
        let mut text = std::mem::take(&mut self.search.text);
        let state = if self.search.query.is_empty() {
            None
        } else {
            // Until the first answer, the list stays.
            self.search.answer.as_ref().map(|answer| match answer {
                Some(found) => view::State::Found {
                    found,
                    query: &self.search.query,
                    names: &self.names,
                    now_ms,
                },
                None => view::State::SearchFailed,
            })
        };
        let state = state.unwrap_or_else(|| match &self.list {
            Some(list) => view::State::Ready {
                list,
                active: self.active(list),
                names: &self.names,
                now_ms,
            },
            None if self.failed => view::State::Failed,
            None => view::State::Loading,
        });
        let hidden = match &state {
            view::State::Found { found, .. } => found.listing.hidden_spokes,
            _ => self.list.as_ref().map_or(0, |l| l.hidden_spokes),
        };
        let bar = view::Bar {
            text: &mut text,
            spokes: show_spokes,
            hidden,
        };
        let groups = view::Groups {
            ingest_open: self.shelf.ingest_open,
            archived_open: self.shelf.archived_open,
            archived: self.shelf.archived.as_ref(),
        };
        let act = view::draw(ui, ctx.palette(), bar, state, groups);
        self.search.text = text;
        match act {
            Some(view::Act::Open(id)) => {
                let known = Self::known(self.list.as_ref(), &self.search, &self.shelf);
                self.switcher.click(&id, known, ctx);
            }
            Some(view::Act::New) => self.switcher.new_session(ctx),
            Some(view::Act::Typed) => {
                self.search.typed(ui.input(|i| i.time));
                ui.ctx().request_repaint();
            }
            Some(view::Act::Archive(id)) => self.shelf.archive(&id, ctx),
            Some(view::Act::Restore(id)) => self.shelf.restore(&id, ctx),
            Some(view::Act::Delete(id)) => {
                let known = Self::known(self.list.as_ref(), &self.search, &self.shelf);
                let title = switch::row(known, &id).map_or("this session", |r| r.title.as_str());
                self.shelf.delete(&id, title, ctx);
            }
            Some(view::Act::ClearIngest) => self.shelf.clear_ingest(ctx),
            Some(view::Act::ToggleIngest) => {
                self.shelf.ingest_open = !self.shelf.ingest_open;
                ui.ctx().request_repaint();
            }
            Some(view::Act::ToggleArchived) => {
                self.shelf.toggle_archived();
                ui.ctx().request_repaint();
            }
            Some(view::Act::ToggleSpokes) => {
                self.toggle_spokes(ctx);
                ui.ctx().request_repaint();
            }
            Some(view::Act::History(at)) => {
                self.transfer.toggle_menu(at);
                ui.ctx().request_repaint();
            }
            Some(view::Act::ArchiveRule(at)) => self.auto_archive.toggle(at, ctx),
            None => {}
        }
        self.transfer.ui(ui, ctx);
        self.auto_archive.ui(ui, ctx, now_ms);
    }

    /// A switch finishes even after the user moved to another screen.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        let known = Self::known(self.list.as_ref(), &self.search, &self.shelf);
        let mut reload = self.switcher.land(known, ctx);
        if let Some(switch::Landed(main)) = self.switcher.take_landed() {
            self.main_session = main;
        }
        reload |= self.shelf.land(ctx);
        reload |= self.transfer.land(ctx);
        reload |= self.auto_archive.land(ctx);
        self.setup.land(ctx);
        if reload {
            self.refresh();
        }
        if let Some(list) = &self.list {
            self.shelf.follow(list.archived, ctx);
        }
    }

    // One dialog slot: a session switch in progress goes first, then the import result; the setup
    // offer waits for both.
    fn wants_float(&mut self, _ctx: &AreaCtx<'_>) -> bool {
        let offer = self.setup.wants_dialog();
        self.switcher.has_dialog() || self.transfer.has_dialog() || offer
    }

    fn floating_rect(&mut self, window: Rect, _ctx: &AreaCtx<'_>) -> Option<Rect> {
        self.switcher
            .rect(window)
            .or_else(|| self.transfer.rect(window))
            .or_else(|| self.setup.rect(window))
    }

    fn floating_dialog(&mut self) -> Option<FloatingDialog> {
        if let Some(title) = self
            .switcher
            .title()
            .or_else(|| self.transfer.title().map(str::to_owned))
        {
            return Some(FloatingDialog {
                title,
                modal: false,
            });
        }
        Some(FloatingDialog {
            title: self.setup.title()?.to_owned(),
            modal: true,
        })
    }

    fn floating_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        if self.switcher.has_dialog() {
            self.switcher.dialog_ui(ui, ctx)
        } else if self.transfer.has_dialog() {
            self.transfer.dialog_ui(ui)
        } else {
            self.setup.dialog_ui(ui, ctx)
        }
    }

    fn titlebar_chip_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.repo.poll_repo(ui, ctx);
        self.chip.ui(ui, ctx, self.repo.context());
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if event.get() == Some(&crate::areas::palette::NewSession) {
            self.switcher.new_session(ctx);
        }
        // Main may have moved without a folder being opened here.
        if event.get::<Returned>().is_some() || event.get::<MainMoved>().is_some() {
            self.refresh();
            self.repo.refresh();
        }
        match event {
            ShellEvent::SessionSwitching => self.switcher.on_switching(ctx),
            ShellEvent::SessionOpened { .. } | ShellEvent::SessionReset => {
                self.switcher.on_switch_over();
                self.refresh();
            }
            ShellEvent::SessionKept => self.switcher.on_switch_over(),
            ShellEvent::WorkspaceOpened(_) => {
                self.refresh();
                self.repo.switched();
                self.setup.ask(ctx);
            }
            ShellEvent::TurnEnded => {
                self.refresh();
                self.repo.refresh();
            }
            // Other areas handle these; neither the list nor the repo changes.
            _ => {}
        }
    }
}
