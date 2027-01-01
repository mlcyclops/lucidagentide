// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Session history export and import (`desktop/renderer/session_transfer_ui.ts`, P-SESSXFER.1):
//! the History menu, the export dialog, the report of sessions left out, and the import result.
//!
//! The engine builds, scans and writes. This side picks the scope, checks the marking, refuses a
//! file too large to be a history before reading it, and saves or reads through the native dialogs.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{
    Align, Button, ComboBox, Id, Key, Label, Layout, Modal, Modifiers, Rect, RichText, Role,
    ScrollArea, Ui, WidgetInfo, pos2, vec2,
};
use lucid_api::sessions::{ExportScope, HistoryExport, HistoryImport, HistoryTransferInfo};
use lucid_ui_kit::widgets::{Popover, ToastAction, ToastOpts, ToastTone, button, text_field_hint};
use serde::de::DeserializeOwned;
use serde_json::json;

use super::sessions::reply_data;
use super::view::color;
use crate::areas::{AreaCtx, DialogTicket, EngineCall, FileDialog, FileDialogResult, FileFilter};

/// The engine's cap (`session_transfer.MAX_HISTORY_BYTES`); a bigger file is refused unread.
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MARKING: usize = 200;
const MARKING_ERROR: &str = "The marking must be plain ASCII on one line, at most 200 characters.";
const IMPORTED: &str = "History imported";
const NOT_IMPORTED: &str = "Nothing imported";
const NO_ANSWER: &str = "The engine did not answer.";
const EXPORT_NOTE: &str = "One plain-text .lucidhistory.json file that imports into any LUCID Agent IDE, the Tahiti edition included, with no network. Each session is scanned first; your home folder path and anything shaped like a key or token are removed.";
const LEFT_OUT_NOTE: &str = "These sessions are not in the file as they are here. One the scanner blocked is logged in the Security panel.";
const DIALOG_W: f32 = 520.0;
/// Width of the labels in front of the export dialog's two fields.
const LABEL_W: f32 = 84.0;
const ROW_H: f32 = 28.0;
/// The result dialog's height until it has been drawn once.
const OUTCOME_H: f32 = 240.0;

/// The request got no usable answer.
#[derive(Debug, Clone, Copy)]
pub(super) struct Unanswered;

/// An engine reply to land: empty until the engine answered.
pub(super) type Slot<T> = Arc<Mutex<Option<Result<T, Unanswered>>>>;

/// Sends `call` and reads the envelope's `data` into the returned slot. Dropping the slot drops
/// a late reply.
pub(super) fn ask<T: DeserializeOwned + Send + 'static>(
    ctx: &AreaCtx<'_>,
    call: EngineCall,
) -> Slot<T> {
    let slot = Slot::default();
    let out = Arc::clone(&slot);
    ctx.engine().call(
        call,
        Box::new(move |r| {
            let data = r.ok().as_deref().and_then(reply_data);
            *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(
                data.and_then(|d| serde_json::from_value(d).ok())
                    .ok_or(Unanswered),
            );
        }),
    );
    slot
}

/// The reply, once it came.
pub(super) fn take<T>(slot: &Slot<T>) -> Option<Result<T, Unanswered>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// `n session(s)`.
pub(super) fn sessions(n: u32) -> String {
    format!("{n} session{}", if n == 1 { "" } else { "s" })
}

/// The toast for a request the engine never answered.
pub(super) fn no_answer(title: &str) -> ToastOpts {
    ToastOpts::new(title, NO_ANSWER)
        .tone(ToastTone::Warn)
        .timeout(5000.0)
        .action(ToastAction::new("OK"))
}

#[derive(Debug, Default)]
pub(super) struct Transfer {
    /// The History button's rect while its menu is open.
    menu: Option<Rect>,
    /// What "Export history..." asked before its dialog opens.
    info: Option<Slot<HistoryTransferInfo>>,
    export: Option<Export>,
    /// Sessions the scanner left out of an export: name and reason.
    left_out: Option<Vec<(String, String)>>,
    /// The import file dialog.
    picking: Option<DialogTicket>,
    /// What the file readers found, waiting for the UI thread.
    reading: Arc<Mutex<Vec<FileRead>>>,
    imports: Vec<Slot<HistoryImport>>,
    outcome: Option<Outcome>,
    /// The result dialog's measured height.
    height: Option<f32>,
    /// Wakes the window from a reader thread, and after a result lands off screen.
    egui: egui::Context,
}

/// A step of reading a picked history file off the UI thread.
#[derive(Debug)]
enum FileRead {
    /// The file passed the size check and is being read.
    Started(String),
    /// The request body, `None` when the file is over the cap.
    Done(std::io::Result<Option<Body>>),
}

/// An import request body. Never printed: it is the whole history.
struct Body(String);

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Body({} bytes)", self.0.len())
    }
}

/// The export dialog.
#[derive(Debug)]
struct Export {
    info: HistoryTransferInfo,
    /// 0 is the project, `i` the lane `i - 1`.
    scope: usize,
    marking: String,
    images: bool,
    error: Option<String>,
    step: Step,
    /// The scope picker takes focus when the dialog opens.
    focus: bool,
}

#[derive(Debug)]
enum Step {
    Choose,
    Scanning(Slot<HistoryExport>),
    /// The save dialog is open. The report's `file` went to it.
    Saving {
        ticket: DialogTicket,
        report: HistoryExport,
    },
}

/// The import result dialog.
#[derive(Debug)]
struct Outcome {
    ok: bool,
    /// Where the file came from; only for a file that passed.
    from: String,
    /// The counts, or why nothing was imported.
    summary: String,
    rows: Vec<(String, String)>,
    focus: bool,
}

impl Outcome {
    fn refused(why: &str) -> Self {
        Self {
            ok: false,
            from: String::new(),
            summary: why.to_owned(),
            rows: Vec::new(),
            focus: true,
        }
    }

    fn of(r: &HistoryImport) -> Self {
        let failures = |list: &[lucid_api::sessions::TransferFailure], what: &str| {
            list.iter()
                .map(|f| (f.id.clone(), format!("{what}: {}", f.reason)))
                .collect::<Vec<_>>()
        };
        let mut rows = failures(&r.blocked, "quarantined");
        rows.extend(r.conflicts.iter().map(|id| {
            let note = "a different session with this id is here; yours was kept";
            (id.clone(), note.to_owned())
        }));
        rows.extend(failures(&r.failed, "not written"));
        if !r.ok {
            return Self {
                rows,
                ..Self::refused(r.error.as_deref().unwrap_or_default())
            };
        }
        let from = r.project.as_ref().filter(|p| !p.is_empty()).map(|project| {
            let marking = r
                .marking
                .as_ref()
                .filter(|m| !m.is_empty())
                .map_or_else(String::new, |m| format!(" ({m})"));
            let day: String = r
                .created_at
                .iter()
                .flat_map(|d| d.chars())
                .take(10)
                .collect();
            format!("From {project}{marking}, exported {day}. ")
        });
        let conflicts = r.conflicts.len();
        Self {
            ok: true,
            from: from.unwrap_or_default(),
            summary: format!(
                "{} imported \u{b7} {} already here \u{b7} {conflicts} id conflict{} \u{b7} {} quarantined",
                r.imported.len(),
                r.skipped.len(),
                if conflicts == 1 { "" } else { "s" },
                r.blocked.len(),
            ),
            rows,
            focus: true,
        }
    }
}

/// The lines of an export report that need saying: sessions not in the file, or in it with a value replaced.
fn left_out(r: &HistoryExport) -> Vec<(String, String)> {
    r.report
        .iter()
        .filter(|l| match l.status.as_str() {
            "blocked" | "left_out" => true,
            "exported" => l.reason.is_some(),
            _ => false,
        })
        .map(|l| {
            let name = if l.title.is_empty() { &l.id } else { &l.title };
            let why = l.reason.clone().unwrap_or_else(|| "blocked".to_owned());
            (name.clone(), why)
        })
        .collect()
}

/// A history file's text; `Ok(None)` when it is over the cap. Only a regular file is opened, so
/// a FIFO or device never blocks. As the browser's `File.text()`: lossy UTF-8 without a BOM.
fn read_history(path: &Path) -> std::io::Result<Option<String>> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&bytes);
    Ok(Some(
        text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned(),
    ))
}

impl Transfer {
    /// A press on the History button.
    pub(super) fn toggle_menu(&mut self, anchor: Rect) {
        self.menu = self.menu.map_or(Some(anchor), |_| None);
    }

    /// Lands replies and dialog answers, drawn or not. True when the session list should reload.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        if let Some(info) = self.info.as_ref().and_then(take) {
            self.info = None;
            match info {
                Ok(info) => {
                    self.export = Some(Export {
                        info,
                        scope: 0,
                        marking: String::new(),
                        images: false,
                        error: None,
                        step: Step::Choose,
                        focus: true,
                    });
                }
                Err(Unanswered) => ctx.toast(no_answer("Export history")),
            }
        }
        self.land_export(ctx);
        self.land_import(ctx)
    }

    fn land_export(&mut self, ctx: &AreaCtx<'_>) {
        let Some(export) = &mut self.export else {
            return;
        };
        match &export.step {
            Step::Choose => {}
            Step::Scanning(slot) => {
                let Some(reply) = take(slot) else { return };
                export.step = Step::Choose;
                let Ok(mut r) = reply else {
                    export.error = Some(NO_ANSWER.to_owned());
                    return;
                };
                let built = r.file.take().zip(r.filename.take()).filter(|_| r.ok);
                let Some((text, default_name)) = built else {
                    export.error = Some(
                        r.error
                            .take()
                            .unwrap_or_else(|| "Nothing was exported.".to_owned()),
                    );
                    self.left_out = Some(left_out(&r)).filter(|rows| !rows.is_empty());
                    return;
                };
                let ticket = ctx.file_dialog(FileDialog::SaveText {
                    title: "Save the session history".to_owned(),
                    default_name,
                    filters: vec![FileFilter::new("LUCID session history", ["json"])],
                    text,
                });
                export.step = Step::Saving { ticket, report: r };
            }
            Step::Saving { ticket, .. } => {
                let Some(saved) = ctx.dialog_result(*ticket) else {
                    return;
                };
                let Step::Saving { report, .. } = std::mem::replace(&mut export.step, Step::Choose)
                else {
                    return;
                };
                match saved {
                    FileDialogResult::Picked(path) => {
                        let blocked = match report.blocked {
                            0 => String::new(),
                            n => format!(" {n} blocked by the scanner."),
                        };
                        ctx.toast(
                            ToastOpts::new(
                                format!("Exported {}", sessions(report.exported)),
                                format!("Saved to {}.{blocked}", path.display()),
                            )
                            .timeout(6000.0),
                        );
                        self.export = None;
                        self.left_out = Some(left_out(&report)).filter(|rows| !rows.is_empty());
                    }
                    FileDialogResult::Failed(why) => {
                        export.error = Some(format!("Not saved: {why}"));
                    }
                    // Cancelled: the dialog stays, to try again.
                    _ => {}
                }
            }
        }
    }

    fn land_import(&mut self, ctx: &AreaCtx<'_>) -> bool {
        if let Some(ticket) = self.picking
            && let Some(picked) = ctx.dialog_result(ticket)
        {
            self.picking = None;
            match picked {
                FileDialogResult::Picked(path) => self.import(path),
                FileDialogResult::Failed(why) => ctx.toast(
                    ToastOpts::new("Import history", why)
                        .tone(ToastTone::Warn)
                        .timeout(5000.0),
                ),
                _ => {}
            }
        }
        self.land_reads(ctx);
        let mut reload = false;
        let mut landed = None;
        self.imports.retain(|slot| {
            let Some(reply) = take(slot) else { return true };
            landed = Some(match reply {
                Ok(r) => {
                    reload |= r.ok && !r.imported.is_empty();
                    Outcome::of(&r)
                }
                Err(Unanswered) => Outcome::refused(NO_ANSWER),
            });
            false
        });
        if let Some(outcome) = landed {
            self.show(outcome);
        }
        reload
    }

    /// Opens the result dialog. The shell shows it on its next frame, whatever screen is up.
    fn show(&mut self, outcome: Outcome) {
        self.outcome = Some(outcome);
        self.height = None;
        self.egui.request_repaint();
    }

    /// Reads and encodes the picked file on its own thread, as `await f.text()`: up to 64 MB,
    /// or a stalled mount, must not freeze the window.
    fn import(&self, path: PathBuf) {
        let inbox = Arc::clone(&self.reading);
        let egui = self.egui.clone();
        std::thread::spawn(move || {
            let push = |read: FileRead| {
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(read);
                egui.request_repaint();
            };
            if std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES) {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                push(FileRead::Started(name.into_owned()));
            }
            let body = read_history(&path)
                .map(|text| text.map(|text| Body(json!({ "file": text }).to_string())));
            push(FileRead::Done(body));
        });
    }

    fn land_reads(&mut self, ctx: &AreaCtx<'_>) {
        let reads =
            std::mem::take(&mut *self.reading.lock().unwrap_or_else(PoisonError::into_inner));
        for read in reads {
            match read {
                FileRead::Started(name) => ctx.toast(
                    ToastOpts::new(
                        "Importing history",
                        format!("Checking {name}: format, hashes, then the scanner."),
                    )
                    .tone(ToastTone::Info)
                    .timeout(3000.0),
                ),
                FileRead::Done(Ok(Some(Body(body)))) => self
                    .imports
                    .push(ask(ctx, EngineCall::post("/api/sessions/import", body))),
                FileRead::Done(Ok(None)) => self.show(Outcome::refused(
                    "That file is larger than any LUCID history file.",
                )),
                FileRead::Done(Err(_)) => {
                    self.show(Outcome::refused("That file could not be read."));
                }
            }
        }
    }

    /// The menu and the export's two dialogs. The import result goes to the shell's dialog slot.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.menu_ui(ui, ctx);
        self.export_ui(ui, ctx);
        self.left_out_ui(ui);
    }

    fn menu_ui(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let Some(anchor) = self.menu else { return };
        let mut open = true;
        let mut export = None;
        Popover::new("lucid-history-menu").show(ui.ctx(), anchor, &mut open, |ui| {
            ui.set_width(230.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                for (label, is_export) in [
                    ("Export history\u{2026}", true),
                    ("Import history\u{2026}", false),
                ] {
                    let item = Button::new(label).frame(false).min_size(vec2(0.0, ROW_H));
                    if ui.add(item).clicked() {
                        export = Some(is_export);
                    }
                }
            });
        });
        match export {
            Some(true) => {
                self.info = Some(ask(ctx, EngineCall::get("/api/sessions/transfer")));
            }
            Some(false) => {
                self.egui = ui.ctx().clone();
                self.picking = Some(ctx.file_dialog(FileDialog::PickFile {
                    title: "Choose a session history file".to_owned(),
                    filters: vec![FileFilter::new("LUCID session history", ["json"])],
                }));
            }
            None => {}
        }
        if !open || export.is_some() {
            self.menu = None;
        }
    }

    fn export_ui(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let Some(export) = &mut self.export else {
            return;
        };
        let saving = matches!(export.step, Step::Saving { .. });
        let mut send = false;
        let mut cancel = false;
        lucid_ui_kit::parts::ask_question(ui.ctx());
        let modal = Modal::new(Id::unique("lucid-history-export")).show(ui.ctx(), |ui| {
            ui.set_width(dialog_width(ui));
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.heading("Export session history");
            ui.add(Label::new(RichText::new(EXPORT_NOTE).weak()).wrap());
            fields(ui, export);
            ui.checkbox(
                &mut export.images,
                "Include images (keep off for a cross domain transfer)",
            );
            if let Some(error) = &export.error {
                let red = color(ctx.palette(), "red", ui);
                ui.add(Label::new(RichText::new(error).color(red)).wrap());
            }
            let size = vec2(ui.available_width(), ROW_H);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let label = if matches!(export.step, Step::Scanning(_)) {
                    "Scanning\u{2026}"
                } else {
                    "Export"
                };
                let idle = matches!(export.step, Step::Choose);
                send = ui
                    .add_enabled_ui(idle, |ui| button(ui, label))
                    .inner
                    .clicked();
                cancel = ui
                    .add_enabled_ui(!saving, |ui| button(ui, "Cancel"))
                    .inner
                    .clicked();
            });
        });
        // While the save dialog is open its answer is still owed, so the dialog stays.
        if cancel || (!saving && modal.should_close()) {
            self.export = None;
        } else if send {
            start_export(export, ctx);
        }
    }

    fn left_out_ui(&mut self, ui: &Ui) {
        let Some(rows) = &self.left_out else { return };
        let mut ok = false;
        let modal = Modal::new(Id::unique("lucid-history-left-out")).show(ui.ctx(), |ui| {
            ui.set_width(dialog_width(ui));
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.heading("Export report");
            ui.add(Label::new(RichText::new(LEFT_OUT_NOTE).weak()).wrap());
            list(ui, rows);
            ok = ok_button(ui).clicked();
        });
        if ok || modal.should_close() {
            self.left_out = None;
        }
    }

    /// Whether the import result waits to be shown.
    pub(super) fn has_dialog(&self) -> bool {
        self.outcome.is_some()
    }

    /// The heading of the open import result.
    pub(super) fn title(&self) -> Option<&'static str> {
        self.outcome
            .as_ref()
            .map(|o| if o.ok { IMPORTED } else { NOT_IMPORTED })
    }

    /// Where the import result goes: centred, over whatever screen is up.
    pub(super) fn rect(&self, window: Rect) -> Option<Rect> {
        self.outcome.as_ref()?;
        let width = DIALOG_W.min(window.width() - 32.0);
        let height = self.height.unwrap_or(OUTCOME_H);
        let top = (window.center().y - height / 2.0).max(window.min.y + 8.0);
        Some(Rect::from_min_size(
            pos2(window.center().x - width / 2.0, top),
            vec2(width, window.max.y - top),
        ))
    }

    /// Draws the import result. True when it closed.
    pub(super) fn dialog_ui(&mut self, ui: &mut Ui) -> bool {
        let Some(outcome) = &mut self.outcome else {
            return true;
        };
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 8.0;
        if outcome.ok {
            ui.heading(IMPORTED);
            let note = format!(
                "{}Imported sessions are marked imported and untrusted in the list.",
                outcome.from
            );
            ui.add(Label::new(RichText::new(note).weak()).wrap());
        } else {
            ui.heading(NOT_IMPORTED);
        }
        ui.add(Label::new(&outcome.summary).wrap());
        if !outcome.rows.is_empty() {
            list(ui, &outcome.rows);
        }
        let response = ok_button(ui);
        if std::mem::take(&mut outcome.focus) {
            response.request_focus();
        }
        let close =
            response.clicked() || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let height = ui.min_rect().height() + 16.0;
        if self.height.replace(height) != Some(height) {
            ui.ctx().request_repaint();
        }
        if close {
            self.outcome = None;
        }
        close
    }
}

fn dialog_width(ui: &Ui) -> f32 {
    DIALOG_W.min(ui.ctx().content_rect().width() - 48.0)
}

/// The scope picker and the marking, each after its label.
fn fields(ui: &mut Ui, export: &mut Export) {
    let Export {
        info,
        scope,
        marking,
        focus,
        ..
    } = export;
    let names: Vec<String> = std::iter::once(format!(
        "This project: {} ({})",
        info.project,
        sessions(info.sessions)
    ))
    .chain(
        info.lanes
            .iter()
            .map(|l| format!("Agent: {} ({})", l.name, sessions(l.sessions))),
    )
    .collect();
    field(ui, "Sessions", |ui| {
        let selected = names.get(*scope).cloned().unwrap_or_default();
        let width = ui.available_width();
        let picker = ComboBox::from_id_salt("history-scope")
            .width(width)
            .truncate()
            .selected_text(&selected)
            .show_ui(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    ui.selectable_value(scope, i, name);
                }
            })
            .response;
        picker.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::ComboBox, true, "Which sessions to export");
            info.current_text_value = Some(selected.clone());
            info
        });
        if std::mem::take(focus) {
            picker.request_focus();
        }
    });
    field(ui, "Marking", |ui| {
        ui.spacing_mut().text_edit_width = ui.available_width();
        let changed = text_field_hint(
            ui,
            marking,
            "Classification marking (optional)",
            "Optional, e.g. UNCLASSIFIED",
        )
        .changed();
        // `maxlength`.
        if changed && let Some((end, _)) = marking.char_indices().nth(MAX_MARKING) {
            marking.truncate(end);
        }
    });
}

fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let size = vec2(LABEL_W, ROW_H);
        ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(LABEL_W);
            ui.label(label);
        });
        add(ui);
    });
}

/// Checks the marking and asks the engine to build the file.
fn start_export(export: &mut Export, ctx: &AreaCtx<'_>) {
    let marking = export.marking.trim();
    if marking.len() > MAX_MARKING || !marking.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        export.error = Some(MARKING_ERROR.to_owned());
        return;
    }
    let lane = export.scope.checked_sub(1);
    let scope = match lane.and_then(|i| export.info.lanes.get(i)) {
        Some(lane) => ExportScope::Lane {
            lane_id: lane.id.clone(),
        },
        None => ExportScope::Project,
    };
    let body = json!({ "scope": scope, "marking": marking, "includeImages": export.images });
    export.error = None;
    export.step = Step::Scanning(ask(
        ctx,
        EngineCall::post("/api/sessions/export", body.to_string()),
    ));
}

/// Name and note lines, each cut with an ellipsis (the full text on hover).
fn list(ui: &mut Ui, rows: &[(String, String)]) {
    // Fixed-height rows: a file can name thousands, so only those on screen are laid out.
    let area = ScrollArea::vertical().max_height(220.0);
    area.show_rows(ui, ROW_H, rows.len(), |ui, shown| {
        for (name, note) in &rows[shown] {
            let size = vec2(ui.available_width(), ROW_H);
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                let width = ui.available_width() * 0.4;
                let size = vec2(width, ROW_H);
                ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(width);
                    ui.add(Label::new(name).truncate());
                });
                ui.add(Label::new(RichText::new(note).weak()).truncate());
            });
        }
    });
}

fn ok_button(ui: &mut Ui) -> egui::Response {
    let size = vec2(ui.available_width(), ROW_H);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        button(ui, "OK")
    })
    .inner
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_history_file_is_read_off_the_ui_thread_and_wakes_the_window() {
        let path = std::env::temp_dir().join(format!("lucid-read-{}.json", std::process::id()));
        std::fs::write(&path, "{}").expect("write");
        let transfer = Transfer::default();
        let (woke, woken) = mpsc::channel();
        let woke = Mutex::new(woke);
        transfer.egui.set_request_repaint_callback(move |_| {
            let woke = woke.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = woke.send(std::thread::current().id());
        });
        transfer.import(path.clone());
        // No engine reply wakes the window after a read, so the reader has to.
        let by = woken.recv_timeout(Duration::from_secs(10)).expect("woken");
        assert_ne!(by, std::thread::current().id());
        let _ = std::fs::remove_file(path);
    }
}
