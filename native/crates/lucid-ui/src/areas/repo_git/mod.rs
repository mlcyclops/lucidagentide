// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `repo_git` area (repository, git and sessions). Ported so far: the workspace bar, the
//! title bar repo chip with its details card (`desktop/renderer/repo_chip.ts`) and the session
//! list (`desktop/renderer/app.ts` `renderSessions`). See `PORTING.md`.

mod chip;
mod glyph;
mod repo;
mod sessions;
mod view;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::Ui;
use serde_json::Value;

use self::repo::RepoState;
use self::sessions::{Listing, model_names, reply_data};
use super::{Area, AreaCtx, AreaId, EngineCall, ShellEvent};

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
    names: HashMap<String, String>,
    focused: bool,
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
            names: HashMap::new(),
            focused: true,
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

    fn load(&mut self, ctx: &AreaCtx<'_>) {
        if std::mem::replace(&mut lock(&self.inbox).listing, true) {
            return;
        }
        let spokes = ctx.prefs().get(SPOKES_KEY).as_deref() == Some("1");
        let path = if spokes {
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
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            EngineCall::get("/api/session/busy"),
            Box::new(move |r| {
                if let Some(data) = r.ok().as_deref().and_then(reply_data) {
                    lock(&inbox).main = Some(data);
                }
            }),
        );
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
        let (now, focused) = ui.input(|i| (i.time, i.focused));
        if focused && !self.focused {
            self.polled_at = None;
        }
        self.focused = focused;
        // While the engine starts, keep the skeleton (or the cache) instead of an error.
        let wait = if ctx.engine().is_running() {
            if self.polled_at.is_none_or(|at| now - at >= POLL_S) {
                self.polled_at = Some(now);
                self.load(ctx);
            }
            POLL_S - (now - self.polled_at.unwrap_or(now))
        } else {
            WAIT_S
        };
        ui.ctx()
            .request_repaint_after(Duration::from_secs_f64(wait.max(0.0)));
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
        let bar = self.repo.bar();
        if view::workspace_bar(ui, ctx.palette(), &bar) {
            ctx.open(AreaId::Settings);
            ctx.raise(ShellEvent::SettingsTarget("workspace"));
            ui.ctx().request_repaint();
        }
        if bar != view::Bar::Hidden {
            ui.add_space(10.0);
        }
        let now_ms = self.now_ms.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
        });
        let state = match &self.list {
            Some(list) => view::State::Ready {
                list,
                active: self.active(list),
                names: &self.names,
                now_ms,
            },
            None if self.failed => view::State::Failed,
            None => view::State::Loading,
        };
        view::draw(ui, ctx.palette(), state);
    }

    fn titlebar_chip_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.repo.poll_repo(ui, ctx);
        self.chip.ui(ui, ctx, self.repo.context());
    }

    fn on_event(&mut self, event: &ShellEvent, _ctx: &AreaCtx<'_>) {
        match event {
            ShellEvent::WorkspaceOpened(_) => {
                self.refresh();
                self.repo.switched();
            }
            ShellEvent::TurnEnded => {
                self.refresh();
                self.repo.refresh();
            }
            ShellEvent::SettingsTarget(_) => {}
        }
    }
}
