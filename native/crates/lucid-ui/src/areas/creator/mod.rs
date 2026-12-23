// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `creator` area: the Creator Studio overlay (`desktop/renderer/creator_studio.ts` and the
//! Studio part of `app.ts`). The engine owns the registry, the CUI verdicts and every declaration;
//! this area shows its answers and holds no policy and no secret.
//!
//! Differences from the Electron app are listed in `PORTING.md`.

mod gate;
mod integrations;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Frame, Label, RichText, ScrollArea, Stroke, Ui};
use lucid_api::creator::CreatorStudioView;
use serde_json::Value;

pub use gate::BuildGate;
use integrations::Lockdown;

use super::{Area, AreaCtx, AreaId, EngineCall, EngineError};

/// `creator_studio.ts` `creatorStudioHtml(null)`.
const UNREADABLE: &str = "Creator Studio could not read its registry. Nothing is configured behind \
                          your back; try Refresh.";
const CUI_ON: &str = "CUI lockdown is on. Only on-device tools, DGX enclave hosts, and \
                      CUI-authorized services (AskSage) may receive prompts, media, drawings, or \
                      documents; every other provider is refused. Public package and model \
                      downloads through the supply-chain pipeline carry no user content and are \
                      not blocked.";
const CUI_OFF: &str = "CUI lockdown is off. A provider marked cloud receives whatever you send \
                       it. Turn on CUI lockdown in Settings to restrict Creator to on-device and \
                       DGX enclave services.";
/// Height the overlay keeps for its Close button, the heading, the tabs and the banner.
const OVERLAY_CHROME: f32 = 260.0;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(CreatorArea::default())
}

/// The Creator Studio overlay.
#[derive(Default)]
pub struct CreatorArea {
    /// The last registry; `None` before the first answer and after a failed read.
    view: Option<CreatorStudioView>,
    /// The last read failed.
    unreadable: bool,
    /// Number of the newest registry read: an older answer is dropped.
    run: u64,
    inbox: Arc<Mutex<Vec<Landed>>>,
    /// Frame the studio was last drawn in, to see that it was reopened.
    drawn: Option<u64>,
}

impl fmt::Debug for CreatorArea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatorArea")
            .field("providers", &self.view.as_ref().map(|v| v.providers.len()))
            .field("unreadable", &self.unreadable)
            .field("run", &self.run)
            .finish_non_exhaustive()
    }
}

/// An engine answer waiting for the UI thread.
enum Landed {
    /// `GET /api/creator/registry` of read number `run`.
    Registry(u64, Option<Box<CreatorStudioView>>),
}

/// The `data` of an `{ok: true, data}` envelope.
fn envelope_data(reply: Result<String, EngineError>) -> Option<Value> {
    let mut j = lucid_api::parse_json(&reply.ok()?).ok()?;
    (j["ok"] == Value::Bool(true)).then(|| j["data"].take())
}

impl CreatorArea {
    /// Calls the engine and queues what `landed` makes of the answer for the UI thread.
    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        landed: impl FnOnce(Result<String, EngineError>) -> Landed + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |reply| {
                let landed = landed(reply);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(landed);
            }),
        );
    }

    /// Reads the registry again (`renderCreatorStudio`). The old rows stay until it answers.
    fn load(&mut self, ctx: &AreaCtx<'_>) {
        self.run += 1;
        let run = self.run;
        self.call(
            ctx,
            EngineCall::get("/api/creator/registry"),
            move |reply| {
                let view = envelope_data(reply)
                    .and_then(|data| serde_json::from_value(data).ok())
                    .map(Box::new);
                Landed::Registry(run, view)
            },
        );
    }

    fn drain(&mut self) {
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for l in landed {
            match l {
                Landed::Registry(run, view) if run == self.run => {
                    self.unreadable = view.is_none();
                    self.view = view.map(|v| *v);
                }
                Landed::Registry(..) => {}
            }
        }
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(view) = &self.view {
            integrations::show(ui, ctx, view);
        } else if self.unreadable {
            ui.add(Label::new(UNREADABLE).wrap());
        } else {
            ui.add(Label::new("Reading the Creator registry\u{2026}").wrap());
        }
    }
}

/// The lockdown banner under the tabs (`cuiBannerHtml`); nothing when the engine did not say.
fn cui_banner(ui: &mut Ui, ctx: &AreaCtx<'_>, lockdown: Lockdown) {
    let (text, token) = match lockdown {
        Lockdown::On => (CUI_ON, "amber"),
        Lockdown::Off => (CUI_OFF, "txt-3"),
    };
    let color = ctx
        .palette()
        .color(token)
        .unwrap_or_else(|| ui.visuals().warn_fg_color);
    Frame::new()
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.5)))
        .corner_radius(8)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(text).color(color)).wrap());
        });
}

impl Area for CreatorArea {
    fn id(&self) -> AreaId {
        AreaId::Creator
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        // Every opening of the studio reads the registry again, as `openCreatorStudio` does.
        let frame = ui.ctx().cumulative_frame_nr();
        if self.drawn.is_none_or(|last| frame > last + 1) {
            self.load(ctx);
        }
        self.drawn = Some(frame);
        self.drain();

        ui.horizontal(|ui| {
            ui.heading(AreaId::Creator.title());
            ui.label(RichText::new("integrations & library").weak());
        });
        // The tab strip lists only ported tabs. Pressing a tab reads again, as in Electron.
        if ui.selectable_label(true, "Integrations").clicked() {
            self.load(ctx);
        }
        // No banner from an engine that did not say, rather than a guess.
        if let Some(view) = self.view.as_ref().filter(|v| v.cui.is_some()) {
            cui_banner(ui, ctx, Lockdown::of(view));
        }
        ui.add_space(8.0);
        let height = (ui.ctx().content_rect().height() - OVERLAY_CHROME).max(240.0);
        ScrollArea::vertical()
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                self.body(ui, ctx);
            });
    }

    fn background(&mut self, _ctx: &AreaCtx<'_>) {
        self.drain();
    }
}
