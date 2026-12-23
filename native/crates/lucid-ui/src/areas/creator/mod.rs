// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `creator` area: the Creator Studio overlay (`desktop/renderer/creator_studio.ts` and the
//! Studio part of `app.ts`). The engine owns the registry, the CUI verdicts and every declaration;
//! this area shows its answers and holds no policy and no secret.
//!
//! Differences from the Electron app are listed in `PORTING.md`.

mod endpoint;
mod gate;
mod integrations;
mod jobs;
mod library;
mod probe;
mod prompt;

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{Frame, Label, RichText, ScrollArea, Stroke, Ui};
use lucid_api::creator::{CreatorLibraryOp, CreatorLibraryOpKind, CreatorStudioView};
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde_json::{Value, json};

pub use gate::BuildGate;
use integrations::Lockdown;
use prompt::{Outcome, Prompt};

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

/// What a press in the studio asks for.
#[derive(Debug)]
enum Action {
    /// Probe one provider, or every declared one (`None`).
    Probe(Option<String>),
    /// Declare an endpoint of this provider.
    Endpoint(String),
    /// Ask for this job to stop.
    CancelJob(String),
    Library(library::Press),
}

/// What the open dialog is for.
#[derive(Debug)]
enum Purpose {
    /// Declare an endpoint of this provider.
    Endpoint(String),
    /// Add a track, or a version of the parent named.
    Add(Option<(String, CreatorLibraryOpKind)>),
    /// Review this track.
    Review(String),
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
    /// What replaces the body while a probe runs.
    busy: Option<String>,
    /// Number of the newest probe: only its answer ends the busy line.
    probe_run: u64,
    /// The open dialog and what its Save does.
    dialog: Option<(Purpose, Prompt)>,
    /// The job ledger of the newest read; `None` before its first answer.
    ledger: Option<Result<jobs::Ledger, String>>,
    /// Number of dialogs opened.
    dialogs: u64,
    /// Pinned `now` (epoch ms) for tests; `None` reads the wall clock.
    clock: Option<f64>,
}

impl fmt::Debug for CreatorArea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatorArea")
            .field("providers", &self.view.as_ref().map(|v| v.providers.len()))
            .field("unreadable", &self.unreadable)
            .field("run", &self.run)
            .field("busy", &self.busy)
            .field("dialog", &self.dialog)
            .finish_non_exhaustive()
    }
}

/// An engine answer waiting for the UI thread.
enum Landed {
    /// `GET /api/creator/registry` of read number `run`.
    Registry(u64, Option<Box<CreatorStudioView>>),
    /// `POST /api/creator/probe` number `run`: how many providers proved something, or the words.
    Probed(u64, Result<usize, String>),
    /// `POST /api/creator/endpoint`.
    Declared(Result<(), String>),
    /// `GET /api/creator/jobs` of read number `run`.
    Jobs(u64, Result<jobs::Ledger, String>),
    /// `POST /api/creator/jobs` with a cancel.
    Stopped(Result<(), String>),
    /// `POST /api/creator/library`.
    Changed(Result<(), String>),
}

/// The `data` of an `{ok: true, data}` envelope; else the engine's words, `refused` when it sent
/// none, or `unreachable` when nothing readable came back (`bridge.ts`).
fn answer(
    reply: Result<String, EngineError>,
    unreachable: &str,
    refused: &str,
) -> Result<Value, String> {
    let Some(mut j) = reply.ok().and_then(|b| lucid_base::json::parse(&b).ok()) else {
        return Err(unreachable.to_owned());
    };
    if j["ok"] == Value::Bool(true) {
        Ok(j["data"].take())
    } else {
        Err(j["error"].as_str().unwrap_or(refused).to_owned())
    }
}

/// A failure the user has to dismiss or wait out.
fn refusal(ctx: &AreaCtx<'_>, tone: ToastTone, title: &str, why: String, timeout: f64) {
    ctx.toast(
        ToastOpts::new(title, why)
            .tone(tone)
            .action(ToastAction::new("OK"))
            .timeout(timeout),
    );
}

impl CreatorArea {
    /// The area with `now` pinned (epoch ms), for tests and stills.
    pub fn with_clock(now_ms: f64) -> Self {
        Self {
            clock: Some(now_ms),
            ..Self::default()
        }
    }

    fn now_ms(&self) -> f64 {
        self.clock.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| (d.as_secs_f64() * 1000.0).floor())
        })
    }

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

    /// Reads the registry and the job ledger again (`renderCreatorStudio`). The old rows stay until
    /// they answer.
    fn load(&mut self, ctx: &AreaCtx<'_>) {
        self.run += 1;
        let run = self.run;
        self.call(
            ctx,
            EngineCall::get("/api/creator/registry"),
            move |reply| {
                let view = answer(reply, "", "")
                    .ok()
                    .and_then(|data| serde_json::from_value(data).ok())
                    .map(Box::new);
                Landed::Registry(run, view)
            },
        );
        self.call(ctx, EngineCall::get("/api/creator/jobs"), move |reply| {
            const UNREAD: &str = "Creator jobs could not be read.";
            let ledger = answer(reply, UNREAD, UNREAD)
                .and_then(|d| serde_json::from_value(d).map_err(|_| UNREAD.to_owned()));
            Landed::Jobs(run, ledger)
        });
    }

    /// Posts `body` to `path` and lands the engine's yes or no.
    fn post(
        &self,
        ctx: &AreaCtx<'_>,
        path: &str,
        body: String,
        unreachable: &'static str,
        refused: &'static str,
        landed: fn(Result<(), String>) -> Landed,
    ) {
        self.call(ctx, EngineCall::post(path, body), move |reply| {
            landed(answer(reply, unreachable, refused).map(drop))
        });
    }

    /// `creatorLibraryOp`: one change to the library, then a fresh read.
    fn change_library(&self, ctx: &AreaCtx<'_>, op: &CreatorLibraryOp) {
        // Plain strings and numbers: serializing cannot fail.
        let body = serde_json::to_string(op).unwrap_or_default();
        self.post(
            ctx,
            "/api/creator/library",
            body,
            "The Creator library did not answer.",
            "That did not work.",
            Landed::Changed,
        );
    }

    /// `runCreatorProbe`: the engine probes; only what an answer proves becomes usable.
    fn probe(&mut self, ctx: &AreaCtx<'_>, provider: Option<&str>) {
        self.probe_run += 1;
        let run = self.probe_run;
        self.busy = Some(match provider {
            Some(id) => format!("Probing {id}..."),
            None => "Probing every declared provider...".to_owned(),
        });
        let body = provider.map_or_else(|| json!({}), |id| json!({ "providerId": id }));
        self.call(
            ctx,
            EngineCall::post("/api/creator/probe", body.to_string()),
            move |reply| {
                let data = answer(
                    reply,
                    "The probe service did not answer.",
                    "That probe did not run.",
                );
                Landed::Probed(
                    run,
                    data.map(|d| {
                        let probes = d["registry"]["probes"].as_array();
                        probes.map_or(0, |p| p.iter().filter(|r| r["state"] == "ready").count())
                    }),
                )
            },
        );
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) {
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for l in landed {
            match l {
                Landed::Registry(run, view) if run == self.run => {
                    self.unreadable = view.is_none();
                    self.view = view.map(|v| *v);
                }
                Landed::Probed(run, proven) => {
                    if run == self.probe_run {
                        self.busy = None;
                    }
                    self.load(ctx);
                    match proven {
                        Ok(n) => ctx.toast(
                            ToastOpts::new(
                                "Probe complete",
                                format!(
                                    "{n} provider(s) proved a capability. Anything unproven stays \
                                     unusable."
                                ),
                            )
                            .timeout(4200.0),
                        ),
                        Err(why) => refusal(ctx, ToastTone::Danger, "Probe", why, 5200.0),
                    }
                }
                Landed::Declared(Ok(())) => {
                    ctx.toast(
                        ToastOpts::new(
                            "Declaration saved",
                            "Stored by reference. Add the secret itself in the vault.",
                        )
                        .timeout(2800.0),
                    );
                    self.load(ctx);
                }
                Landed::Declared(Err(why)) => {
                    refusal(ctx, ToastTone::Danger, "Refused", why, 5600.0);
                }
                Landed::Jobs(run, ledger) if run == self.run => self.ledger = Some(ledger),
                // A read that a newer one has replaced.
                Landed::Registry(..) | Landed::Jobs(..) => {}
                Landed::Stopped(Ok(())) => {
                    ctx.toast(
                        ToastOpts::new(
                            "Stop requested",
                            "The job settles once the runner confirms it stopped.",
                        )
                        .timeout(3600.0),
                    );
                    self.load(ctx);
                }
                Landed::Stopped(Err(why)) => {
                    refusal(ctx, ToastTone::Warn, "Stop", why, 4200.0);
                }
                Landed::Changed(Ok(())) => self.load(ctx),
                Landed::Changed(Err(why)) => {
                    refusal(ctx, ToastTone::Danger, "Library", why, 4200.0);
                }
            }
        }
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(busy) = &self.busy {
            ui.add(Label::new(busy).wrap());
            return;
        }
        let Some(view) = &self.view else {
            ui.add(
                Label::new(if self.unreadable {
                    UNREADABLE
                } else {
                    "Reading the Creator registry\u{2026}"
                })
                .wrap(),
            );
            return;
        };
        let now = self.now_ms();
        let mut action = integrations::show(ui, ctx, view, now);
        action = jobs::show(ui, ctx, self.ledger.as_ref(), now).or(action);
        action = library::show(ui, ctx, view).or(action);
        if let Some(action) = action {
            self.act(ctx, action);
        }
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, action: Action) {
        let track = |id: &str| {
            let tracks = self.view.as_ref().map(|v| v.tracks.as_slice());
            tracks.unwrap_or_default().iter().find(|t| t.id == id)
        };
        let (purpose, prompt) = match action {
            Action::Probe(provider) => return self.probe(ctx, provider.as_deref()),
            Action::CancelJob(id) => {
                return self.post(
                    ctx,
                    "/api/creator/jobs",
                    json!({ "cancel": id }).to_string(),
                    "The job service did not answer.",
                    "That job could not be stopped.",
                    Landed::Stopped,
                );
            }
            Action::Library(library::Press::Rate(id, stars)) => {
                let mut op = CreatorLibraryOp::new(CreatorLibraryOpKind::Update);
                op.id = Some(id);
                op.rating = Some(Some(f64::from(stars)));
                return self.change_library(ctx, &op);
            }
            Action::Library(library::Press::Remove(id)) => {
                let mut op = CreatorLibraryOp::new(CreatorLibraryOpKind::Remove);
                op.id = Some(id);
                return self.change_library(ctx, &op);
            }
            Action::Endpoint(provider) => {
                let prompt = endpoint::dialog(&provider);
                (Purpose::Endpoint(provider), prompt)
            }
            Action::Library(library::Press::Add) => (Purpose::Add(None), library::add_dialog(None)),
            Action::Library(library::Press::Link(id, kind)) => {
                let prompt = library::add_dialog(Some((track(&id), kind)));
                (Purpose::Add(Some((id, kind))), prompt)
            }
            Action::Library(library::Press::Review(id)) => {
                let prompt = library::review_dialog(track(&id));
                (Purpose::Review(id), prompt)
            }
        };
        self.dialogs += 1;
        self.dialog = Some((purpose, prompt.keyed(self.dialogs)));
    }

    fn show_dialog(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let Some((_, prompt)) = &mut self.dialog else {
            return;
        };
        let saved = match prompt.show(ui) {
            Outcome::Open => return,
            Outcome::Cancelled => false,
            Outcome::Saved => true,
        };
        // Both ways out close the dialog; only Save acts on what was typed.
        let Some((purpose, prompt)) = self.dialog.take() else {
            return;
        };
        if !saved {
            return;
        }
        match purpose {
            Purpose::Endpoint(provider) => self.post(
                ctx,
                "/api/creator/endpoint",
                endpoint::declaration(&provider, &prompt).to_string(),
                "The Creator registry did not answer.",
                "That declaration was not accepted.",
                Landed::Declared,
            ),
            Purpose::Add(link) => {
                let link = link.as_ref().map(|(id, kind)| (id.as_str(), *kind));
                if let Some(op) = library::add_op(link, &prompt) {
                    self.change_library(ctx, &op);
                }
            }
            Purpose::Review(id) => {
                self.change_library(ctx, &library::review_op(&id, &prompt));
            }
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
        self.drain(ctx);

        ui.horizontal(|ui| {
            ui.heading(AreaId::Creator.title());
            ui.label(RichText::new("integrations & library").weak());
        });
        // The tab strip lists only ported tabs. Pressing a tab reads again, as in Electron.
        if ui.selectable_label(true, "Integrations").clicked() {
            self.busy = None;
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
            // Full height at once inside the overlay's modal (see `prompt.rs`).
            .min_scrolled_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                lucid_ui_kit::clip::report_clip(ui);
                self.body(ui, ctx);
            });
        self.show_dialog(ui, ctx);
    }

    /// Answers land, and their toasts show, after the studio was closed too.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.drain(ctx);
    }
}
