// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-ATTACH.1 (ADR-0598): a prompt bar's "+" button and its menu (`plusMenuItems`,
//! `mountPlusMenu`, `plusButtonTip` in `desktop/renderer/attach_ui.ts`). Arrows move, Home/End
//! jump, Enter or Space picks, Esc closes and returns focus to the button, Tab closes. The menu
//! opens above the bar.
//!
//! Add files and Add folder open the system dialog ([`AreaCtx::file_dialog`]); what is picked is
//! added as a drop is, and a cancel adds nothing. Where no dialog can open, a small path field
//! under the bar takes a typed or pasted path instead.

use std::path::Path;

use egui::accesskit::Role;
use egui::{Button, Key, Modifiers, Response, RichText, Ui, WidgetInfo, vec2};
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::tip_text::tip_value;
use lucid_ui_kit::widgets::{Popover, button, one_line_label, text_field, tooltip};

use super::kinds::limits;
use super::tray::{AddFrom, PickedFile, folder_files};
use crate::areas::{AreaCtx, DialogTicket, FileDialog, FileDialogResult};

/// One row of the "+" menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of rows in attach_ui.ts"
)]
pub enum PlusItemId {
    /// Add files or photos.
    Files,
    /// Add folder.
    Folder,
    /// Knowledge.
    Knowledge,
    /// Skills.
    Skills,
    /// Connectors (MCP).
    Connectors,
}

/// What a bar's "+" menu offers (`PlusMenuConfig`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlusMenuConfig {
    /// The rows, in the order every bar shows them.
    pub items: Vec<PlusItemId>,
}

impl PlusMenuConfig {
    /// The main composer: every row.
    #[must_use]
    pub fn full() -> Self {
        Self {
            items: vec![
                PlusItemId::Files,
                PlusItemId::Folder,
                PlusItemId::Knowledge,
                PlusItemId::Skills,
                PlusItemId::Connectors,
            ],
        }
    }

    /// Ask Lucid: files and Knowledge only.
    #[must_use]
    pub fn ask_lucid() -> Self {
        Self {
            items: vec![PlusItemId::Files, PlusItemId::Knowledge],
        }
    }

    /// Whether the menu has Add folder (a folder drop note points at it).
    #[must_use]
    pub fn has_folder(&self) -> bool {
        self.items.contains(&PlusItemId::Folder)
    }
}

/// The shortcut text for `key` (`modCombo`): `Cmd+U` on a Mac, `Ctrl+U` elsewhere. The web UI shows `⌘U`, but
/// the bundled egui fonts have no U+2318 glyph and epaint panics on it.
#[must_use]
pub fn mod_combo(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("Cmd+{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

/// Accessible name of the "+" button (`#ctPlus` aria-label).
pub const PLUS_BUTTON_NAME: &str = "Add files and more";
/// Accessible name of the menu.
pub const MENU_LABEL: &str = "Add to this prompt";

/// The "+" button's tooltip (`plusButtonTip`): the full text when the menu has Skills.
#[must_use]
pub fn plus_button_tip(cfg: &PlusMenuConfig) -> String {
    let desc = if cfg.items.contains(&PlusItemId::Skills) {
        "Files, photos or a folder, and quick access to Knowledge, Skills and Connectors."
    } else {
        "Files or photos, and quick access to Knowledge."
    };
    tip_value(&format!("Add \u{b7} {}", mod_combo("U")), Some(desc))
}

/// A row's label, tip and shortcut (`plusMenuItems`).
#[must_use]
pub fn item_text(id: PlusItemId) -> (&'static str, String, Option<String>) {
    match id {
        PlusItemId::Files => (
            "Add files or photos",
            tip_value(
                "Add files or photos",
                Some(&format!(
                    "Documents, code, data or images. Each file is copied into LUCID's own folder (kept {} days) and scanned before it can go with your prompt.",
                    limits::RETENTION_DAYS
                )),
            ),
            Some(mod_combo("U")),
        ),
        PlusItemId::Folder => (
            "Add folder",
            tip_value(
                "Add folder",
                Some(&format!(
                    "Adds up to {} files from a folder. Hidden files, programs and archives are left out.",
                    limits::FOLDER_FILES
                )),
            ),
            None,
        ),
        PlusItemId::Knowledge => (
            "Knowledge",
            tip_value(
                "Knowledge",
                Some("Ground answers on your own notes and documents."),
            ),
            None,
        ),
        PlusItemId::Skills => (
            "Skills",
            tip_value(
                "Skills",
                Some("Built-in skills, /task delegation, and project skills."),
            ),
            None,
        ),
        PlusItemId::Connectors => (
            "Connectors (MCP)",
            tip_value(
                "Connectors (MCP)",
                Some("MCP servers that give the agent more tools."),
            ),
            None,
        ),
    }
}

/// What the user picked through the "+" button.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum PlusEvent {
    /// Files to add to the tray.
    Add(Vec<PickedFile>, AddFrom),
    /// Knowledge, Skills or Connectors was picked.
    Open(PlusItemId),
}

/// Accessible name of the path field (shown where no OS dialog can open).
pub const PATH_FIELD_FILES: &str = "Path of a file to add";
/// Accessible name of the folder path field.
pub const PATH_FIELD_FOLDER: &str = "Path of a folder to add";

/// The path field that stands in for a dialog that cannot open.
#[derive(Debug)]
struct PathField {
    from: AddFrom,
    text: String,
    err: Option<String>,
    /// Takes focus next frame.
    focus: bool,
}

/// One file of a selection. One that cannot be sized still gets its chip, which then says the
/// file could not be read.
fn listed(path: &Path) -> PickedFile {
    PickedFile::from_path(path).unwrap_or_else(|| PickedFile {
        name: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        path: Some(path.to_owned()),
        rel: None,
        size: 0,
    })
}

/// What `path` names, as the tray takes it; the error line when nothing of that kind is there.
fn picked(from: AddFrom, path: &Path) -> Result<Vec<PickedFile>, &'static str> {
    match from {
        AddFrom::Folder if path.is_dir() => Ok(folder_files(path, 10_000)),
        AddFrom::Folder => Err("No folder at that path."),
        AddFrom::Files => PickedFile::from_path(path)
            .map(|f| vec![f])
            .ok_or("No file at that path."),
    }
}

/// The "+" button, its menu, and the dialog or path field of one bar.
#[derive(Debug)]
pub struct PlusMenu {
    salt: String,
    open: bool,
    focus: usize,
    /// The button takes focus back (Esc, a pick): the pass that asked. It is given in a later
    /// one, since the button's id moves in the pass that takes the path field away.
    return_focus: Option<u64>,
    /// The system dialog that is open.
    dialog: Option<(AddFrom, DialogTicket)>,
    path: Option<PathField>,
}

impl PlusMenu {
    /// A closed menu; `salt` keeps ids apart per bar.
    #[must_use]
    pub fn new(salt: &str) -> Self {
        Self {
            salt: salt.to_owned(),
            open: false,
            focus: 0,
            return_focus: None,
            dialog: None,
            path: None,
        }
    }

    /// Whether the menu is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Add files (Ctrl+U on the bar).
    pub fn pick_files(&mut self, ctx: &AreaCtx<'_>) {
        self.open = false;
        self.ask(AddFrom::Files, ctx);
    }

    /// Opens the system dialog, unless one is open already.
    fn ask(&mut self, from: AddFrom, ctx: &AreaCtx<'_>) {
        if self.dialog.is_some() {
            return;
        }
        self.path = None;
        let dialog = if from == AddFrom::Folder {
            FileDialog::PickFolder {
                title: item_text(PlusItemId::Folder).0.to_owned(),
                default_path: None,
                button_label: String::new(),
            }
        } else {
            FileDialog::PickFiles {
                title: item_text(PlusItemId::Files).0.to_owned(),
                filters: Vec::new(),
            }
        };
        self.dialog = Some((from, ctx.file_dialog(dialog)));
    }

    fn show_path_field(&mut self, from: AddFrom, text: String, err: String) {
        // The field takes focus, not the "+" button.
        self.return_focus = None;
        self.path = Some(PathField {
            from,
            text,
            err: Some(err),
            focus: true,
        });
    }

    /// Draws the "+" button (and its menu while open). Returns a pick.
    pub fn button_ui(
        &mut self,
        ui: &mut Ui,
        cfg: &PlusMenuConfig,
        ctx: &AreaCtx<'_>,
    ) -> Option<PlusEvent> {
        let tip = plus_button_tip(cfg);
        let btn = ui.add(
            IconButton::new("plus", &tip)
                .kind(IconButtonKind::Tool)
                .selected(self.open),
        );
        let enabled = btn.enabled();
        btn.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, PLUS_BUTTON_NAME));
        if let Some(asked) = self.return_focus {
            if ui.ctx().cumulative_pass_nr() > asked {
                self.return_focus = None;
                btn.request_focus();
            } else {
                ui.ctx().request_repaint();
            }
        }
        if btn.clicked() {
            self.open = !self.open;
            self.focus = 0;
            if !self.open {
                btn.request_focus();
            }
        }
        if btn.has_focus()
            && !self.open
            && ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::ArrowDown)
                    || i.consume_key(Modifiers::NONE, Key::ArrowUp)
            })
        {
            self.open = true;
            self.focus = 0;
        }
        self.menu_ui(ui, &btn, cfg, ctx)
    }

    fn menu_ui(
        &mut self,
        ui: &mut Ui,
        btn: &Response,
        cfg: &PlusMenuConfig,
        ctx: &AreaCtx<'_>,
    ) -> Option<PlusEvent> {
        if !self.open {
            return None;
        }
        let n = cfg.items.len();
        let mut pick = None;
        // Keys first, before any row sees them.
        let (down, up, home, end, enter, tab) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Home),
                i.consume_key(Modifiers::NONE, Key::End),
                i.consume_key(Modifiers::NONE, Key::Enter)
                    || i.consume_key(Modifiers::NONE, Key::Space),
                i.consume_key(Modifiers::NONE, Key::Tab),
            )
        });
        if n > 0 {
            if down {
                self.focus = (self.focus + 1) % n;
            }
            if up {
                self.focus = (self.focus + n - 1) % n;
            }
            if home {
                self.focus = 0;
            }
            if end {
                self.focus = n - 1;
            }
        }
        if enter {
            pick = cfg.items.get(self.focus).copied();
        }
        let mut open = !tab;
        let salt = self.salt.clone();
        Popover::new(("plus-menu", &salt)).prefer(Side::Above).show(
            ui.ctx(),
            btn.rect,
            &mut open,
            |ui| {
                ui.set_min_width(220.0);
                for (i, id) in cfg.items.iter().enumerate() {
                    let (label, tip, kbd) = item_text(*id);
                    let row = ui
                        .horizontal(|ui| {
                            ui.set_min_width(210.0);
                            let r = ui.add(
                                Button::selectable(self.focus == i, label)
                                    .min_size(vec2(150.0, 26.0)),
                            );
                            if let Some(k) = &kbd {
                                ui.label(RichText::new(k.as_str()).small().weak());
                            }
                            r
                        })
                        .inner;
                    row.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, label));
                    if self.focus == i {
                        row.request_focus();
                    }
                    if row.hovered() && ui.input(|inp| inp.pointer.is_moving()) {
                        self.focus = i;
                    }
                    if row.clicked() {
                        pick = Some(*id);
                    }
                    tooltip(row, &tip);
                }
            },
        );
        let escaped = !open && !tab;
        if !open || pick.is_some() {
            self.open = false;
            // Esc and a pick return focus to the button; Tab moves on.
            self.return_focus = (escaped || pick.is_some()).then(|| ui.ctx().cumulative_pass_nr());
        }
        match pick? {
            PlusItemId::Files => {
                self.ask(AddFrom::Files, ctx);
                None
            }
            PlusItemId::Folder => {
                self.ask(AddFrom::Folder, ctx);
                None
            }
            other => Some(PlusEvent::Open(other)),
        }
    }

    /// Takes the dialog's answer, and draws the path field where no dialog could open. Returns
    /// the files once something is picked or a path that exists is added.
    pub fn path_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Option<PlusEvent> {
        if let Some((from, ticket)) = self.dialog
            && let Some(result) = ctx.dialog_result(ticket)
        {
            self.dialog = None;
            match result {
                FileDialogResult::Picked(p) => match picked(from, &p) {
                    Ok(files) => return Some(PlusEvent::Add(files, from)),
                    Err(e) => self.show_path_field(from, p.display().to_string(), e.to_owned()),
                },
                FileDialogResult::PickedMany(paths) => {
                    let files = paths.iter().map(|p| listed(p)).collect();
                    return Some(PlusEvent::Add(files, from));
                }
                FileDialogResult::Failed(why) => self.show_path_field(
                    from,
                    String::new(),
                    format!("{why}: type the path instead."),
                ),
                FileDialogResult::Cancelled => {}
            }
        }
        let PathField {
            from,
            text,
            err,
            focus,
        } = self.path.as_mut()?;
        let from = *from;
        let (name, row) = if from == AddFrom::Folder {
            (PATH_FIELD_FOLDER, PlusItemId::Folder)
        } else {
            (PATH_FIELD_FILES, PlusItemId::Files)
        };
        let mut out = None;
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(item_text(row).0);
            let w = (ui.available_width() - 150.0).max(120.0);
            let field = ui
                .scope(|ui| {
                    ui.set_max_width(w);
                    text_field(ui, text, name)
                })
                .inner;
            if std::mem::take(focus) {
                field.request_focus();
            }
            let submit = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let esc = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            if button(ui, "Add").clicked() || submit {
                match picked(from, Path::new(text.trim())) {
                    Ok(files) => {
                        out = Some(PlusEvent::Add(files, from));
                        close = true;
                    }
                    Err(e) => *err = Some(e.to_owned()),
                }
            }
            if button(ui, "Cancel").clicked() || esc {
                close = true;
            }
        });
        if let Some(e) = err.as_deref() {
            ui.scope(|ui| {
                ui.visuals_mut().override_text_color = Some(ui.visuals().error_fg_color);
                one_line_label(ui, e);
            });
        }
        if close {
            self.path = None;
            self.return_focus = Some(ui.ctx().cumulative_pass_nr());
        }
        out
    }
}
