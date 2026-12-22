// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-ATTACH.1 (ADR-0598): a prompt bar's "+" button and its menu (`plusMenuItems`,
//! `mountPlusMenu`, `plusButtonTip` in `desktop/renderer/attach_ui.ts`). Arrows move, Home/End
//! jump, Enter or Space picks, Esc closes and returns focus to the button, Tab closes. The menu
//! opens above the bar.
//!
//! Deliberate difference: there is no OS file picker in this build (no `rfd`), so Add files and
//! Add folder open a small path field under the bar; a typed or pasted path is added as the
//! picker's choice would be. Drag and drop takes files straight from the OS.

use std::path::Path;

use egui::accesskit::Role;
use egui::{Button, Key, Modifiers, Response, RichText, Ui, WidgetInfo, vec2};
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::tip_text::tip_value;
use lucid_ui_kit::widgets::{Popover, button, one_line_label, text_field, tooltip};

use super::kinds::limits;
use super::tray::{AddFrom, PickedFile, folder_files};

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

/// Accessible name of the path field (the in-app stand-in for the OS picker).
pub const PATH_FIELD_FILES: &str = "Path of a file to add";
/// Accessible name of the folder path field.
pub const PATH_FIELD_FOLDER: &str = "Path of a folder to add";

/// The "+" button, its menu and the path field of one bar.
#[derive(Debug)]
pub struct PlusMenu {
    salt: String,
    open: bool,
    focus: usize,
    /// The button takes focus back next frame (Esc, a pick).
    return_focus: bool,
    path: Option<(AddFrom, String, Option<String>)>,
}

impl PlusMenu {
    /// A closed menu; `salt` keeps ids apart per bar.
    #[must_use]
    pub fn new(salt: &str) -> Self {
        Self {
            salt: salt.to_owned(),
            open: false,
            focus: 0,
            return_focus: false,
            path: None,
        }
    }

    /// Whether the menu is open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens the path field for Add files (Ctrl+U on the bar).
    pub fn pick_files(&mut self) {
        self.open = false;
        self.path = Some((AddFrom::Files, String::new(), None));
    }

    /// Draws the "+" button (and its menu while open). Returns a pick.
    /// `row_h` is the bar row's height last frame, so the button sits centered on it.
    pub fn button_ui(
        &mut self,
        ui: &mut Ui,
        cfg: &PlusMenuConfig,
        row_h: f32,
    ) -> Option<PlusEvent> {
        // Padded to the bar row's height so it centers with the field drawn after it.
        let btn = ui
            .vertical(|ui| {
                ui.add_space(((row_h - 28.0) / 2.0).max(0.0));
                ui.add(
                    Button::new(RichText::new("+").size(17.0))
                        .selected(self.open)
                        .frame(self.open)
                        .min_size(vec2(28.0, 28.0)),
                )
            })
            .inner;
        let enabled = btn.enabled();
        btn.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, PLUS_BUTTON_NAME));
        let btn = tooltip(btn, &plus_button_tip(cfg));
        if self.return_focus {
            self.return_focus = false;
            btn.request_focus();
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
        self.menu_ui(ui, &btn, cfg)
    }

    fn menu_ui(&mut self, ui: &mut Ui, btn: &Response, cfg: &PlusMenuConfig) -> Option<PlusEvent> {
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
            self.return_focus = escaped || pick.is_some();
        }
        match pick? {
            PlusItemId::Files => {
                self.path = Some((AddFrom::Files, String::new(), None));
                None
            }
            PlusItemId::Folder => {
                self.path = Some((AddFrom::Folder, String::new(), None));
                None
            }
            other => Some(PlusEvent::Open(other)),
        }
    }

    /// Draws the path field while Add files or Add folder is waiting for a path. Returns the files
    /// once a path that exists is added.
    pub fn path_ui(&mut self, ui: &mut Ui) -> Option<PlusEvent> {
        let (from, text, err) = self.path.as_mut()?;
        let from = *from;
        let name = if from == AddFrom::Folder {
            PATH_FIELD_FOLDER
        } else {
            PATH_FIELD_FILES
        };
        let mut out = None;
        let mut close = false;
        ui.horizontal(|ui| {
            let (label, _, _) = item_text(if from == AddFrom::Folder {
                PlusItemId::Folder
            } else {
                PlusItemId::Files
            });
            ui.label(label);
            let w = (ui.available_width() - 150.0).max(120.0);
            let field = ui
                .scope(|ui| {
                    ui.set_max_width(w);
                    text_field(ui, text, name)
                })
                .inner;
            if !field.has_focus() && !field.lost_focus() && text.is_empty() && err.is_none() {
                field.request_focus();
            }
            let submit = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let esc = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            if button(ui, "Add").clicked() || submit {
                let p = Path::new(text.trim());
                let files = match from {
                    AddFrom::Folder if p.is_dir() => Some(folder_files(p, 10_000)),
                    AddFrom::Files => PickedFile::from_path(p).map(|f| vec![f]),
                    _ => None,
                };
                match files {
                    Some(f) => {
                        out = Some(PlusEvent::Add(f, from));
                        close = true;
                    }
                    None => {
                        *err = Some(if from == AddFrom::Folder {
                            "No folder at that path.".to_owned()
                        } else {
                            "No file at that path.".to_owned()
                        });
                    }
                }
            }
            if button(ui, "Cancel").clicked() || esc {
                close = true;
            }
        });
        if let Some(e) = err.as_deref() {
            let e = e.to_owned();
            ui.scope(|ui| {
                ui.visuals_mut().override_text_color = Some(ui.visuals().error_fg_color);
                one_line_label(ui, &e);
            });
        }
        if close {
            self.path = None;
            self.return_focus = true;
        }
        out
    }
}
