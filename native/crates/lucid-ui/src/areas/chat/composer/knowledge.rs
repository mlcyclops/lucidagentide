// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "+" > Knowledge (`openKnowledgeMenu`, `importKgFlow` in app.ts): a popover at "+" with two
//! rows. "Add an Obsidian vault or folder" picks a folder, asks for a name, starts the engine's
//! seed job and follows it until it ends; the job is asked about only while it runs. "Open the
//! Knowledge panel" opens that area.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Id, Modal, Rect, Ui};
use lucid_api::knowledge::{KbIngestJobState, KbIngestJobView, KbIngestStartView};
use lucid_ui_kit::parts::Button;
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::{Popover, ToastOpts, ToastTone, text_field};
use serde_json::{Value, json};

use crate::areas::{AreaCtx, AreaId, DialogTicket, EngineCall, FileDialog, FileDialogResult};

/// The popover's rows.
pub const ADD_VAULT: &str = "Add an Obsidian vault or folder\u{2026}";
/// Opens the Knowledge area.
pub const OPEN_PANEL: &str = "Open the Knowledge panel";
/// The name field of the seed job.
pub const NAME_FIELD: &str = "KG name";

/// Seconds between two asks about a running job.
const POLL: f64 = 1.2;
/// Unanswered asks before the app stops following a job.
const GIVE_UP: u8 = 3;

type Inbox = Arc<Mutex<Vec<Option<Value>>>>;

#[derive(Debug, Default)]
enum Step {
    #[default]
    Idle,
    Menu,
    Choosing(DialogTicket),
    Naming {
        folder: String,
        name: String,
        focus: bool,
    },
    Starting,
    Running {
        job: String,
        name: String,
        /// Documents done and in total.
        done: (u64, u64),
        next: f64,
        asked: bool,
        missed: u8,
    },
}

/// The Knowledge popover and the seed job it started.
#[derive(Debug, Default)]
pub(super) struct Knowledge {
    step: Step,
    inbox: Inbox,
}

/// The `data` of an `{ ok: true, data }` reply.
fn data(body: &str) -> Option<Value> {
    let mut v: Value = serde_json::from_str(body).ok()?;
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    v.get_mut("data").map(Value::take)
}

fn call(ctx: &AreaCtx<'_>, inbox: &Inbox, c: EngineCall) {
    let inbox = Arc::clone(inbox);
    ctx.engine().call(
        c,
        Box::new(move |r| {
            let d = r.ok().and_then(|b| data(&b));
            inbox.lock().unwrap_or_else(PoisonError::into_inner).push(d);
        }),
    );
}

fn danger(ctx: &AreaCtx<'_>, title: &str, desc: impl Into<String>) {
    ctx.toast(
        ToastOpts::new(title, desc.into())
            .tone(ToastTone::Danger)
            .timeout(6000.0),
    );
}

/// The end-of-job toast's line.
fn summary(j: &KbIngestJobView) -> String {
    let r = j.result.as_ref();
    let mut parts = vec![format!(
        "{} pages from {} sources",
        r.and_then(|r| r.pages_compiled).unwrap_or(0),
        r.and_then(|r| r.documents).unwrap_or(0)
    )];
    for (n, what) in [
        (r.and_then(|r| r.documents_quarantined), "docs quarantined"),
        (r.and_then(|r| r.pages_quarantined), "pages blocked"),
        (r.and_then(|r| r.errored), "failed to compile"),
    ] {
        if let Some(n) = n.filter(|n| *n > 0) {
            parts.push(format!("{n} {what}"));
        }
    }
    parts.join(" \u{b7} ")
}

impl Knowledge {
    /// "+" > Knowledge.
    pub(super) fn open(&mut self, ctx: &AreaCtx<'_>) {
        match self.step {
            Step::Idle => self.step = Step::Menu,
            Step::Menu => self.step = Step::Idle,
            _ => ctx.toast(ToastOpts::new(
                "An import is already running",
                "Let it finish first.",
            )),
        }
    }

    /// The popover at `anchor`, the folder dialog's result and the name prompt.
    pub(super) fn ui(&mut self, ui: &mut Ui, anchor: Rect, ctx: &AreaCtx<'_>) {
        self.drain(ui, ctx);
        match &mut self.step {
            Step::Idle | Step::Starting => {}
            Step::Menu => self.menu(ui, anchor, ctx),
            Step::Choosing(t) => match ctx.dialog_result(*t) {
                None => {}
                Some(FileDialogResult::Picked(p)) => {
                    let folder = p.to_string_lossy().into_owned();
                    // Either separator: the path is the OS's.
                    let last = folder
                        .rsplit(['\\', '/'])
                        .find(|s| !s.is_empty())
                        .unwrap_or("Imported KG")
                        .trim()
                        .to_owned();
                    self.step = Step::Naming {
                        folder,
                        name: last,
                        focus: true,
                    };
                    ui.ctx().request_repaint();
                }
                Some(FileDialogResult::Failed(why)) => {
                    danger(ctx, "Couldn't open the folder dialog", why);
                    self.step = Step::Idle;
                }
                Some(_) => self.step = Step::Idle,
            },
            Step::Naming { .. } => self.naming(ui, ctx),
            Step::Running { .. } => self.follow(ui, ctx),
        }
    }

    fn menu(&mut self, ui: &mut Ui, anchor: Rect, ctx: &AreaCtx<'_>) {
        let mut open = true;
        let mut add = false;
        let mut panel = false;
        Popover::new("composer-knowledge").prefer(Side::Above).show(
            ui.ctx(),
            anchor,
            &mut open,
            |ui| {
                ui.set_min_width(260.0);
                ui.strong("Knowledge");
                ui.weak("ground on your own notes");
                ui.add_space(6.0);
                add = ui.add(Button::new(ADD_VAULT).icon("folder")).clicked();
                ui.add_space(6.0);
                panel = ui.add(Button::new(OPEN_PANEL).icon("graph")).clicked();
                ui.add_space(6.0);
                ui.weak("The agent searches this automatically via knowledge_search");
                ui.weak("when a question needs your notes.");
            },
        );
        if add {
            self.step = Step::Choosing(ctx.file_dialog(FileDialog::PickFolder {
                title: "Choose a chat export or Obsidian markdown folder".to_owned(),
                default_path: None,
                button_label: "Use this folder".to_owned(),
            }));
        } else if panel {
            ctx.open(AreaId::KnowledgeFlat);
            self.step = Step::Idle;
        } else if !open {
            self.step = Step::Idle;
        }
    }

    fn naming(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Step::Naming {
            folder,
            name,
            focus,
        } = &mut self.step
        else {
            return;
        };
        let (mut save, mut cancel) = (false, false);
        let modal = Modal::new(Id::unique("composer-kg-name")).show(ui.ctx(), |ui| {
            ui.set_width(320.0);
            ui.heading("Name this knowledge graph");
            let r = text_field(ui, name, NAME_FIELD);
            if std::mem::take(focus) {
                r.request_focus();
            }
            save = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                cancel = ui.add(Button::new("Cancel")).clicked();
                save |= ui.add(Button::new("Save")).clicked();
            });
        });
        let name = name.trim().to_owned();
        if cancel || modal.should_close() {
            self.step = Step::Idle;
        } else if save && !name.is_empty() {
            let body = json!({ "path": folder, "name": name }).to_string();
            self.step = Step::Starting;
            call(
                ctx,
                &self.inbox,
                EngineCall::post("/api/kb/ingest-batch", body),
            );
        }
    }

    fn follow(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let Step::Running {
            job, next, asked, ..
        } = &mut self.step
        else {
            return;
        };
        let now = ui.input(|i| i.time);
        if !*asked && now >= *next {
            *asked = true;
            *next = now + POLL;
            // The id goes into a query string.
            let id: String = job
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                .collect();
            let path = format!("/api/kb/ingest-batch/status?jobId={id}");
            call(ctx, &self.inbox, EngineCall::get(&path));
        }
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(POLL));
    }

    fn drain(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for reply in replies {
            match std::mem::take(&mut self.step) {
                Step::Starting => {
                    let view =
                        reply.and_then(|d| serde_json::from_value::<KbIngestStartView>(d).ok());
                    match view {
                        Some(KbIngestStartView {
                            ok: true,
                            job_id: Some(job),
                            kg_name,
                            ..
                        }) => {
                            self.step = Step::Running {
                                job,
                                name: kg_name.unwrap_or_default(),
                                done: (0, 0),
                                next: ui.input(|i| i.time),
                                asked: false,
                                missed: 0,
                            };
                        }
                        other => danger(
                            ctx,
                            "Import didn't start",
                            other
                                .and_then(|v| v.error)
                                .unwrap_or_else(|| "Couldn't read that folder.".to_owned()),
                        ),
                    }
                }
                Step::Running {
                    job,
                    name,
                    done,
                    next,
                    missed,
                    ..
                } => {
                    let view =
                        reply.and_then(|d| serde_json::from_value::<KbIngestJobView>(d).ok());
                    let Some(j) = view else {
                        if missed + 1 < GIVE_UP {
                            self.step = Step::Running {
                                job,
                                name,
                                done,
                                next,
                                asked: false,
                                missed: missed + 1,
                            };
                        } else {
                            danger(
                                ctx,
                                "Import status unknown",
                                "LUCID's engine does not answer about it. Check the Knowledge panel later.",
                            );
                        }
                        continue;
                    };
                    self.land(j, job, name, next, ctx);
                }
                other => self.step = other,
            }
        }
    }

    fn land(
        &mut self,
        j: KbIngestJobView,
        job: String,
        name: String,
        next: f64,
        ctx: &AreaCtx<'_>,
    ) {
        match j.state {
            KbIngestJobState::Running => {
                self.step = Step::Running {
                    job,
                    name,
                    done: (j.documents, j.total_documents),
                    next,
                    asked: false,
                    missed: 0,
                };
            }
            KbIngestJobState::Failed => danger(
                ctx,
                "Import failed",
                j.error
                    .unwrap_or_else(|| "Something went wrong.".to_owned()),
            ),
            KbIngestJobState::Done | KbIngestJobState::Cancelled => {
                if !j.kg_id.is_empty() {
                    let body = json!({ "kgId": j.kg_id }).to_string();
                    ctx.engine()
                        .call(EngineCall::post("/api/kb/activate", body), Box::new(|_| {}));
                }
                let shown = if j.kg_name.is_empty() {
                    &name
                } else {
                    &j.kg_name
                };
                let title = if j.state == KbIngestJobState::Cancelled {
                    format!("\"{shown}\" partly seeded (stopped)")
                } else {
                    format!("\"{shown}\" seeded")
                };
                ctx.toast(ToastOpts::new(title, summary(&j)).timeout(7000.0));
            }
            _ => danger(ctx, "Import status unknown", "Check the Knowledge panel."),
        }
    }

    /// The running job's chip in the tools row; pressing it cancels.
    pub(super) fn chip_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Step::Running { job, done, .. } = &self.step else {
            return;
        };
        let total = if done.1 == 0 {
            "?".to_owned()
        } else {
            done.1.to_string()
        };
        let label = format!("Compiling knowledge graph {}/{total} \u{d7}", done.0);
        if ui
            .add(Button::new(&label).tip("Cancel|Stop the import; what is compiled stays"))
            .clicked()
        {
            let body = json!({ "jobId": job }).to_string();
            ctx.engine().call(
                EngineCall::post("/api/kb/ingest-batch/cancel", body),
                // The next status says what became of it.
                Box::new(|_| {}),
            );
        }
    }
}
