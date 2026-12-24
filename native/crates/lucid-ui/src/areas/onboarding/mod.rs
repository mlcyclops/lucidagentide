// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `onboarding` area: the first-run chain (`app.ts` `runOnboarding`) and the CUI session
//! surfaces (`app.ts` ADR-0219: `DoD` consent banner, CUI/Search toggle, CUI banner).
//!
//! Both live over whatever area shows, so they are drawn from the title bar chip slot, which the
//! shell calls every frame. The guided tour that follows the chain is another unit's.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Context, Ui};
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
        self.first_run.show(&egui, ctx);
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
