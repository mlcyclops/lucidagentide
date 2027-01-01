// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fake engine and harness shared by the history transfer and auto-archive tests.
#![allow(
    dead_code,
    reason = "four test binaries share this module, none uses all of it"
)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::repo_git::RepoGitArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, FakeDialogs, FileDialogs,
    Requests, ShellEvent,
};
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::ToastStack;

pub(crate) const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
pub(crate) const NOW: f64 = 1_791_468_000_000.0;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn row(id: &str, title: &str, extra: &str) -> String {
    let at = NOW - 7_200_000.0;
    format!(
        r#"{{"id":"{id}","title":"{title}","model":"anthropic/claude-opus-5-5","updatedAt":{at},"turns":4{extra}}}"#
    )
}

struct Held(EngineReply);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

/// What the fake engine holds: the `data` it answers per path. A path without one fails.
#[derive(Debug)]
pub(crate) struct World {
    pub(crate) chats: Vec<String>,
    pub(crate) data: HashMap<&'static str, String>,
    /// Keep the replies of this path instead of answering.
    pub(crate) hold: Option<&'static str>,
    held: Vec<Held>,
    pub(crate) calls: Vec<(String, String)>,
}

impl Default for World {
    fn default() -> Self {
        Self {
            chats: vec![row("a", "Fix the flaky login test", "")],
            data: HashMap::new(),
            hold: None,
            held: Vec::new(),
            calls: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Fake(pub(crate) Arc<Mutex<World>>);

impl Fake {
    pub(crate) fn set(&self, path: &'static str, data: &str) {
        lock(&self.0).data.insert(path, data.to_owned());
    }

    /// The bodies sent to `path`.
    pub(crate) fn sent(&self, path: &str) -> Vec<String> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b.clone())
            .collect()
    }

    /// Answers the held calls.
    pub(crate) fn release(&self, data: &str) {
        let held = {
            let mut w = lock(&self.0);
            w.hold = None;
            std::mem::take(&mut w.held)
        };
        for reply in held {
            (reply.0)(Ok(format!(r#"{{"ok":true,"data":{data}}}"#)));
        }
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let path = call.path.clone();
        let mut w = lock(&self.0);
        w.calls.push((path.clone(), call.body.unwrap_or_default()));
        if w.hold == Some(path.as_str()) {
            w.held.push(Held(reply));
            return;
        }
        let data = if path == "/api/sessions" {
            Some(format!(
                r#"{{"sessions":[{}],"ingest":[],"archived":0}}"#,
                w.chats.join(",")
            ))
        } else {
            w.data.get(path.as_str()).cloned()
        };
        drop(w);
        reply(
            data.map(|d| format!(r#"{{"ok":true,"data":{d}}}"#))
                .ok_or_else(|| EngineError::Failed("HTTP 500".into())),
        );
    }

    fn is_running(&self) -> bool {
        true
    }
}

pub(crate) struct State {
    area: RepoGitArea,
    requests: Requests,
    toasts: ToastStack,
    pub(crate) dialogs: FakeDialogs,
    pub(crate) engine: Fake,
    palette: &'static Palette,
    /// The user left for another screen: the area is not drawn.
    pub(crate) hidden: bool,
    /// The area asked for the shell's dialog slot on the last frame.
    pub(crate) floated: bool,
    /// Toasts wait undrawn and do not age.
    pub(crate) hold_toasts: bool,
}

impl State {
    /// Tells the area what the shell does after another folder was opened.
    pub(crate) fn folder_opened(&mut self, path: &str) {
        let ctx = AreaCtx::new(self.palette, &self.requests, &self.engine);
        self.area
            .on_event(&ShellEvent::WorkspaceOpened(path.into()), &ctx);
    }

    /// The accessible name of the dialog in the slot, and whether it blocks the window.
    pub(crate) fn dialog_name(&mut self) -> Option<(String, bool)> {
        self.area.floating_dialog().map(|d| (d.title, d.modal))
    }
}

pub(crate) type Screen = Harness<'static, State>;

pub(crate) fn harness_at(engine: Fake, theme_id: &str, size: Vec2) -> Screen {
    let state = State {
        area: RepoGitArea::with_clock(NOW),
        requests: Requests::default(),
        toasts: ToastStack::default(),
        dialogs: FakeDialogs::default(),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
        hidden: false,
        floated: false,
        hold_toasts: false,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, s: &mut State| {
                theme::apply(ui.ctx(), s.palette);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
                s.area.background(&ctx);
                if !s.hidden {
                    egui::CentralPanel::default().show(ui, |ui| s.area.ui(ui, &ctx));
                }
                // The shell's dialog slot, as `Shell::draw_floating` draws it.
                let window = ui.ctx().content_rect();
                let slot = if s.area.wants_float(&ctx) {
                    s.area.floating_rect(window, &ctx)
                } else {
                    None
                };
                s.floated = slot.is_some();
                if let Some(rect) = slot {
                    egui::Area::new(egui::Id::unique("lucid-prompt"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(rect.min)
                        .show(ui.ctx(), |ui| {
                            let frame = egui::Frame::window(ui.style());
                            let inner = rect.size() - frame.total_margin().sum();
                            frame.show(ui, |ui| {
                                let max = egui::Rect::from_min_size(ui.cursor().min, inner);
                                ui.scope_builder(egui::UiBuilder::new().max_rect(max), |ui| {
                                    s.area.floating_ui(ui, &ctx)
                                });
                            });
                        });
                }
                for (ticket, dialog) in s.requests.take_dialogs() {
                    s.dialogs.open(ticket, dialog);
                }
                for (ticket, result) in s.dialogs.poll() {
                    s.requests.deliver_dialog(ticket, result);
                }
                for t in s.requests.take_toasts() {
                    s.toasts.push(t);
                }
                if !s.hold_toasts {
                    s.toasts.show(ui.ctx(), s.palette);
                }
            },
            state,
        );
    h.run_steps(4);
    h
}

pub(crate) fn harness(engine: Fake) -> Screen {
    harness_at(engine, "lucid-dark", WIDE)
}

pub(crate) fn has(h: &Screen, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

/// Steps until `done`: a history file is read on a worker thread.
pub(crate) fn settle(h: &mut Screen, done: impl Fn(&Screen) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        h.run_steps(1);
        if done(h) {
            break;
        }
        // Going on would draw, and compare, a screen that is not there yet.
        assert!(std::time::Instant::now() < end, "the screen never settled");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run_steps(4);
}

/// An import got as far as the engine or a result dialog.
pub(crate) fn import_landed(h: &Screen) -> bool {
    has(h, "Nothing imported") || !h.state().engine.sent("/api/sessions/import").is_empty()
}

pub(crate) fn click(h: &mut Screen, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(6);
}
