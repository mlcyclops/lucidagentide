// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Capture frames" (`captureCurrentPreview`): wait until the page's bridge answers, have it render
//! the fixed times, and judge what came back in [`super::capture_audit`], off the window's thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use egui::{Color32, CornerRadius, Frame, Label, Margin, RichText, Stroke, Ui};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde_json::{Map, Value, json};

use super::Tab;
use super::capture_audit::{self as audit, Baseline, Image, Method, Verdict};
use super::tool::{Glyph, Tool};
use super::web::WebPage;
use crate::areas::AreaCtx;

/// `previewBridgeReady`: the pings, how long each waits, and the pause between.
const PINGS: u32 = 6;
const PING_S: f64 = 1.2;
const PING_PAUSE_S: f64 = 0.4;
const NOT_READY: &str = "This preview is not answering yet. Give the page a moment to finish loading, then press Capture again.";

#[derive(Debug)]
enum Step {
    /// The next ping is due at this time.
    Pause {
        tries: u32,
        at: f64,
    },
    Ping {
        tries: u32,
    },
    /// Two renders of one time each, to measure the platform before comparing.
    Probe,
    Main {
        probe: Option<Value>,
    },
}

/// One capture under way.
#[derive(Debug)]
struct Run {
    tab: Tab,
    path: String,
    step: Step,
    /// The question that is out.
    id: String,
    until: f64,
}

type Done = Arc<Mutex<Option<(Tab, String, Verdict)>>>;

/// See the module.
#[derive(Debug, Default)]
pub(super) struct Capture {
    run: Option<Run>,
    seq: u64,
    baselines: HashMap<String, Baseline>,
    /// The frames are being judged; the answer lands here.
    judging: Option<Done>,
    /// What the last capture said, shown above the page until it is dismissed.
    note: Option<(Tab, String)>,
}

fn ask(seq: &mut u64, page: &WebPage, command: Value) -> String {
    *seq += 1;
    let id = format!("cap-{seq}");
    let mut m = Map::new();
    m.insert("id".into(), id.clone().into());
    m.insert("cmd".into(), command);
    page.view.post("inspect", m);
    id
}

fn refused(ctx: &AreaCtx<'_>, title: &str, why: String, ms: f64) {
    let toast = ToastOpts::new(title, why).tone(ToastTone::Danger);
    ctx.toast(toast.action(ToastAction::new("OK")).timeout(ms));
}

impl Capture {
    /// A capture is running or being judged.
    pub(super) fn busy(&self) -> bool {
        self.run.is_some() || self.judging.is_some()
    }

    /// Drops the note and whatever runs on `tab`, which shows something else now. True when a
    /// capture was cut off.
    pub(super) fn forget(&mut self, tab: Tab) -> bool {
        self.note.take_if(|(t, _)| *t == tab);
        self.run.take_if(|r| r.tab == tab).is_some()
    }

    /// The load under a running capture changed: it gets no answer.
    pub(super) fn interrupted(ctx: &AreaCtx<'_>) {
        refused(
            ctx,
            "Capture: sampled only",
            "The preview did not answer the capture request (the page was loaded again)."
                .to_owned(),
            7200.0,
        );
    }

    /// The page of `tab` sent more than the view takes.
    pub(super) fn too_large(&mut self, tab: Tab, ctx: &AreaCtx<'_>) {
        if self.run.take_if(|r| r.tab == tab).is_some() {
            refused(
                ctx,
                "Capture: too large",
                "The frames are too large for this preview (over 32 MB). Capture a smaller canvas."
                    .to_owned(),
                7200.0,
            );
        }
    }

    /// The panel was put away: its pages are gone, the baselines stay.
    pub(super) fn reset(&mut self) {
        self.run = None;
        self.note = None;
    }

    /// The tab whose page is being asked.
    pub(super) fn tab(&self) -> Option<Tab> {
        self.run.as_ref().map(|r| r.tab)
    }

    /// Starts on the page of `tab`; `page` is `None` when that tab shows no web page.
    pub(super) fn start(
        &mut self,
        tab: Tab,
        path: &str,
        page: Option<&WebPage>,
        now: f64,
        ctx: &AreaCtx<'_>,
    ) {
        if self.busy() {
            return;
        }
        let Some(page) = page else {
            refused(
                ctx,
                "Capture",
                "Open a local page in this agent first.".to_owned(),
                4200.0,
            );
            return;
        };
        self.note = None;
        let id = ask(&mut self.seq, page, json!({ "what": "title" }));
        self.run = Some(Run {
            tab,
            path: path.to_owned(),
            step: Step::Ping { tries: 0 },
            id,
            until: now + PING_S,
        });
    }

    fn pass_s() -> f64 {
        2.0 + f64::from(u32::try_from(audit::plan().len()).unwrap_or(u32::MAX)) * 0.4
    }

    fn send_probe_or_main(&mut self, page: &WebPage, now: f64) {
        let Some(run) = &mut self.run else { return };
        let plan = audit::plan();
        let with_baseline = self.baselines.contains_key(&run.path);
        let (step, plan) = if with_baseline {
            (Step::Probe, audit::probe_plan(&plan))
        } else {
            (Step::Main { probe: None }, plan)
        };
        run.step = step;
        run.id = ask(&mut self.seq, page, audit::command(&plan));
        run.until = now + Self::pass_s();
    }

    fn send_main(&mut self, probe: Option<Value>, page: &WebPage, now: f64) {
        let Some(run) = &mut self.run else { return };
        run.step = Step::Main { probe };
        run.id = ask(&mut self.seq, page, audit::command(&audit::plan()));
        run.until = now + Self::pass_s();
    }

    /// An answer of the page of `tab`. True when it was to a question of this.
    pub(super) fn answered(
        &mut self,
        tab: Tab,
        id: &str,
        result: Value,
        page: &WebPage,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
    ) -> bool {
        let now = ui.input(|i| i.time);
        if !id.starts_with("cap-") {
            return false;
        }
        let Some(run) = self.run.as_mut().filter(|r| r.tab == tab && r.id == id) else {
            return true;
        };
        match std::mem::replace(&mut run.step, Step::Probe) {
            Step::Ping { tries } => {
                if result.get("title").is_some() {
                    self.send_probe_or_main(page, now);
                } else {
                    self.ping_failed(tries, now, ctx);
                }
            }
            Step::Probe => self.send_main(Some(result), page, now),
            Step::Main { probe } => self.judge(probe, result, ui),
            Step::Pause { tries, at } => run.step = Step::Pause { tries, at },
        }
        true
    }

    fn ping_failed(&mut self, tries: u32, now: f64, ctx: &AreaCtx<'_>) {
        if tries + 1 >= PINGS {
            self.run = None;
            refused(ctx, "Capture", NOT_READY.to_owned(), 6200.0);
        } else if let Some(run) = &mut self.run {
            run.step = Step::Pause {
                tries: tries + 1,
                at: now + PING_PAUSE_S,
            };
            run.until = now + PING_PAUSE_S;
        }
    }

    fn judge(&mut self, probe: Option<Value>, reply: Value, ui: &Ui) {
        let Some(run) = self.run.take() else { return };
        let done = Done::default();
        self.judging = Some(Arc::clone(&done));
        let baseline = self.baselines.get(&run.path).cloned();
        let repaint = ui.ctx().clone();
        std::thread::spawn(move || {
            let plan = audit::plan();
            let floor = probe.and_then(|p| audit::noise_floor(&plan, &p, &decode));
            let verdict = audit::judge(&plan, &reply, floor.as_ref(), baseline.as_ref(), &decode);
            *done.lock().unwrap_or_else(PoisonError::into_inner) =
                Some((run.tab, run.path, verdict));
            repaint.request_repaint();
        });
    }

    /// Moves a capture on by time, and reports a finished one. `page` is the page of
    /// [`Self::tab`].
    pub(super) fn tick(&mut self, page: Option<&WebPage>, ui: &Ui, ctx: &AreaCtx<'_>) {
        let finished = self
            .judging
            .as_ref()
            .and_then(|d| d.lock().unwrap_or_else(PoisonError::into_inner).take());
        if let Some((tab, path, verdict)) = finished {
            self.judging = None;
            self.report(tab, path, verdict, ctx);
        }
        let now = ui.input(|i| i.time);
        let Some(run) = &self.run else { return };
        let left = run.until - now;
        if left > 0.0 {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(left));
            return;
        }
        let Some(page) = page else {
            self.run = None;
            return;
        };
        match self
            .run
            .as_mut()
            .map(|r| std::mem::replace(&mut r.step, Step::Probe))
        {
            Some(Step::Pause { tries, .. }) => {
                if let Some(run) = &mut self.run {
                    run.step = Step::Ping { tries };
                    run.id = ask(&mut self.seq, page, json!({ "what": "title" }));
                    run.until = now + PING_S;
                }
            }
            Some(Step::Ping { tries }) => self.ping_failed(tries, now, ctx),
            // A probe that says nothing leaves the platform unmeasured.
            Some(Step::Probe) => self.send_main(None, page, now),
            Some(Step::Main { .. }) => {
                self.run = None;
                refused(
                    ctx,
                    "Capture: sampled only",
                    "The preview did not answer the capture request (timed out).".to_owned(),
                    7200.0,
                );
            }
            None => {}
        }
        ui.ctx().request_repaint();
    }

    fn report(&mut self, tab: Tab, path: String, verdict: Verdict, ctx: &AreaCtx<'_>) {
        self.note = Some((tab, verdict.note.clone()));
        if !verdict.ok {
            let title = if verdict.driven {
                "Capture: not reproducible"
            } else {
                "Capture: sampled only"
            };
            let why = if verdict.error.is_empty() {
                verdict.note
            } else {
                verdict.error
            };
            refused(ctx, title, why, 7200.0);
            return;
        }
        if verdict.inconclusive {
            refused(
                ctx,
                "Capture: no verdict",
                "This platform's readback stability could not be measured, so no baseline verdict \
                 was drawn. The capture itself is fine."
                    .to_owned(),
                7200.0,
            );
            return;
        }
        let had = self.baselines.contains_key(&path);
        let how = if had {
            match verdict.method {
                Some(Method::Signature) => format!(
                    "Matched by coarse signature at the tolerance measured on this machine ({} \
                     pixel(s) of readback jitter), because it does not repeat a byte-identical render.",
                    verdict.changed_pixels
                ),
                _ => "Frame for frame identical.".to_owned(),
            }
        } else if verdict.driven {
            "Stored as the baseline for this file.".to_owned()
        } else {
            "Sampled, so nothing was stored as a baseline.".to_owned()
        };
        let title = if had {
            "Capture matches its baseline"
        } else {
            "Capture recorded"
        };
        let desc = format!(
            "{} frames at {}fps, {}x{}. {how}",
            verdict.frames,
            audit::FPS,
            verdict.width,
            verdict.height
        );
        ctx.toast(ToastOpts::new(title, desc).timeout(5200.0));
        if let Some(baseline) = verdict.earns {
            self.baselines.entry(path).or_insert(baseline);
        }
    }

    /// The last capture's words, above the page (`#prevNotice`).
    pub(super) fn ui(&mut self, ui: &mut Ui, tab: Tab, palette: &Palette) {
        let Some((_, note)) = self.note.as_ref().filter(|(t, _)| *t == tab) else {
            return;
        };
        let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
        let mut close = false;
        Frame::new()
            .outer_margin(Margin::symmetric(12, 6))
            .inner_margin(Margin::symmetric(12, 10))
            .corner_radius(CornerRadius::same(10))
            .fill(color("bg-elev"))
            .stroke(Stroke::new(1.0, color("line-strong")))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        let dismiss = Tool {
                            bare: true,
                            ..Tool::new(Glyph::Icon("close"), "Dismiss the capture note", "Dismiss")
                        };
                        close = dismiss.show(ui).clicked();
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            let text = RichText::new(note).size(12.5).color(color("txt-2"));
                            ui.add(Label::new(text).wrap());
                        });
                    });
                });
            });
        if close {
            self.note = None;
        }
    }
}

/// A PNG data URL as pixels.
fn decode(url: &str) -> Option<Image> {
    let data = url.strip_prefix("data:image/png;base64,")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    let picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    Some(Image {
        width: picture.width(),
        height: picture.height(),
        rgba: picture.into_raw(),
    })
}
