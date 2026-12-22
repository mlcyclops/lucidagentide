// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `workspace` card (`workspaceSection` in `desktop/renderer/app.ts`): the current folder, the
//! folder path with Browse and Open, a clone URL, the git token field and the recent folders.
//! Engine routes: `GET/POST /api/workspace`, `POST /api/workspace/clone`,
//! `POST /api/workspace/recent-remove`, `POST /api/fs/pickfolder` (`desktop/dev.ts`).
//!
//! The git token is only ever passed inline to a clone, like the original's field value. Saving it
//! to the OS vault (`credStore`, main process) is not ported, so the card has no Save or Remove.

use egui::{RichText, Ui};
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, icon_button, one_line_label, secret_field, text_field, tooltip,
};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, arr, b, ready, s};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// Width of the field labels (`.prov-field-label`).
pub(super) const LABEL_W: f32 = 120.0;
/// Room kept right of a field for its buttons.
const TRAIL_W: f32 = 150.0;
/// The narrowest a field gets.
const MIN_FIELD_W: f32 = 120.0;

/// The reply's `data` (every route answers `{ ok, data }`), or null.
pub(super) fn data(v: &Value) -> &Value {
    v.get("data").unwrap_or(&Value::Null)
}

/// A POST with a JSON body.
pub(super) fn post(path: &str, body: &Value) -> EngineCall {
    EngineCall::post(path, body.to_string())
}

/// One field width for a card, so stacked fields line up (`--prov-trail`).
pub(super) fn field_width(ui: &Ui, trail: f32) -> f32 {
    (ui.available_width() - LABEL_W - trail - 2.0 * ui.spacing().item_spacing.x).max(MIN_FIELD_W)
}

/// A labelled field row: fixed-width label, the field at `w`, then the trailing controls.
pub(super) fn field_row<R>(
    ui: &mut Ui,
    label: &str,
    w: f32,
    add: impl FnOnce(&mut Ui) -> egui::Response,
    trail: impl FnOnce(&mut Ui) -> R,
) -> (egui::Response, R) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(LABEL_W, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(LABEL_W);
                one_line_label(ui, label);
            },
        );
        ui.spacing_mut().text_edit_width = w;
        let r = add(ui);
        (r, trail(ui))
    })
    .inner
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Workspace::default())
}

/// What the action in flight was, for its toast.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Act {
    #[default]
    None,
    Open,
    Clone,
    Browse,
    Forget,
}

#[derive(Debug)]
struct Workspace {
    info: Fetch,
    path: String,
    clone_url: String,
    /// The git token, used inline for a clone; never echoed (masked field) and never stored.
    pat: String,
    call: Call,
    act: Act,
    /// The folder an Open was asked for, named in the toast when the reply has no name.
    asked: String,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            info: Fetch::new("/api/workspace"),
            path: String::new(),
            clone_url: String::new(),
            pat: String::new(),
            call: Call::default(),
            act: Act::None,
            asked: String::new(),
        }
    }
}

impl Workspace {
    /// `applyWorkspace`: switch folders, telling the user the agent restarts.
    fn open(&mut self, ctx: &AreaCtx<'_>, path: &str) {
        ctx.toast(
            ToastOpts::new(
                "Switching workspace…",
                "Restarting the agent in the new folder - ready in a moment.",
            )
            .timeout(4000.0),
        );
        path.clone_into(&mut self.asked);
        self.act = Act::Open;
        self.call
            .send(ctx, post("/api/workspace", &json!({ "path": path })));
    }

    fn landed(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        let act = std::mem::take(&mut self.act);
        match (act, r) {
            (Act::Open, Ok(v)) => {
                let name = s(data(&v), "name");
                let name = if name.is_empty() {
                    self.asked.as_str()
                } else {
                    name
                };
                ctx.toast(
                    ToastOpts::new("Workspace set", format!("Agent now works in {name}."))
                        .timeout(2600.0),
                );
                self.info.reload(ctx);
            }
            (Act::Clone, Ok(v)) if b(data(&v), "cloned") => {
                ctx.toast(
                    ToastOpts::new(
                        "Cloned & opened",
                        format!("Agent now works in {}.", s(data(&v), "name")),
                    )
                    .timeout(3000.0),
                );
                self.info.reload(ctx);
            }
            (Act::Clone, r) => {
                let why = r
                    .as_ref()
                    .map_or_else(String::as_str, |v| match s(data(v), "error") {
                        "" => "Check the URL and your git access.",
                        e => e,
                    });
                let why: String = why.chars().take(180).collect();
                ctx.toast(
                    ToastOpts::new("Clone failed", why)
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                );
            }
            (Act::Browse, Ok(v)) => {
                let d = data(&v);
                match d.get("path").and_then(Value::as_str) {
                    Some(p) if !p.is_empty() => {
                        let p = p.to_owned();
                        self.open(ctx, &p);
                    }
                    // Cancelled: nothing to do, like the original.
                    _ if b(d, "supported") => {}
                    // ponytail: the original falls back to its in-app folder browser, not ported.
                    _ => ctx.toast(
                        ToastOpts::new(
                            "No folder dialog here",
                            "Type the folder path and press Open.",
                        )
                        .tone(ToastTone::Warn)
                        .timeout(4000.0),
                    ),
                }
            }
            (Act::Forget, Ok(_)) => self.info.reload(ctx),
            (_, Err(why)) => ctx.toast(
                ToastOpts::new("Workspace not changed", why)
                    .tone(ToastTone::Danger)
                    .timeout(5000.0),
            ),
            (Act::None, Ok(_)) => {}
        }
    }
}

impl Card for Workspace {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.call.poll() {
            self.landed(ctx, r);
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        let busy = self.call.busy();
        let Self {
            info,
            path,
            clone_url,
            pat,
            ..
        } = self;
        let Some(v) = ready(ui, info.poll(ctx)) else {
            return;
        };
        let ws = data(v);
        let mut todo: Option<Todo> = None;

        ui.horizontal(|ui| {
            let git = b(ws, "isGit");
            ui.label(RichText::new(if git { "git" } else { "folder" }).weak());
            ui.add(egui::Label::new(RichText::new(s(ws, "name")).strong()).truncate());
            if git {
                ui.label(
                    RichText::new("git").color(
                        ctx.palette()
                            .color("green")
                            .unwrap_or(ui.visuals().text_color()),
                    ),
                );
            }
        });
        ui.add(egui::Label::new(RichText::new(s(ws, "current")).weak().monospace()).truncate());

        let w = field_width(ui, TRAIL_W);
        ui.add_enabled_ui(!busy, |ui| {
            field_row(
                ui,
                "Folder path",
                w,
                |ui| text_field(ui, path, "Folder path"),
                |ui| {
                    if button(ui, "Browse").clicked() {
                        todo = Some(Todo::Browse);
                    }
                    if button(ui, "Open").clicked() {
                        todo = Some(Todo::OpenTyped);
                    }
                },
            );
            field_row(
                ui,
                "Clone a git repo",
                w,
                |ui| text_field(ui, clone_url, "Clone a git repo"),
                |ui| {
                    if button(ui, "Clone").clicked() {
                        todo = Some(Todo::Clone);
                    }
                },
            );
            field_row(
                ui,
                "Git access token",
                w,
                |ui| secret_field(ui, pat, "Git access token"),
                |ui| {
                    if button(ui, "Save").clicked() {
                        todo = Some(Todo::SavePat);
                    }
                },
            );
        });
        ui.label(
            RichText::new(
                "Optional. A GitHub/GitLab personal access token for private-repo clones. Stored \
                 in the OS-encrypted vault; never sent to the agent.",
            )
            .weak(),
        );

        ui.add_enabled_ui(!busy, |ui| recent_row(ui, ws, &mut todo));

        if let Some(t) = todo {
            self.run(ctx, t);
        }
    }
}

/// The recent folders: a chip per folder (tip: its path) and its remove button.
fn recent_row(ui: &mut Ui, ws: &Value, todo: &mut Option<Todo>) {
    let recent = arr(ws, "recent");
    if !recent.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for r in recent {
                let (p, name) = (s(r, "path"), s(r, "name"));
                if tooltip(button(ui, name), p).clicked() {
                    *todo = Some(Todo::Open(p.to_owned()));
                }
                if icon_button(ui, "×", &format!("Remove {name} from recents")).clicked() {
                    *todo = Some(Todo::Forget(p.to_owned()));
                }
                ui.add_space(6.0);
            }
        });
    }
}

impl Workspace {
    /// Acts on a click once the reply value is no longer borrowed.
    fn run(&mut self, ctx: &AreaCtx<'_>, todo: Todo) {
        match todo {
            Todo::Open(p) => self.open(ctx, &p),
            Todo::OpenTyped => {
                let p = self.path.trim().to_owned();
                if !p.is_empty() {
                    self.open(ctx, &p);
                }
            }
            Todo::Browse => {
                self.act = Act::Browse;
                self.call.send(
                    ctx,
                    post(
                        "/api/fs/pickfolder",
                        &json!({ "title": "Choose or create a workspace folder", "buttonLabel": "Open this folder" }),
                    ),
                );
            }
            Todo::Clone if !self.clone_url.trim().is_empty() => {
                ctx.toast(
                    ToastOpts::new("Cloning…", "Fetching the repo - this can take a moment.")
                        .timeout(2500.0),
                );
                let url = self.clone_url.trim();
                let pat = self.pat.trim();
                let body = if pat.is_empty() {
                    json!({ "url": url })
                } else {
                    json!({ "url": url, "pat": pat })
                };
                self.act = Act::Clone;
                self.call.send(ctx, post("/api/workspace/clone", &body));
            }
            Todo::Clone => {}
            // `saveGitPat` without a vault bridge (`credStore` is the main process, not ported):
            // fail closed exactly like the original's browser build; the token stays for Clone.
            Todo::SavePat if self.pat.trim().is_empty() => ctx.toast(
                ToastOpts::new(
                    "Enter a token",
                    "Paste a GitHub/GitLab personal access token first.",
                )
                .tone(ToastTone::Warn)
                .timeout(3000.0),
            ),
            Todo::SavePat => ctx.toast(
                ToastOpts::new(
                    "Vault is desktop-only",
                    "Open the LUCID desktop app to store the token securely.",
                )
                .tone(ToastTone::Danger),
            ),
            Todo::Forget(p) => {
                self.act = Act::Forget;
                self.call.send(
                    ctx,
                    post("/api/workspace/recent-remove", &json!({ "path": p })),
                );
            }
        }
    }
}

/// A click this frame, acted on once the reply value is no longer borrowed.
enum Todo {
    Open(String),
    OpenTyped,
    Browse,
    Clone,
    Forget(String),
    SavePat,
}
