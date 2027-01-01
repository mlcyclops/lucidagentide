// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The header buttons and what opens from them: the views menu and KG picker (`kg_header.ts`),
//! the Data menu with import, vault export and CUI archive (`app.ts` `openKgDataMenu`), and the
//! Role KG Packs catalog (`kg_packs.ts`). Names and rows come from [`crate::kg_picker`].

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{Id, Modal, Rect, RichText, ScrollArea, TextEdit, Ui, vec2};
use lucid_api::knowledge::KgListView;
use lucid_api::personal::{
    ImportState as JobState, PersonalImportEstimate, PersonalImportJob, PersonalImportStart,
    PersonalScope, PersonalStatus,
};
use lucid_ui_kit::widgets::{
    Popover, ToastOpts, ToastTone, button, clipboard_menu, field_id, one_line_label,
};
use serde_json::{Value, json};

use super::{data, post, send};
use crate::areas::settings::fetch::Call;
use crate::areas::skills_plugins::market::{ImportLineInput, ImportState, format_import_line};
use crate::areas::{AreaCtx, DialogTicket, EngineCall, FileDialog, FileDialogResult};
use crate::kg_picker::{
    AI_EXTRACTION_DESC, AI_EXTRACTION_TITLE, KG_PACKS, KgViewState, MenuItem, data_menu,
    filter_kg_packs, licensing_label, no_graph_match, no_pack_match, picker_rows, tier_label,
    view_active, view_label, views_menu,
};

/// How often a running import is asked about.
const POLL: Duration = Duration::from_millis(1200);

pub(super) fn scope_word(scope: PersonalScope) -> &'static str {
    match scope {
        PersonalScope::Work => "work",
        PersonalScope::Personal => "personal",
        PersonalScope::Cui => "cui",
        PersonalScope::Combined => "combined",
        _ => "",
    }
}

/// What a header menu asked the view to do.
pub(super) enum Pick {
    Relate,
    Code,
    Kb,
    Kg(String),
}

#[derive(Default)]
enum Open {
    #[default]
    None,
    Views,
    Picker,
    Data,
}

/// An estimated import waiting for the user's choice.
struct Confirm {
    folder: String,
    estimate: PersonalImportEstimate,
    ai_first: bool,
}

#[derive(Default)]
enum Dialog {
    #[default]
    None,
    Packs,
    Import(Box<Confirm>),
    Cui,
}

#[derive(Default)]
enum Step {
    #[default]
    Idle,
    Choosing(DialogTicket),
    Estimating(String, Call),
    /// Waiting on the status that says whether the graph is empty.
    Counting(String, Box<PersonalImportEstimate>, Call),
    Starting(Call),
    Running {
        id: String,
        call: Call,
        job: Option<Box<PersonalImportJob>>,
        next: f64,
    },
}

#[derive(Default)]
pub(super) struct Menus {
    open: Open,
    dialog: Dialog,
    step: Step,
    export: Call,
    cui: Call,
    filter: String,
    packs_query: String,
    ai: bool,
    /// The picker opens once the list is in.
    want_picker: bool,
}

impl std::fmt::Debug for Menus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Menus").finish_non_exhaustive()
    }
}

fn danger(title: &str, why: impl Into<String>) -> ToastOpts {
    ToastOpts::new(title, why)
        .timeout(6000.0)
        .tone(ToastTone::Danger)
}

fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

fn menu_row(ui: &mut Ui, item: &MenuItem, color: Option<egui::Color32>) -> bool {
    // The bundled fonts have no check mark; the selected look carries it.
    let mut title = RichText::new(item.title.trim_end_matches(" \u{2713}")).strong();
    if let Some(c) = color {
        title = title.color(c);
    }
    let clicked = ui
        .horizontal(|ui| {
            let clicked = ui.add(egui::Button::selectable(item.on, title)).clicked();
            if item.on {
                check_mark(ui);
            }
            clicked
        })
        .inner;
    ui.label(RichText::new(item.desc).weak());
    clicked
}

/// The active row's check mark, painted: the bundled fonts have no U+2713.
fn check_mark(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
    let at = |x: f32, y: f32| rect.min + vec2(x, y);
    ui.painter().add(egui::Shape::line(
        vec![at(1.0, 6.5), at(4.5, 10.0), at(11.0, 2.0)],
        egui::Stroke::new(2.0, ui.visuals().text_color()),
    ));
}

/// The export summary toast both exports end with.
fn exported(ctx: &AreaCtx<'_>, r: Result<Value, String>, done: &str, failed: &str) {
    match r {
        Ok(v) if v["data"]["ok"].as_bool() == Some(true) => {
            let d = &v["data"];
            let line = format!(
                "{} files \u{b7} {} facts \u{b7} {}",
                d["files"].as_u64().unwrap_or(0),
                d["facts"].as_u64().unwrap_or(0),
                d["dest"].as_str().unwrap_or("")
            );
            ctx.toast(ToastOpts::new(done, line).timeout(8000.0));
        }
        other => {
            let why = match other {
                Ok(v) => v["data"]["error"]
                    .as_str()
                    .unwrap_or("Personalization is off or locked.")
                    .to_owned(),
                Err(why) => why,
            };
            ctx.toast(danger(failed, why));
        }
    }
}

impl Menus {
    /// The views, data and packs buttons, and whichever menu is open under one of them.
    pub(super) fn buttons(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        state: &KgViewState<'_>,
        kgs: Option<&KgListView>,
    ) -> Option<Pick> {
        let mut label = RichText::new(view_label(state).to_owned());
        if view_active(state) {
            label = label.color(ctx.palette().color("accent").unwrap_or_default());
        }
        let views = ui.add(egui::Button::new(label).min_size(vec2(0.0, 28.0)));
        views.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Graph views and tools")
        });
        let data = button(ui, "Data");
        if button(ui, "Packs").clicked() {
            self.dialog = Dialog::Packs;
            self.open = Open::None;
        }
        if views.clicked() {
            self.open = match self.open {
                Open::None | Open::Data => Open::Views,
                Open::Views | Open::Picker => Open::None,
            };
            self.want_picker = false;
        }
        if data.clicked() {
            self.open = match self.open {
                Open::Data => Open::None,
                _ => Open::Data,
            };
        }
        if self.want_picker && kgs.is_some() {
            self.want_picker = false;
            self.filter.clear();
            self.open = Open::Picker;
        }
        match self.open {
            Open::None => None,
            Open::Views => self.views_popover(ui, views.rect, state),
            Open::Picker => self.picker_popover(ui, views.rect, kgs?),
            Open::Data => {
                self.data_popover(ui, ctx, data.rect);
                None
            }
        }
    }

    fn views_popover(&mut self, ui: &Ui, anchor: Rect, state: &KgViewState<'_>) -> Option<Pick> {
        let mut open = true;
        let mut pick = None;
        Popover::new("kg-views").show(ui.ctx(), anchor, &mut open, |ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for item in views_menu(state) {
                if menu_row(ui, &item, None) {
                    pick = Some(match item.id {
                        "relate" => Pick::Relate,
                        "code" => Pick::Code,
                        _ => Pick::Kb,
                    });
                }
            }
        });
        if matches!(pick, Some(Pick::Kb)) {
            self.want_picker = true;
        }
        if !open || pick.is_some() {
            self.open = Open::None;
        }
        pick
    }

    fn picker_popover(&mut self, ui: &Ui, anchor: Rect, list: &KgListView) -> Option<Pick> {
        let mut open = true;
        let mut pick = None;
        Popover::new("kg-picker").show(ui.ctx(), anchor, &mut open, |ui| {
            ui.set_width(280.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            one_line_label(ui, &format!("Knowledge graphs ({})", list.kgs.len()));
            let mut filter = ui.add(
                TextEdit::singleline(&mut self.filter)
                    .id(field_id(ui, "Filter graphs"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Filter graphs\u{2026}"),
            );
            clipboard_menu(&mut filter, &mut self.filter);
            filter.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Filter graphs")
            });
            let rows = picker_rows(&list.kgs, list.active_id.as_deref(), &self.filter);
            if rows.is_empty() {
                ui.label(no_graph_match(&self.filter));
            }
            for row in rows {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // The badges first, so a long name truncates instead of pushing them out.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if row.read_only {
                            ui.label(RichText::new("Read-only").weak());
                        }
                        if let Some(badge) = row.badge {
                            ui.label(RichText::new(badge).weak());
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let name = row.label.trim_end_matches(" \u{2713}");
                            if ui
                                .add(egui::Button::selectable(row.active, name).truncate())
                                .clicked()
                            {
                                pick = Some(Pick::Kg(row.kg_id.clone()));
                            }
                            if row.active {
                                check_mark(ui);
                            }
                        });
                    });
                });
            }
        });
        if !open || pick.is_some() {
            self.open = Open::None;
        }
        pick
    }

    fn data_popover(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, anchor: Rect) {
        let mut open = true;
        let mut chosen = None;
        let red = ctx.palette().color("red");
        Popover::new("kg-data").show(ui.ctx(), anchor, &mut open, |ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let [import, export, cui] = data_menu();
            if menu_row(ui, &import, None) {
                chosen = Some(import.id);
            }
            ui.checkbox(&mut self.ai, AI_EXTRACTION_TITLE);
            ui.label(RichText::new(AI_EXTRACTION_DESC).weak());
            if menu_row(ui, &export, None) {
                chosen = Some(export.id);
            }
            if menu_row(ui, &cui, red) {
                chosen = Some(cui.id);
            }
        });
        match chosen {
            Some("import") => {
                if matches!(self.step, Step::Idle) {
                    self.step = Step::Choosing(ctx.file_dialog(FileDialog::PickFolder {
                        title: "Choose your ChatGPT / Claude / Gemini export folder".to_owned(),
                        default_path: None,
                        button_label: "Import from here".to_owned(),
                    }));
                } else {
                    ctx.toast(ToastOpts::new(
                        "An import is already running",
                        "Let it finish first.",
                    ));
                }
            }
            Some("export") => {
                ctx.toast(
                    ToastOpts::new(
                        "Exporting vault\u{2026}",
                        "Decrypting and writing your Obsidian notes.",
                    )
                    .timeout(1400.0),
                );
                self.export = post(ctx, "/api/personal/vault", &json!({}));
            }
            Some("cui") => self.dialog = Dialog::Cui,
            _ => {}
        }
        if !open || chosen.is_some() {
            self.open = Open::None;
        }
    }

    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.export.poll() {
            exported(ctx, r, "Vault exported", "Vault not exported");
        }
        if let Some(r) = self.cui.poll() {
            exported(ctx, r, "CUI archive written", "CUI archive not written");
        }
        self.step = match std::mem::take(&mut self.step) {
            Step::Idle => Step::Idle,
            Step::Choosing(t) => match ctx.dialog_result(t) {
                None => Step::Choosing(t),
                Some(FileDialogResult::Picked(path)) => {
                    let folder = path.to_string_lossy().into_owned();
                    let call = post(
                        ctx,
                        "/api/personal/import/estimate",
                        &json!({ "path": folder }),
                    );
                    Step::Estimating(folder, call)
                }
                Some(FileDialogResult::Failed(why)) => {
                    ctx.toast(danger("Couldn't open the folder dialog", why));
                    Step::Idle
                }
                Some(_) => Step::Idle,
            },
            Step::Estimating(folder, mut call) => match call.poll() {
                None => Step::Estimating(folder, call),
                Some(r) => match data::<PersonalImportEstimate>(r) {
                    Ok(e) if e.ok => {
                        let status = send(ctx, EngineCall::get("/api/personal"));
                        Step::Counting(folder, Box::new(e), status)
                    }
                    other => {
                        let why = other.map_or_else(
                            |why| why,
                            |e| {
                                e.error.unwrap_or_else(|| {
                                    "No conversations found in that export.".to_owned()
                                })
                            },
                        );
                        ctx.toast(danger("Couldn't read that export", why));
                        Step::Idle
                    }
                },
            },
            Step::Counting(folder, estimate, mut call) => match call.poll() {
                None => Step::Counting(folder, estimate, call),
                Some(r) => {
                    // A first import defaults to AI extraction; after that the menu decides.
                    let empty = data::<PersonalStatus>(r)
                        .ok()
                        .and_then(|s| s.counts)
                        .is_none_or(|c| c.work + c.personal + c.cui == 0);
                    self.dialog = Dialog::Import(Box::new(Confirm {
                        folder,
                        estimate: *estimate,
                        ai_first: empty || self.ai,
                    }));
                    Step::Idle
                }
            },
            Step::Starting(mut call) => match call.poll() {
                None => Step::Starting(call),
                Some(r) => match data::<PersonalImportStart>(r) {
                    Ok(PersonalImportStart {
                        ok: true,
                        job_id: Some(id),
                        ..
                    }) => Step::Running {
                        id,
                        call: Call::default(),
                        job: None,
                        next: 0.0,
                    },
                    other => {
                        let why = other.map_or_else(
                            |why| why,
                            |s| {
                                s.error
                                    .unwrap_or_else(|| "Couldn't read that folder.".to_owned())
                            },
                        );
                        ctx.toast(danger("Import didn't start", why));
                        Step::Idle
                    }
                },
            },
            Step::Running {
                id,
                call,
                job,
                next,
            } => Self::poll_job(ctx, id, call, job, next),
        };
    }

    fn poll_job(
        ctx: &AreaCtx<'_>,
        id: String,
        mut call: Call,
        mut job: Option<Box<PersonalImportJob>>,
        mut next: f64,
    ) -> Step {
        if let Some(r) = call.poll() {
            let Ok(j) = data::<PersonalImportJob>(r) else {
                ctx.toast(danger(
                    "Lost track of the import",
                    "Open the graph again to see what landed.",
                ));
                return Step::Idle;
            };
            match j.state {
                JobState::Running => job = Some(Box::new(j)),
                JobState::Failed => {
                    let why = j
                        .error
                        .unwrap_or_else(|| "Something went wrong.".to_owned());
                    ctx.toast(danger("Import failed", why));
                    return Step::Idle;
                }
                _ => {
                    let title = if j.state == JobState::Cancelled {
                        "Import stopped"
                    } else {
                        "Import finished"
                    };
                    let line = format!("{} facts from {} messages", j.learned, j.messages);
                    ctx.toast(ToastOpts::new(title, line).timeout(7000.0));
                    return Step::Idle;
                }
            }
        }
        let now = now_ms();
        if !call.busy() && now >= next {
            next = now + f64::from(u32::try_from(POLL.as_millis()).unwrap_or(1200));
            call.send(
                ctx,
                EngineCall::get(format!(
                    "/api/personal/import/status?jobId={}",
                    lucid_api::knowledge::encode_uri_component(&id)
                )),
            );
        }
        Step::Running {
            id,
            call,
            job,
            next,
        }
    }

    /// The running-import line and whichever dialog is up.
    pub(super) fn modals(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.import_line(ui, ctx);
        match std::mem::take(&mut self.dialog) {
            Dialog::None => {}
            Dialog::Packs => self.packs(ui, ctx),
            Dialog::Import(c) => self.confirm_import(ui, ctx, c),
            Dialog::Cui => self.confirm_cui(ui, ctx),
        }
    }

    fn import_line(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Step::Running { id, job, .. } = &self.step else {
            return;
        };
        ui.ctx().request_repaint_after(POLL);
        let Some(j) = job else { return };
        let line = format_import_line(&ImportLineInput {
            state: ImportState::Running,
            messages: j.messages,
            total_messages: j.total_messages,
            learned: j.learned,
            blocked: j.blocked,
            #[expect(
                clippy::cast_precision_loss,
                clippy::as_conversions,
                reason = "epoch milliseconds"
            )]
            updated_at: Some(j.updated_at as f64),
            #[expect(
                clippy::cast_precision_loss,
                clippy::as_conversions,
                reason = "epoch milliseconds"
            )]
            cancel_requested_at: j.cancel_requested_at.map(|t| t as f64),
            now: now_ms(),
        });
        // Over the graph's own side panel.
        egui::Area::new(Id::unique("kg-import"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -16.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        one_line_label(ui, &line.line);
                        if button(ui, "Stop import").clicked() {
                            ctx.engine().call(
                                EngineCall::post(
                                    "/api/personal/import/cancel",
                                    json!({ "jobId": id }).to_string(),
                                ),
                                Box::new(|_| {}),
                            );
                        }
                    });
                });
            });
    }

    fn confirm_import(&mut self, ui: &Ui, ctx: &AreaCtx<'_>, confirm: Box<Confirm>) {
        let mut chosen = None;
        let mut cancel = false;
        lucid_ui_kit::parts::ask_question(ui.ctx());
        let modal = Modal::new(Id::unique("kg-import-confirm")).show(ui.ctx(), |ui| {
            ui.set_max_width(420.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(
                RichText::new(format!(
                    "Import {} conversations?",
                    confirm.estimate.conversations.unwrap_or(0)
                ))
                .strong(),
            );
            ui.label(format!(
                "{} of your messages will seed your private, encrypted graph. AI extraction uses your model quota and is capped at 500 messages; Quick is free, instant and lower quality.",
                confirm.estimate.user_messages.unwrap_or(0)
            ));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut buttons = [("AI extraction", true), ("Quick (free)", false)];
                if !confirm.ai_first {
                    buttons.reverse();
                }
                for (label, model) in buttons {
                    if button(ui, label).clicked() {
                        chosen = Some(model);
                    }
                }
                cancel = button(ui, "Cancel").clicked();
            });
        });
        if let Some(model) = chosen {
            let body = json!({ "path": confirm.folder, "model": model });
            self.step = Step::Starting(post(ctx, "/api/personal/import", &body));
        } else if !cancel && !modal.should_close() {
            self.dialog = Dialog::Import(confirm);
        }
    }

    fn confirm_cui(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let mut go = false;
        let mut cancel = false;
        lucid_ui_kit::parts::ask_question(ui.ctx());
        let modal = Modal::new(Id::unique("kg-cui-confirm")).show(ui.ctx(), |ui| {
            ui.set_max_width(420.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.label(RichText::new("CUI archive \u{b7} National Archives").strong());
            ui.label("Exports ONLY the CUI compartment into a CUI-marked, records-managed package (SHA-256 manifest). Designation and records-schedule fields are scaffolded for an authorized CUI/records officer to complete. Continue?");
            ui.label(RichText::new("32 CFR 2002 \u{b7} NARA records management \u{b7} audited").weak());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                cancel = button(ui, "Cancel").clicked();
                go = button(ui, "Export CUI archive").clicked();
            });
        });
        if go {
            self.cui = post(ctx, "/api/personal/cui-archive", &json!({}));
        } else if !cancel && !modal.should_close() {
            self.dialog = Dialog::Cui;
        }
    }

    fn packs(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let mut close = false;
        let screen = ui.ctx().content_rect().size();
        let modal = Modal::new(Id::unique("kg-packs")).show(ui.ctx(), |ui| {
            ui.set_width((screen.x - 80.0).min(620.0));
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Role KG Packs").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = button(ui, "Close").clicked();
                });
            });
            ui.label("Curated, role-specific knowledge graphs. Packs are delivered by the LUCID add-on; \"Get pack\" opens the product page.");
            let mut search = ui.add(
                TextEdit::singleline(&mut self.packs_query)
                    .id(field_id(ui, "Search role packs"))
                    .desired_width(f32::INFINITY)
                    .hint_text("Search role packs\u{2026}"),
            );
            clipboard_menu(&mut search, &mut self.packs_query);
            search.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search role packs")
            });
            ScrollArea::vertical()
                .max_height((screen.y - 260.0).max(160.0))
                .show(ui, |ui| {
                    let shown = filter_kg_packs(KG_PACKS, &self.packs_query);
                    if shown.is_empty() {
                        ui.label(no_pack_match(&self.packs_query));
                    }
                    for pack in shown {
                        ui.separator();
                        ui.label(RichText::new(pack.name).strong());
                        ui.label(
                            RichText::new(format!(
                                "{} \u{b7} {} \u{b7} {}",
                                tier_label(pack.tier),
                                licensing_label(pack.licensing),
                                pack.role
                            ))
                            .weak(),
                        );
                        ui.label(pack.desc);
                        ui.label(
                            RichText::new(format!("{} \u{b7} {}", pack.highlights, pack.author))
                                .weak(),
                        );
                        let get = button(ui, "Get pack");
                        get.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                true,
                                format!("Get pack: {}", pack.name),
                            )
                        });
                        if get.clicked() && ctx.open_external(pack.url).is_err() {
                            ctx.toast(danger("Couldn't open the product page", pack.url));
                        }
                    }
                });
        });
        if !close && !modal.should_close() {
            self.dialog = Dialog::Packs;
        }
    }
}
