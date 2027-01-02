// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Editor panel (`desktop/renderer/ide_panel.ts`): a right-edge drawer that shows a chat
//! snippet or a file with syntect highlighting (ADR-R003), edits it, and saves it through the
//! engine's gated route. Unsaved text is kept in the preferences until it is saved or discarded.
//!
//! The shell draws the drawer through [`Area::floating_rect`] / [`Area::floating_ui`] whatever
//! area fills the window; the rail's Editor page is only its empty state.

pub(crate) mod highlight;
mod io;
mod lang;
mod session;
mod theme;
mod viewer;

use std::fmt;

use egui::{
    Align, CursorIcon, Id, Key, Layout, Modifiers, Rect, RichText, Sense, Ui, ViewportBuilder,
    ViewportId, pos2, vec2,
};
use lucid_ui_kit::parts::{Button, ButtonKind, Dialog};
use lucid_ui_kit::widgets::{ToastOpts, button, icon_button, keep_clear, text_field};

use super::chat::parts::send_to_chat::SendToChat;
use super::{Area, AreaCtx, AreaId, ShellEvent};
use session::{Session, Write};
use viewer::Status;

pub(crate) use session::{OpenDesign, OpenStep};

/// `localStorage` key of the panel width (`ide_panel.ts:192`).
const WIDTH_KEY: &str = "lucid.ide-w";
/// `.ide-panel{width:var(--ide-w,560px)}`.
const DEFAULT_W: f32 = 560.0;
/// Narrowest width a drag reaches (`ide_panel.ts:197`).
const MIN_W: f32 = 360.0;
/// What a drag leaves of the window (`ide_panel.ts:197`).
const KEEP_W: f32 = 120.0;
/// Room kept for the language label beside a long title.
const LANG_W: f32 = 80.0;
/// Room kept for the unsaved dot beside a long title.
const DOT_W: f32 = 16.0;
/// Width of the drag handle (`.ide-resize`).
const HANDLE_W: f32 = 6.0;

/// The Editor area.
pub fn area() -> Box<dyn Area> {
    Box::new(IdeArea::default())
}

/// The panel width for the wanted `w` in a window `window_w` wide: the drag clamp, then
/// `.ide-panel{max-width:92vw}`.
fn clamp_width(w: f32, window_w: f32) -> f32 {
    w.min(window_w - KEEP_W)
        .max(MIN_W)
        .min((window_w * 0.92).floor())
}

/// `.ide-dot`: the unsaved-changes mark beside the title.
fn dirty_dot(ui: &mut Ui) {
    let (rect, resp) = ui.allocate_exact_size(vec2(8.0, 12.0), Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, "Unsaved changes")
    });
    ui.painter()
        .circle_filled(rect.center(), 3.5, ui.visuals().selection.stroke.color);
    resp.on_hover_text("Unsaved changes");
}

/// A detached copy in its own window (`popOut`). Edits there go nowhere.
struct Popout {
    title: String,
    lang: String,
    text: String,
}

impl fmt::Debug for Popout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Popout")
            .field("len", &self.text.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct IdeArea {
    session: Session,
    /// Width in force; read from the preferences on first use.
    width: Option<f32>,
    /// Window the drawer was last placed in.
    window: Option<Rect>,
    popouts: Vec<Popout>,
}

impl IdeArea {
    fn head(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let saving = self.session.is_saving();
        let s = &mut self.session;
        let Some(doc) = s.doc.as_mut() else {
            return;
        };
        let (mut send, mut pop, mut close, mut toggle, mut save) =
            (false, false, false, false, false);
        let row = ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = icon_button(ui, "close", "Close (Esc)").clicked();
                pop = icon_button(ui, "expand", "Pop out|Pop out a detached copy").clicked();
                send = icon_button(
                    ui,
                    "send",
                    "Send to chat|Send this code to the chat composer",
                )
                .clicked();
                if doc.editing() {
                    save = ui
                        .add_enabled(
                            doc.dirty() && !saving,
                            Button::new("Save")
                                .icon("download")
                                .tip("Save - scanned by the security gate before it writes"),
                        )
                        .clicked();
                    toggle = ui.add(Button::new("View").icon("eye")).clicked();
                } else {
                    toggle = ui
                        .add(Button::new("Edit").icon("sliders").tip("Edit this file"))
                        .clicked();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let lang = (doc.lang() != "plaintext").then(|| doc.lang().to_uppercase());
                    // The title gives way first; the dot and the language keep their width.
                    ui.scope(|ui| {
                        let keep = if lang.is_some() { LANG_W } else { 0.0 }
                            + if doc.dirty() { DOT_W } else { 0.0 };
                        ui.set_max_width((ui.available_width() - keep).max(0.0));
                        lucid_ui_kit::widgets::one_line_label(ui, doc.title());
                    });
                    if doc.dirty() {
                        dirty_dot(ui);
                    }
                    if let Some(lang) = lang {
                        ui.label(RichText::new(lang).small().weak());
                    }
                });
            });
        });
        keep_clear(ui.ctx(), row.response.rect);
        if send {
            ctx.raise(ShellEvent::of(SendToChat(doc.fenced())));
            doc.set_status(Status::Sent);
        }
        if pop {
            self.popouts.push(Popout {
                title: doc.title().to_owned(),
                lang: doc.lang().to_owned(),
                text: doc.text().to_owned(),
            });
        }
        if toggle {
            doc.toggle_editing();
        }
        if save {
            self.session.save(Write::Checked, ctx);
        }
        if close {
            self.session.request_close();
        }
        if send || pop || toggle {
            ui.ctx().request_repaint();
        }
    }

    fn banner(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let s = &mut self.session;
        let Some(banner) = s.banner.as_ref() else {
            return;
        };
        let text = banner.message().to_owned();
        let actions = banner.actions();
        let tone = if banner.is_danger() {
            ui.visuals().error_fg_color
        } else {
            ui.visuals().warn_fg_color
        };
        let mut chosen = None;
        egui::Frame::new()
            .fill(tone.gamma_multiply(0.14))
            .inner_margin(vec2(8.0, 6.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(text).wrap());
                ui.horizontal_wrapped(|ui| {
                    for (label, action) in actions {
                        let kind = if action.is_destructive() {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Default
                        };
                        if ui.add(Button::new(label).kind(kind)).clicked() {
                            chosen = Some(*action);
                        }
                    }
                });
            });
        if let Some(action) = chosen {
            self.session.act(action, ctx);
            ui.ctx().request_repaint();
        }
    }

    /// The "Save as" name prompt that follows the folder choice.
    fn name_prompt(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let s = &mut self.session;
        let Some((_, name)) = s.naming.as_mut() else {
            return;
        };
        let mut open = true;
        let (mut ok, mut cancel) = (false, false);
        Dialog::new(Id::unique("ide-save-as"), "Save as").show(ui.ctx(), &mut open, |ui| {
            ui.heading("Save as");
            let field = text_field(ui, name, "File name");
            if !field.has_focus() && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.horizontal(|ui| {
                ok = button(ui, "OK").clicked() || enter;
                cancel = button(ui, "Cancel").clicked();
            });
        });
        if ok {
            self.session.name_chosen(ctx);
        } else if cancel || !open {
            self.session.naming = None;
        }
        if ok || cancel || !open {
            ui.ctx().request_repaint();
        }
    }

    fn resize_handle(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, panel: Rect) {
        let Some(window) = self.window else { return };
        let strip = Rect::from_min_size(panel.min, vec2(HANDLE_W, panel.height()));
        let resp = ui
            .interact(strip, Id::unique("ide-resize"), Sense::drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal)
            .on_hover_text("Drag to resize");
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Splitter, true, "Resize editor panel")
        });
        if resp.hovered() || resp.dragged() {
            ui.painter()
                .rect_filled(strip, 0.0, ui.visuals().selection.bg_fill);
        }
        if resp.dragged()
            && let Some(at) = resp.interact_pointer_pos()
        {
            let w = Some(clamp_width(window.max.x - at.x, window.width()).round());
            if w != self.width {
                self.width = w;
                ui.ctx().request_repaint();
            }
        }
        if resp.drag_stopped()
            && let Some(w) = self.width
            && let Err(e) = ctx.prefs().set(WIDTH_KEY, &format!("{w:.0}"))
        {
            ctx.toast(ToastOpts::new("Width not remembered", format!("{e}.")));
        }
    }
}

impl Area for IdeArea {
    fn id(&self) -> AreaId {
        AreaId::Ide
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        match event {
            ShellEvent::OpenInIde {
                title,
                code,
                language,
            } => self.session.request_open(title, code, language),
            ShellEvent::RightSurfaceOpened => self.session.open = false,
            _ => {
                if let Some(step) = event.get::<OpenStep>() {
                    self.session.open_step(step, ctx);
                } else if event.get::<OpenDesign>().is_some() {
                    self.session.open_design(ctx);
                }
            }
        }
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.session.background(ctx);
    }

    /// The rail page: nothing to edit on its own, so it says how a snippet gets here.
    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        ui.heading(AreaId::Ide.title());
        if self.session.doc.is_none() {
            ui.label("Nothing open yet. Press View in IDE on a code block in the conversation.");
            return;
        }
        ui.label("The last snippet stays here after you close it.");
        if !self.session.open && button(ui, "Show snippet").clicked() {
            self.session.open = true;
            ui.ctx().request_repaint();
        }
    }

    fn floating_rect(&mut self, window: Rect, ctx: &AreaCtx<'_>) -> Option<Rect> {
        if !self.session.open {
            return None;
        }
        let want = *self.width.get_or_insert_with(|| {
            ctx.prefs()
                .get(WIDTH_KEY)
                .and_then(|v| v.parse().ok())
                .filter(|w: &f32| w.is_finite())
                .unwrap_or(DEFAULT_W)
        });
        self.window = Some(window);
        let w = clamp_width(want, window.width());
        Some(Rect::from_min_max(
            pos2(window.max.x - w, window.min.y),
            window.max,
        ))
    }

    fn floating_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        let panel = ui.max_rect();
        ui.set_min_size(panel.size());
        // An open popup or the name prompt owns its Escape.
        if self.session.naming.is_none() && !egui::Popup::is_any_open(ui.ctx()) {
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.session.request_close();
                ui.ctx().request_repaint();
            }
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) {
                self.session.save(Write::Checked, ctx);
            }
        }
        // Keep the content clear of the drag strip.
        let body = panel.with_min_x(panel.min.x + HANDLE_W + 2.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            self.head(ui, ctx);
            ui.separator();
            self.banner(ui, ctx);
            let now = ui.input(|i| i.time);
            if let Some(doc) = self.session.doc.as_mut()
                && doc.show(ui, ctx.palette(), &highlight::SHARED)
            {
                self.session.edited(now);
            }
        });
        self.name_prompt(ui, ctx);
        self.resize_handle(ui, ctx, panel);
        !self.session.open
    }

    /// Detached copies live on after the drawer closes; this slot runs every frame with a `Ui`,
    /// so it also wakes the window when a draft write or a save time-out is due.
    fn titlebar_chip_ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        if let Some(due) = self.session.next_wake() {
            let wait = (due - ui.input(|i| i.time)).max(0.0);
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        let mut n = 0_usize;
        self.popouts.retain_mut(|p| {
            n += 1;
            let title = format!("{} - detached copy", p.title);
            ui.ctx().show_viewport_immediate(
                ViewportId(Id::unique(("ide-popout", n))),
                ViewportBuilder::default()
                    .with_title(title)
                    .with_inner_size([720.0, 640.0]),
                |ui, _class| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let bar = lucid_ui_kit::widgets::one_line_label(
                            ui,
                            &format!(
                                "{}  \u{b7}  {}  \u{b7}  detached copy (edits here don't save)",
                                p.title, p.lang
                            ),
                        );
                        egui::ScrollArea::both().show(ui, |ui| {
                            let mut out = ui.add(
                                egui::TextEdit::multiline(&mut p.text)
                                    .id(lucid_ui_kit::widgets::field_id(ui, "detached copy"))
                                    .code_editor()
                                    .desired_width(f32::INFINITY),
                            );
                            lucid_ui_kit::widgets::clipboard_menu(&mut out, &mut p.text);
                            let _named = out.labelled_by(bar.id);
                        });
                    });
                    !ui.input(|i| i.viewport().close_requested())
                },
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::clamp_width;

    #[test]
    fn width_is_clamped_like_the_drag_and_css() {
        let cases = [
            (100.0, 1320.0, 360.0),
            (560.0, 1320.0, 560.0),
            (5000.0, 1320.0, 1200.0),
            (560.0, 400.0, 360.0),
            (360.0, 380.0, 349.0),
        ];
        for (want, window, got) in cases {
            assert!(
                (clamp_width(want, window) - got).abs() < f32::EPSILON,
                "{want} in {window}"
            );
        }
    }
}
