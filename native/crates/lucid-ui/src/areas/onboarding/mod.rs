// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `onboarding` area: the first-run chain (`app.ts` `runOnboarding`) and the CUI session
//! surfaces (`app.ts` ADR-0219: `DoD` consent banner, CUI/Search toggle, CUI banner).
//!
//! Both live over whatever area shows, so they are drawn from the title bar chip slot, which the
//! shell calls every frame. The guided tour that follows the chain is another unit's.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use egui::{Context, Id, Ui};
use serde_json::Value;

use super::providers::picker::reply_data;
use super::{Area, AreaCtx, AreaId, EngineCall, ShellEvent};

pub mod cui;
pub mod first_run;

/// Replies from engine callbacks, read on the next frame.
type Inbox<T> = Arc<Mutex<Vec<(T, Result<Value, String>)>>>;

/// Calls the engine and queues the reply under `tag`. `keep` cuts the reply down to what the
/// reader needs before it is stored. An engine that replies later repaints (the [`super::Engine`]
/// contract).
fn send<T: Send + 'static>(
    ctx: &AreaCtx<'_>,
    inbox: &Inbox<T>,
    tag: T,
    call: EngineCall,
    keep: fn(Value) -> Value,
) {
    let inbox = Arc::clone(inbox);
    ctx.engine().call(
        call,
        Box::new(move |r| {
            let r = reply_data(r).map(keep).map_err(|e| e.to_string());
            inbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((tag, r));
        }),
    );
}

fn take<T>(inbox: &Inbox<T>) -> Vec<(T, Result<Value, String>)> {
    std::mem::take(&mut *inbox.lock().unwrap_or_else(PoisonError::into_inner))
}

fn keep_all(v: Value) -> Value {
    v
}

/// An unanswered call counts as failed after this long.
const ANSWER_WITHIN: f64 = 30.0;
/// A first read that is still out after this long leaves its state in doubt.
const DOUBT_AFTER: f64 = 1.0;

/// Where every dialog of this area stands: one that takes the place of another takes no input at first.
fn place() -> Id {
    Id::unique("lucid-onboarding-place")
}

/// Asks for a frame at the egui time `at`. A request holds for one frame only, so ask in each.
fn wake_at(egui: &Context, at: f64) {
    let left = (at - egui.input(|i| i.time)).max(0.0);
    egui.request_repaint_after(Duration::from_secs_f64(left));
}

/// When a read is due again: soon after a failure, then slower, and when no answer came at all.
#[derive(Debug, Default)]
struct Repeat {
    /// The number of the newest call.
    latest: u64,
    /// Reads since the last answer.
    tries: u32,
    at: Option<f64>,
    doubt_at: f64,
    failed: bool,
}

impl Repeat {
    /// A read goes out; returns its number.
    fn start(&mut self, now: f64) -> u64 {
        if self.tries == 0 {
            self.doubt_at = now + DOUBT_AFTER;
        }
        self.tries += 1;
        self.latest += 1;
        self.at = Some(now + ANSWER_WITHIN);
        self.latest
    }

    /// 1, 2, 4 ... 60 seconds after the failure.
    fn failed(&mut self, now: f64) {
        self.failed = true;
        let wait = 1_u32 << self.tries.saturating_sub(1).min(6);
        self.at = Some(now + f64::from(wait.min(60)));
    }

    fn answered(&mut self) {
        self.tries = 0;
        self.at = None;
        self.failed = false;
    }

    fn due(&self, now: f64) -> bool {
        self.at.is_some_and(|at| now >= at)
    }

    /// The last read failed, or the first one takes long.
    fn in_doubt(&self, now: f64) -> bool {
        self.failed || (self.tries > 0 && now >= self.doubt_at)
    }

    /// Keeps the frames coming that this waits for.
    fn wake(&self, egui: &Context, now: f64) {
        if let Some(at) = self.at {
            wake_at(egui, at);
            if now < self.doubt_at {
                wake_at(egui, self.doubt_at);
            }
        }
    }
}

/// Whether one of this area's dialogs is up; an embedded web view must hide then.
pub fn modal_open(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::unique(cui::MODAL_FLAG)))
        .unwrap_or(false)
}

/// The onboarding area.
#[derive(Debug, Default)]
pub struct OnboardingArea {
    first_run: first_run::FirstRun,
    cui: cui::CuiSession,
}

impl Area for OnboardingArea {
    fn id(&self) -> AreaId {
        AreaId::Onboarding
    }

    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        super::not_ported_note(ui, "The guided tour");
    }

    fn titlebar_chip_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if !ctx.engine().is_running() {
            return;
        }
        self.cui.toggle_ui(ui, ctx);
        let egui = ui.ctx().clone();
        self.first_run.show(&egui, ctx, self.cui.modal_open());
        if self.first_run.take_lockdown_on() {
            self.cui.lockdown_turned_on();
        }
        // After the first run, so the consent banner lies on top.
        self.cui.dialogs(&egui, ctx);
        let open = self.first_run.modal_open() || self.cui.modal_open();
        egui.data_mut(|d| d.insert_temp(egui::Id::unique(cui::MODAL_FLAG), open));
    }

    fn on_event(&mut self, event: &ShellEvent, _ctx: &AreaCtx<'_>) {
        if matches!(
            event,
            ShellEvent::SessionOpened { .. } | ShellEvent::SessionReset
        ) {
            self.cui.session_changed();
        }
    }
}

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(OnboardingArea::default())
}
