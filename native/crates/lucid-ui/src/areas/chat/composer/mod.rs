// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The composer: a multi-line prompt field and its Send / Stop button (`#input` in app.ts).
//! Enter sends, Shift+Enter adds a line. Reused by any bar that sends a prompt (fleet lane,
//! worlds panel, Ask Lucid).

pub mod attachments;

use egui::{Id, Key, TextEdit, Ui};
use lucid_ui_kit::widgets::{button, tooltip};

/// The prompt field's placeholder in app.ts (`#input`).
pub const PLACEHOLDER: &str = "Ask the agent\u{2026} every tool call is scanned";

/// How a composer is set up.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ComposerOpts {
    /// Placeholder of the empty field.
    pub placeholder: String,
    /// Rows shown before the field scrolls (app.ts `autosize` grows to 3).
    pub max_rows: usize,
    /// egui id salt; give each composer on screen its own.
    pub id_salt: String,
}

impl Default for ComposerOpts {
    fn default() -> Self {
        Self {
            placeholder: PLACEHOLDER.to_owned(),
            max_rows: 3,
            id_salt: "lucid-composer".to_owned(),
        }
    }
}

impl ComposerOpts {
    /// The defaults with `placeholder`.
    pub fn with_placeholder(placeholder: impl Into<String>) -> Self {
        Self {
            placeholder: placeholder.into(),
            ..Self::default()
        }
    }
}

/// What the user asked for this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ComposerAction {
    /// Send this prompt (the field is cleared).
    Send(String),
    /// Stop the running turn.
    Stop,
}

/// A prompt field with its Send / Stop button.
#[derive(Debug)]
pub struct Composer {
    opts: ComposerOpts,
    text: String,
    paused: bool,
}

impl Composer {
    /// An empty composer.
    pub fn new(opts: ComposerOpts) -> Self {
        Self {
            opts,
            text: String::new(),
            paused: false,
        }
    }

    /// Pauses Send while the session status is checked (app.ts `recoveryChecking`).
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Ends [`Composer::pause`].
    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// The prompt as typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the prompt.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
    }

    /// Draws the field and button. While `running` (a turn streams) the button is Stop and
    /// Enter does not send. A blank prompt never sends.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the shared composer contract other bars code against is `running: bool`"
    )]
    pub fn ui(&mut self, ui: &mut Ui, running: bool) -> Option<ComposerAction> {
        let id = Id::unique(&self.opts.id_salt);
        // Any non-Shift Enter (plain, Ctrl or Cmd) in the focused field is taken before the field
        // sees it, so only Shift+Enter reaches it as a newline. While a turn runs it does nothing.
        let enter = ui.memory(|m| m.has_focus(id))
            && ui.input_mut(|i| {
                let mods = i.modifiers;
                !mods.shift && i.consume_key(mods, Key::Enter)
            });
        let mut act = None;
        ui.horizontal(|ui| {
            let btn_w = 72.0;
            let field = TextEdit::multiline(&mut self.text)
                .id(id)
                .hint_text(self.opts.placeholder.as_str())
                .desired_rows(1)
                .desired_width(ui.available_width() - btn_w - ui.spacing().item_spacing.x);
            egui::ScrollArea::vertical()
                .id_salt(("composer-scroll", &self.opts.id_salt))
                .max_height(
                    ui.text_style_height(&egui::TextStyle::Body) * row_count(self.opts.max_rows)
                        + 12.0,
                )
                .show(ui, |ui| ui.add(field));
            let pressed = if running {
                tooltip(button(ui, "Stop"), "Stop|Interrupt the reply + tool calls").clicked()
            } else {
                let b = ui
                    .add_enabled_ui(!self.paused, |ui| button(ui, "Send"))
                    .inner;
                if self.paused {
                    // A disabled control shows only its disabled-hover tip.
                    b.on_disabled_hover_ui(|ui| {
                        ui.strong("Checking connection");
                        ui.label("Sending is paused until session status is confirmed");
                    })
                    .clicked()
                } else {
                    tooltip(b, "Send|Enter").clicked()
                }
            };
            let enter = enter && !self.paused;
            act = match (running, pressed, enter) {
                (true, true, _) => Some(ComposerAction::Stop),
                (false, true, _) | (false, _, true) if !self.text.trim().is_empty() => {
                    Some(ComposerAction::Send(std::mem::take(&mut self.text)))
                }
                _ => None,
            };
        });
        act
    }
}

fn row_count(rows: usize) -> f32 {
    u16::try_from(rows).map_or(f32::from(u16::MAX), f32::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_is_the_app_ts_text() {
        assert_eq!(
            Composer::new(ComposerOpts::default()).opts.placeholder,
            "Ask the agent\u{2026} every tool call is scanned"
        );
        let mut c = Composer::new(ComposerOpts::with_placeholder("Ask Lucid"));
        c.set_text("hi");
        assert_eq!(c.text(), "hi");
        assert_eq!(c.opts.placeholder, "Ask Lucid");
    }
}
