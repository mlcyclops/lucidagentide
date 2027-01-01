// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the workspace bar and the repo chip know: `loadWorkspace` (`desktop/renderer/app.ts`) and
//! `refreshTitlebarRepo` (`desktop/renderer/repo_chip.ts`), asked again every 15 s while visible.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use egui::Ui;
use lucid_api::workspace::{RepoContext, WorkspaceInfo};
use serde_json::Value;

use super::sessions::reply_data;
use super::view::WsBar;
use crate::areas::seen::Seen;
use crate::areas::{AreaCtx, EngineCall};
use crate::repo_chip::{ChipVariant, chip_parts, hosted_repo, push_label};

/// The workspace cache, under the renderer's `localStorage` key (`swr_cache.ts`).
const CACHE_KEY: &str = "lucid.workspace";
/// `POLL_MS` in `repo_chip.ts`.
const POLL_S: f64 = 15.0;
/// How often a starting engine is checked.
const WAIT_S: f64 = 1.0;

#[derive(Debug, Default)]
struct Slot {
    busy: bool,
    answer: Option<Answer>,
}

/// How a request ended.
#[derive(Debug)]
enum Answer {
    /// The reply's `data`.
    Data(Value),
    Failed,
}

fn lock(slot: &Mutex<Slot>) -> MutexGuard<'_, Slot> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One GET route, asked again every [`POLL_S`] while the window is visible, or only until it answered.
#[derive(Debug)]
struct Feed {
    path: &'static str,
    /// What it answers changes only with an event the caller hears of, which refreshes it.
    once: bool,
    /// The last answer had data.
    known: bool,
    /// Replaced on refresh, so a late reply to an older request lands in the dropped one.
    slot: Arc<Mutex<Slot>>,
    /// Frame time of the last request; `None` asks on the next frame.
    asked_at: Option<f64>,
}

impl Feed {
    fn new(path: &'static str) -> Self {
        Self {
            path,
            once: false,
            known: false,
            slot: Arc::default(),
            asked_at: None,
        }
    }

    fn refresh(&mut self) {
        self.slot = Arc::default();
        self.asked_at = None;
        self.known = false;
    }

    /// Asks when due and hands out a reply once.
    fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Option<Answer> {
        if !ctx.engine().is_running() {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(WAIT_S));
        } else if !(self.once && self.known) && Seen::of(ui).due(ui, self.asked_at, POLL_S) {
            self.asked_at = Some(ui.input(|i| i.time));
            self.ask(ctx);
        }
        let answer = lock(&self.slot).answer.take();
        if let Some(a) = &answer {
            self.known = matches!(a, Answer::Data(_));
        }
        answer
    }

    fn ask(&self, ctx: &AreaCtx<'_>) {
        if std::mem::replace(&mut lock(&self.slot).busy, true) {
            return;
        }
        let slot = Arc::clone(&self.slot);
        ctx.engine().call(
            EngineCall::get(self.path),
            Box::new(move |r| {
                let answer = r
                    .ok()
                    .as_deref()
                    .and_then(reply_data)
                    .map_or(Answer::Failed, Answer::Data);
                let mut s = lock(&slot);
                s.busy = false;
                s.answer = Some(answer);
            }),
        );
    }
}

/// A path as `renderWorkspaceBar` compares it: one kind of separator, no trailing one, no case.
fn comparable(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        let c = if c == '\\' { '/' } else { c };
        if !(c == '/' && out.ends_with('/')) {
            out.extend(c.to_lowercase());
        }
    }
    if out.ends_with('/') {
        out.pop();
    }
    out
}

/// The live workspace.
#[derive(Debug)]
enum Live {
    Waiting,
    /// The first load failed.
    Failed,
    Known(WorkspaceInfo),
}

/// The workspace and the repo Main works in.
#[derive(Debug)]
pub(super) struct RepoState {
    workspace: Feed,
    repo: Feed,
    live: Live,
    /// The last run's answer, painted until the live one arrives (`bootWorkspace`).
    boot: Option<WorkspaceInfo>,
    cache_read: bool,
    /// The JSON last written to the cache, so an unchanged reply is not written again.
    cached: Option<String>,
    context: Option<RepoContext>,
}

impl Default for RepoState {
    fn default() -> Self {
        Self {
            workspace: Feed {
                once: true,
                ..Feed::new("/api/workspace")
            },
            repo: Feed::new("/api/repo/context"),
            live: Live::Waiting,
            boot: None,
            cache_read: false,
            cached: None,
            context: None,
        }
    }
}

impl RepoState {
    /// The repo Main works in, for the chip and the bar.
    pub(super) fn context(&self) -> Option<&RepoContext> {
        self.context.as_ref()
    }

    /// Keeps the repo context fresh; the title bar calls this every frame.
    pub(super) fn poll_repo(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        // A failed read hides the chip, as `repoContext().catch(() => null)` does.
        if let Some(answer) = self.repo.poll(ui, ctx) {
            self.context = match answer {
                Answer::Data(data) => serde_json::from_value(data).ok(),
                Answer::Failed => None,
            };
        }
    }

    /// Keeps the workspace fresh, painting the cached one first; only the drawn panel calls this.
    pub(super) fn poll_workspace(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if !std::mem::replace(&mut self.cache_read, true) {
            self.cached = ctx.prefs().get(CACHE_KEY);
            self.boot = self
                .cached
                .as_deref()
                .and_then(|raw| serde_json::from_str::<WorkspaceInfo>(raw).ok())
                .filter(|w| !w.current.is_empty() && !w.name.is_empty());
        }
        let Some(answer) = self.workspace.poll(ui, ctx) else {
            return;
        };
        let live = match answer {
            Answer::Data(data) => {
                let raw = data.to_string();
                serde_json::from_value::<WorkspaceInfo>(data)
                    .ok()
                    .map(|w| (w, raw))
            }
            Answer::Failed => None,
        };
        if let Some((w, raw)) = live {
            if self.cached.as_deref() != Some(&raw) {
                // Best effort, as `cacheSet`: a missing store only costs the instant paint.
                let _ = ctx.prefs().set(CACHE_KEY, &raw);
                self.cached = Some(raw);
            }
            self.live = Live::Known(w);
        } else if !matches!(self.live, Live::Known(_)) {
            // A failed refresh keeps a live answer; a failed first load drops the cached one.
            self.live = Live::Failed;
        }
    }

    /// Asks both routes again on the next frame.
    pub(super) fn refresh(&mut self) {
        self.workspace.refresh();
        self.repo.refresh();
    }

    /// The workspace changed: the old folder's repo must not linger under the new name.
    pub(super) fn switched(&mut self) {
        self.context = None;
        self.refresh();
    }

    /// What the workspace bar shows (`renderWorkspaceBar`).
    pub(super) fn bar(&self) -> WsBar {
        let workspace = match &self.live {
            Live::Known(w) => w,
            Live::Failed => return WsBar::Hidden,
            Live::Waiting => match &self.boot {
                Some(w) => w,
                None => return WsBar::Loading,
            },
        };
        let repo = hosted_repo(self.context()).map(|view| {
            let left = if comparable(&view.root) == comparable(&workspace.current) {
                if view.branch.is_empty() {
                    view.head.clone()
                } else {
                    view.branch.clone()
                }
            } else {
                let parts = chip_parts(view, ChipVariant::Compact);
                [parts.name, parts.branch]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" \u{b7} ")
            };
            (left, push_label(view))
        });
        WsBar::Ready {
            name: workspace.name.clone(),
            repo,
        }
    }
}
