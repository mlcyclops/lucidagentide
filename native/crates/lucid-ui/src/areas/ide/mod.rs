// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Editor panel, read-only (`desktop/renderer/ide_panel.ts`): a right-edge drawer that shows a
//! chat code snippet with syntect highlighting (ADR-R003). Editing and Save stay in Monaco.
//!
//! The shell draws the drawer through [`Area::floating_rect`] / [`Area::floating_ui`] whatever
//! area fills the window; the rail's Editor page is only its empty state.

mod highlight;
mod lang;
mod theme;
mod viewer;

use egui::{
    Align, CursorIcon, Id, Key, Layout, Modifiers, Rect, RichText, Sense, Ui, ViewportBuilder,
    ViewportId, pos2, vec2,
};
use lucid_ui_kit::widgets::{ToastOpts, button, icon_button};

use super::{Area, AreaCtx, AreaId, ShellEvent};
use viewer::Viewer;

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

/// A detached copy in its own window (`popOut`). Edits there go nowhere.
#[derive(Debug)]
struct Popout {
    title: String,
    lang: String,
    text: String,
}

#[derive(Debug, Default)]
struct IdeArea {
    viewer: Option<Viewer>,
    open: bool,
    /// Width in force; read from the preferences on first use.
    width: Option<f32>,
    /// Window the drawer was last placed in.
    window: Option<Rect>,
    popouts: Vec<Popout>,
}

impl IdeArea {
    fn open_snippet(&mut self, title: &str, code: &str, language: &str) {
        let viewer = self.viewer.get_or_insert_with(Viewer::new);
        viewer.open(title, code, language);
        self.open = true;
    }

    fn head(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        let mut send = false;
        let mut pop = false;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, "\u{d7}", "Close (Esc)").clicked() {
                    self.open = false;
                }
                pop = button(ui, "Pop out")
                    .on_hover_text("Pop out a detached copy")
                    .clicked();
                send = button(ui, "Send to chat")
                    .on_hover_text("Send this code to the chat composer")
                    .clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let lang = (viewer.lang() != "plaintext").then(|| viewer.lang().to_uppercase());
                    // The title gives way first; the language keeps its width.
                    ui.scope(|ui| {
                        if lang.is_some() {
                            ui.set_max_width((ui.available_width() - LANG_W).max(0.0));
                        }
                        lucid_ui_kit::widgets::one_line_label(ui, viewer.title());
                    });
                    if let Some(lang) = lang {
                        ui.label(RichText::new(lang).small().weak());
                    }
                });
            });
        });
        if send {
            ctx.raise(ShellEvent::SendToChat(viewer.fenced()));
            viewer.set_status("Sent to chat");
            ui.ctx().request_repaint();
        }
        if pop {
            self.popouts.push(Popout {
                title: viewer.title().to_owned(),
                lang: viewer.lang().to_owned(),
                text: viewer.text().to_owned(),
            });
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

    fn on_event(&mut self, event: &ShellEvent, _ctx: &AreaCtx<'_>) {
        match event {
            ShellEvent::OpenInIde {
                title,
                code,
                language,
            } => self.open_snippet(title, code, language),
            ShellEvent::RightSurfaceOpened => self.open = false,
            ShellEvent::WorkspaceOpened(_)
            | ShellEvent::SendToChat(_)
            | ShellEvent::TurnEnded
            | ShellEvent::Recovery(_)
            | ShellEvent::SessionSwitching
            | ShellEvent::SessionOpened { .. }
            | ShellEvent::SessionReset
            | ShellEvent::SessionKept
            | ShellEvent::SettingsTarget(_) => {}
        }
    }

    /// The rail page: nothing to edit on its own, so it says how a snippet gets here.
    fn ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
        ui.heading(AreaId::Ide.title());
        if self.viewer.is_none() {
            ui.label("Nothing open yet. Press View in IDE on a code block in the conversation.");
            return;
        }
        ui.label("The last snippet stays here after you close it.");
        if !self.open && button(ui, "Show snippet").clicked() {
            self.open = true;
            ui.ctx().request_repaint();
        }
    }

    fn floating_rect(&mut self, window: Rect, ctx: &AreaCtx<'_>) -> Option<Rect> {
        if !self.open {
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
        // An open popup owns its Escape.
        if !egui::Popup::is_any_open(ui.ctx())
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.open = false;
        }
        // Keep the content clear of the drag strip.
        let body = panel.with_min_x(panel.min.x + HANDLE_W + 2.0);
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            self.head(ui, ctx);
            ui.separator();
            if let Some(viewer) = self.viewer.as_mut() {
                viewer.show(ui, ctx.palette());
            }
        });
        self.resize_handle(ui, ctx, panel);
        !self.open
    }

    /// Detached copies live on after the drawer closes; this slot runs every frame with a `Ui`.
    fn titlebar_chip_ui(&mut self, ui: &mut Ui, _ctx: &AreaCtx<'_>) {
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
                            let out = ui.add(
                                egui::TextEdit::multiline(&mut p.text)
                                    .code_editor()
                                    .desired_width(f32::INFINITY),
                            );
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
