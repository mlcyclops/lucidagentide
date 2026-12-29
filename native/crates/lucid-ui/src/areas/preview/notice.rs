// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Why a page stayed blank (`handlePreviewHealth`): its script failed, or it is the window of an
//! Electron app, which the user can start as the real program it is.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, CornerRadius, Frame, Label, Margin, RichText, Stroke, Ui, vec2};
use lucid_api::knowledge::encode_uri_component;
use lucid_api::workspace::{ElectronDetect, ElectronLaunch};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::tool::{Glyph, Tool};
use crate::areas::{AreaCtx, EngineCall};

/// Errors a page only gets where Node is missing (`NODE_ONLY_ERR`).
const NODE_ONLY: [&str; 4] = [
    "require is not defined",
    "process is not defined",
    "module is not defined",
    "__dirname is not defined",
];
/// The longest error shown, in characters.
const ERROR_MAX: usize = 180;

/// `None` until the engine answered, then its data if it had any.
type Reply<T> = Arc<Mutex<Option<Option<T>>>>;

/// What is known about the page that rendered nothing.
#[derive(Debug)]
pub(super) struct Notice {
    error: String,
    /// The error is one a page has only outside Node.
    node: bool,
    detect: Option<Reply<ElectronDetect>>,
    app: Option<ElectronDetect>,
    launch: Option<Reply<ElectronLaunch>>,
}

/// The `data` of an engine answer that says `ok`.
fn data<T: DeserializeOwned>(body: &str) -> Option<T> {
    let mut reply: Value = serde_json::from_str(body).ok()?;
    (reply.get("ok")? == &Value::Bool(true)).then_some(())?;
    serde_json::from_value(reply.get_mut("data")?.take()).ok()
}

fn ask<T: DeserializeOwned + Send + 'static>(ctx: &AreaCtx<'_>, call: EngineCall) -> Reply<T> {
    let reply = Reply::<T>::default();
    let to = Arc::clone(&reply);
    ctx.engine().call(
        call,
        Box::new(move |r| {
            *to.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(r.ok().and_then(|b| data(&b)));
        }),
    );
    reply
}

#[expect(
    clippy::option_option,
    reason = "no answer yet, an answer without data, or the data"
)]
fn take<T>(reply: &mut Option<Reply<T>>) -> Option<Option<T>> {
    let got = reply
        .as_ref()?
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()?;
    *reply = None;
    Some(got)
}

impl Notice {
    /// Reads a `preview-health` report. A page that painted, without an error of the Node kind, has
    /// nothing to explain.
    pub(super) fn of(report: &Map<String, Value>) -> Option<Self> {
        let blank = report.get("emptyBody") == Some(&Value::Bool(true));
        let errors: Vec<&str> = report
            .get("errors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let node = errors
            .iter()
            .find(|e| NODE_ONLY.iter().any(|n| e.to_ascii_lowercase().contains(n)));
        let error = node.or_else(|| errors.first().filter(|_| blank))?;
        Some(Self {
            error: error.chars().take(ERROR_MAX).collect(),
            node: node.is_some(),
            detect: None,
            app: None,
            launch: None,
        })
    }

    /// Asks once whether the page at `path` belongs to an Electron app, and acts on the answers.
    pub(super) fn poll(&mut self, path: &str, ctx: &AreaCtx<'_>) {
        if self.node && self.detect.is_none() && self.app.is_none() {
            self.node = false;
            self.detect = Some(ask(
                ctx,
                EngineCall::get(format!(
                    "/api/preview/electron-detect?path={}",
                    encode_uri_component(path)
                )),
            ));
        }
        if let Some(app) = take(&mut self.detect) {
            self.app = app.filter(|a| a.electron);
        }
        let Some(launch) = take(&mut self.launch) else {
            return;
        };
        match launch {
            Some(l) if l.launched => {
                let with = if l.via.as_deref() == Some("app-local") {
                    "the app's own Electron install"
                } else {
                    "Electron from your PATH"
                };
                let desc = format!("Opened outside LUCID ({with}). Look for its window.");
                ctx.toast(ToastOpts::new("Electron app launched", desc).timeout(5200.0));
            }
            l => {
                let why = l
                    .and_then(|l| l.reason)
                    .unwrap_or_else(|| "The engine did not answer.".to_owned());
                ctx.toast(
                    ToastOpts::new("Couldn't launch", why)
                        .tone(ToastTone::Warn)
                        .action(ToastAction::new("OK"))
                        .timeout(7000.0),
                );
            }
        }
    }

    /// Draws it above the page. False when it was dismissed.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        path: &str,
        palette: &Palette,
        ctx: &AreaCtx<'_>,
    ) -> bool {
        let color = |name| palette.color(name).unwrap_or(Color32::GRAY);
        let mut keep = true;
        let app = self.app.as_ref();
        let (icon, title, text) = if app.is_some() {
            (
                "spark",
                "This looks like an Electron app",
                format!(
                    "Its interface is built by a script that needs Node/Electron APIs ({}), which \
                     this sandboxed preview deliberately doesn't provide - so the page stays blank. \
                     Run it as a real desktop app instead.",
                    self.error
                ),
            )
        } else {
            (
                "info",
                "The page rendered nothing",
                format!(
                    "Its script hit an error: {}. The sandboxed preview runs plain browser code (no \
                     Node, no network) - check the file for APIs that need a runtime.",
                    self.error
                ),
            )
        };
        let mut run = false;
        Frame::new()
            .outer_margin(Margin::symmetric(12, 10))
            .inner_margin(Margin::symmetric(14, 12))
            .corner_radius(CornerRadius::same(10))
            .fill(color("bg-elev"))
            .stroke(Stroke::new(1.0, color("line-strong")))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(7.0, 6.0);
                ui.horizontal(|ui| {
                    let (at, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                    lucid_ui_kit::paint::paint_icon(ui.painter(), at, icon, color("accent-2"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close = Tool {
                            bare: true,
                            ..Tool::new(Glyph::Icon("close"), "Dismiss", "Dismiss")
                        };
                        keep = !close.show(ui).clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let title = RichText::new(title).size(13.0).strong();
                            ui.add(Label::new(title.color(color("txt"))).truncate());
                        });
                    });
                });
                ui.add(Label::new(RichText::new(text).size(12.5).color(color("txt-2"))).wrap());
                match app {
                    Some(a) if a.launchable => {
                        run = ui
                            .add_enabled_ui(self.launch.is_none(), |ui| {
                                Tool::new(
                                    Glyph::Icon("spark"),
                                    "Run with Electron",
                                    "Run with Electron|Starts the app outside LUCID, without this sandbox.",
                                )
                                .show(ui)
                            })
                            .inner
                            .clicked();
                    }
                    Some(a) => {
                        let dir = a.app_dir.as_deref().unwrap_or("the app folder");
                        let text = format!(
                            "No Electron runtime found here - run npx electron . in {dir}"
                        );
                        ui.add(Label::new(RichText::new(text).size(12.0)).wrap());
                    }
                    None => {}
                }
            });
        if run {
            self.launch = Some(ask(
                ctx,
                EngineCall::post(
                    "/api/preview/electron-launch",
                    json!({ "path": path }).to_string(),
                ),
            ));
        }
        keep
    }
}
