// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Installing a private `.lplugin.zip` (`reviewFile`, `privateInstallSheetHtml` and
//! `installReviewed`): the user picks a file, the engine says what it is and installs nothing, the
//! user reads the review sheet, and the engine installs exactly the reviewed bytes.

use std::path::Path;

use egui::{Align, Layout, Ui};
use lucid_ui_kit::paint::{alpha, paint_icon};
use lucid_ui_kit::type_scale::{LABEL, NOTE};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

use super::super::catalog;
use super::super::json::{self, Value, quote};
use super::look::{self, Enabled, Kind, tok};
use super::{Act, Msg, NO_ANSWER, PluginsDrawer, Sheet, Tone, note};
use crate::areas::{AreaCtx, EngineCall, FileDialog, FileDialogResult, FileFilter};

const PICK_TITLE: &str = "Choose a LUCID plugin package (.lplugin.zip)";

/// What `inspect-file` said about the picked package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Review {
    path: String,
    id: String,
    name: String,
    version: String,
    publisher: String,
    kind: String,
    permissions: Vec<String>,
    has_mcp: bool,
    signed: bool,
    sha256: String,
    replaces: Option<String>,
    /// The "I understand this plugin is unsigned" box.
    accepted: bool,
}

impl Review {
    /// `None` when the answer lacks a fact the sheet and the install depend on.
    fn read(path: String, v: &Value) -> Option<Self> {
        let need = |k: &str| Some(json::str_or_empty(v, k)).filter(|s| !s.is_empty());
        Some(Self {
            path,
            id: need("id")?,
            name: need("name")?,
            version: need("version")?,
            publisher: json::str_or_empty(v, "publisher"),
            kind: json::str_or_empty(v, "kind"),
            permissions: v
                .get("permissions")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            has_mcp: v.get("hasMcp").and_then(Value::as_bool) == Some(true),
            signed: v.get("signed").and_then(Value::as_bool)?,
            sha256: need("sha256")?,
            replaces: need("replaces"),
            accepted: false,
        })
    }
}

/// `PERMISSION_TEXT`; an unknown permission shows as the engine sent it.
fn permission_text(p: &str) -> &str {
    match p {
        "network:loopback" => "Talk to programs on this machine",
        "network:internet" => "Reach the internet",
        "fs:plugin-data" => "Keep its own data folder",
        other => other,
    }
}

fn refused_why(v: &Value) -> String {
    let gate = json::str_or_empty(v, "gate");
    format!(
        "{}: {}",
        catalog::gate_text(&gate).unwrap_or(&gate),
        json::str_or_empty(v, "reason")
    )
}

fn danger(title: impl Into<String>, desc: impl Into<String>, ms: f64) -> ToastOpts {
    ToastOpts::new(title, desc)
        .tone(ToastTone::Danger)
        .timeout(ms)
}

impl PluginsDrawer {
    /// Opens the native file picker, once.
    pub(super) fn pick_file(&mut self, ctx: &AreaCtx<'_>) {
        if self.picking.is_none() {
            self.picking = Some(ctx.file_dialog(FileDialog::PickFile {
                title: PICK_TITLE.to_owned(),
                filters: vec![FileFilter::new("LUCID plugin", ["zip"])],
            }));
        }
    }

    /// Takes the picker's answer and asks the engine what the file is.
    pub(super) fn poll_picker(&mut self, ctx: &AreaCtx<'_>) {
        let Some(result) = self.picking.and_then(|t| ctx.dialog_result(t)) else {
            return;
        };
        self.picking = None;
        match result {
            FileDialogResult::Picked(path) => self.inspect(ctx, &path),
            FileDialogResult::Cancelled | FileDialogResult::PickedMany(_) => {}
            FileDialogResult::Failed(why) => {
                ctx.toast(danger("The plugin was not checked", why, 6000.0));
            }
        }
    }

    fn inspect(&mut self, ctx: &AreaCtx<'_>, path: &Path) {
        let Some(path) = path.to_str().map(str::to_owned) else {
            ctx.toast(danger(
                "The plugin was not checked",
                "Its file name is not readable text. Rename the file and choose it again.",
                6000.0,
            ));
            return;
        };
        let body = format!(r#"{{"path":{}}}"#, quote(&path));
        let opened = self.opens;
        self.call(
            ctx,
            EngineCall::post("/api/plugins/inspect-file", body),
            move |v| Msg::Inspected(path, opened, v),
        );
    }

    /// The inspect answer: the review sheet, or why not.
    pub(super) fn inspected(
        &mut self,
        ctx: &AreaCtx<'_>,
        path: String,
        opened: u64,
        v: Option<&Value>,
    ) {
        if !self.shows(opened) {
            return;
        }
        match v.and_then(|v| v.get("ok")?.as_bool().zip(Some(v))) {
            Some((false, v)) => ctx.toast(danger(
                "This plugin cannot be installed",
                refused_why(v),
                0.0,
            )),
            Some((true, v)) => match Review::read(path, v) {
                Some(r) => self.sheet = Some(Sheet::Private(r)),
                None => ctx.toast(danger("The plugin was not checked", NO_ANSWER, 6000.0)),
            },
            None => ctx.toast(danger("The plugin was not checked", NO_ANSWER, 6000.0)),
        }
    }

    /// The sheet's Install: the reviewed bytes, and the unsigned warning only when it was ticked.
    pub(super) fn install_reviewed(&mut self, ctx: &AreaCtx<'_>) {
        if !matches!(&self.sheet, Some(Sheet::Private(r)) if r.signed || r.accepted) {
            return;
        }
        let Some(Sheet::Private(r)) = self.sheet.take() else {
            return;
        };
        let body = format!(
            r#"{{"path":{},"sha256":{},"acceptUnsigned":{}}}"#,
            quote(&r.path),
            quote(&r.sha256),
            !r.signed && r.accepted
        );
        self.call(
            ctx,
            EngineCall::post("/api/plugins/install-file", body),
            move |v| Msg::FileInstalled(r.id, r.name, v),
        );
    }

    pub(super) fn file_installed(
        &mut self,
        ctx: &AreaCtx<'_>,
        id: &str,
        name: &str,
        v: Option<&Value>,
    ) {
        let title = format!("{name} was not installed");
        let Some(v) = v else {
            ctx.toast(danger(title, NO_ANSWER, 6000.0));
            return;
        };
        if v.get("ok").and_then(Value::as_bool) != Some(true) {
            ctx.toast(danger(title, refused_why(v), 0.0));
            return;
        }
        self.refresh(ctx);
        let signed = v.get("signed").and_then(Value::as_bool) == Some(true);
        let version = json::str_or_empty(v, "version");
        let text = format!(
            "Installed version {version}{}.",
            if signed { "" } else { ", unsigned" }
        );
        let tone = if signed { Tone::Ok } else { Tone::Info };
        self.installed_tab.set_installed_note(id, tone, &text);
        self.notes.insert(id.to_owned(), note(tone, text));
        ctx.toast(
            ToastOpts::new(
                format!("{name} is installed"),
                "It runs on this machine. Open it in a Preview tab.",
            )
            .tone(ToastTone::Ok)
            .timeout(6000.0),
        );
    }
}

/// `privateInstallSheetHtml`.
pub(super) fn sheet(ui: &mut Ui, ctx: &AreaCtx<'_>, r: &mut Review, acts: &mut Vec<Act>) -> bool {
    let mut close = super::view::sheet_head(ui, &format!("Install {} {}", r.name, r.version));
    let txt = tok(ctx, "txt-2");
    if !r.signed {
        let amber = tok(ctx, "amber");
        egui::Frame::new()
            .fill(alpha(amber, 0.1))
            .stroke(egui::Stroke::new(1.0, alpha(amber, 0.5)))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    let (icon, _) =
                        ui.allocate_exact_size(egui::vec2(16.0, 18.0), egui::Sense::hover());
                    paint_icon(ui.painter(), icon.shrink2(egui::vec2(0.0, 1.0)), "shield", amber);
                    ui.vertical(|ui| {
                        NOTE.weight(700.0)
                            .label(ui, "This plugin is not signed.", tok(ctx, "txt"));
                        NOTE.line(1.5).label(ui, "LUCID cannot confirm who made it or that nobody changed it. The publisher name below is what the package claims. It still runs in the plugin sandbox: its own local web address, no access to your provider keys or other settings, and the same security scan as store plugins. Install it only if you got the file from someone you trust.", tok(ctx, "txt"));
                    });
                });
            });
    }
    let verified = if r.signed {
        "signature verified"
    } else {
        "not verified"
    };
    let kind = super::installed::kind_label(&r.kind);
    let tools = if r.has_mcp {
        ", adds tools the agent can call while it runs"
    } else {
        ""
    };
    let line = |ui: &mut Ui, s: String| {
        NOTE.line(1.55).label(ui, &s, txt);
    };
    line(ui, format!("Plugin id: {}", r.id));
    line(ui, format!("Publisher: {} ({verified})", r.publisher));
    line(ui, format!("{kind}{tools}"));
    if let Some(old) = &r.replaces {
        line(
            ui,
            format!("Replaces the installed version {old}; its data folder is kept."),
        );
    }
    LABEL
        .weight(650.0)
        .label(ui, "It asks to:", tok(ctx, "txt-3"));
    if r.permissions.is_empty() {
        line(ui, "No extra permissions".to_owned());
    }
    for p in &r.permissions {
        line(ui, permission_text(p).to_owned());
    }
    if !r.signed {
        ui.checkbox(
            &mut r.accepted,
            "I understand this plugin is unsigned and want to install it.",
        );
    }
    let ready = r.signed || r.accepted;
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if look::act(
                ui,
                ctx,
                "Install",
                "Install",
                Kind::Go,
                Enabled::from(ready),
            )
            .clicked()
            {
                acts.push(Act::InstallFile);
            }
            close |= look::act(ui, ctx, "Cancel", "Cancel", Kind::Quiet, Enabled::Yes).clicked();
        });
    });
    close
}
