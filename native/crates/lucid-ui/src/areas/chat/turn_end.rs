// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How a turn reads as it ends: the reasoning block (app.ts `createReasoning`), the no-response
//! card (`renderNoResponseNotice`), the health note chip (`noteHealth` / `addNoteChip`) and the
//! reconnect banner text (`showTurnReconnect`).

use egui::{CollapsingHeader, Frame, RichText, ScrollArea, Ui};
use lucid_ui_kit::widgets::{icon_button, one_line_label};

use super::events::ChatEvent;

/// The phase while a dropped stream is followed again (`ndjson_stream.ts`).
pub const REATTACHING: &str =
    "[connection to the engine dropped - re-attaching to the running turn\u{2026}]";
/// The phase once the stream ended with no terminal event and re-attach gave up.
pub const CONNECTION_LOST: &str = "Connection lost; turn status unknown";
/// The banner then.
pub const MAY_STILL_RUN: &str =
    "The turn may still be running. Reconnect to check without sending again, or Stop it.";
/// The answer text of a send the engine refused because a turn was running.
pub const NOT_SENT_BUSY: &str =
    "Not sent: the engine reported that another turn was still running. Checking the engine.";
/// The note once the refused prompt is back in the composer.
pub const BACK_IN_COMPOSER: &str =
    "Your message is back in the composer. Send it again when you are ready.";

/// JS `toFixed(1)`: exact ties round up.
#[expect(clippy::float_cmp, reason = "detects an exact binary tie")]
fn to_fixed1(v: f64) -> String {
    let t = v * 10.0;
    if t.fract() == 0.5 {
        format!("{:.1}", (t.floor() + 1.0) / 10.0)
    } else {
        format!("{v:.1}")
    }
}

/// The reasoning head once settled: "Thought for 4.2s", "Thought for 12s", or "Thinking" with no
/// known length (a replayed transcript).
#[must_use]
pub fn thought_label(ms: Option<f64>) -> String {
    match ms {
        None => "Thinking".to_owned(),
        Some(ms) => {
            let s = ms / 1000.0;
            if s < 10.0 {
                format!("Thought for {}s", to_fixed1(s))
            } else {
                format!("Thought for {}s", s.round())
            }
        }
    }
}

/// The live reasoning block of one turn: open while streaming, collapsed once the answer starts.
#[derive(Debug)]
pub struct Reasoning {
    open: bool,
    /// Live, or settled with its length (`None` when unknown).
    finished: Finished,
}

/// Whether a reasoning block settled, and how long it took.
#[derive(Debug, Clone, Copy)]
enum Finished {
    Live,
    After(Option<f64>),
}

impl Default for Reasoning {
    fn default() -> Self {
        Self {
            open: true,
            finished: Finished::Live,
        }
    }
}

impl Reasoning {
    /// Collapses to the summary; only the first call counts.
    pub fn finish(&mut self, ms: Option<f64>) {
        if matches!(self.finished, Finished::Live) {
            self.finished = Finished::After(ms);
            self.open = false;
        }
    }

    /// The head text.
    #[must_use]
    pub fn head(&self) -> String {
        match self.finished {
            Finished::Live => "Thinking\u{2026}".to_owned(),
            Finished::After(ms) => thought_label(ms),
        }
    }

    /// Draws the block over `text` (plain text, not markdown); `salt` keeps each turn's scroll apart.
    pub fn ui(&mut self, ui: &mut Ui, text: &str, salt: usize) {
        let r = CollapsingHeader::new(self.head())
            .id_salt(("reasoning", salt))
            .open(Some(self.open))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt(("reasoning-body", salt))
                    .max_height(160.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).weak());
                    });
            });
        if r.header_response.clicked() {
            self.open = !self.open;
        }
    }
}

/// app.ts `providerLabelOf`.
#[must_use]
pub fn provider_label(model: &str) -> &'static str {
    let v = model.to_lowercase();
    let o_digit = v.match_indices('o').any(|(i, _)| {
        (i == 0 || matches!(v.as_bytes()[i - 1], b'-' | b'/'))
            && v.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit)
    });
    if v.contains("asksage") {
        "AskSage (gov gateway)"
    } else if v.contains("claude") || v.contains("fable") {
        "Anthropic"
    } else if v.contains("gemini") {
        "Google"
    } else if v.contains("gpt") || o_digit || v.contains("openai") {
        "OpenAI"
    } else {
        "the provider"
    }
}

/// The no-response card: head and body (renderNoResponseNotice, its model-switch buttons not
/// ported). Quirk kept: the body ends in the colon that introduced those buttons.
#[must_use]
pub fn no_response(
    model: &str,
    stop_reason: Option<&str>,
    reason: Option<&str>,
) -> (String, String) {
    let head = format!("No response from {}", provider_label(model));
    let body = match reason {
        Some(r) => format!(
            "{model} didn't respond ({r}). The provider may be overloaded, or this model may be unavailable right now. Switch to another model and try again:"
        ),
        None => format!(
            "{model} returned nothing. The provider may be overloaded or oversubscribed right now{}. Switch to another model and try again:",
            stop_reason.map(|s| format!(" ({s})")).unwrap_or_default()
        ),
    };
    (head, body)
}

/// app.ts `noteHealth`: the note text of a `health` event, only when the run did not continue
/// on its own.
#[must_use]
pub fn health_note(e: &ChatEvent) -> Option<String> {
    let ChatEvent::Health {
        action,
        reason,
        needs_user: true,
    } = e
    else {
        return None;
    };
    let what = if action == "recover" {
        "The session was restarted"
    } else {
        "Checked on this session"
    };
    Some(if reason.is_empty() {
        what.to_owned()
    } else {
        format!("{what}: {reason}")
    })
}

/// Draws the no-response card.
pub fn no_response_ui(ui: &mut Ui, head: &str, body: &str) {
    Frame::group(ui.style()).show(ui, |ui| {
        ui.label(RichText::new(head).strong());
        ui.label(body);
    });
}

/// Draws a note chip; true when its dismiss was pressed.
pub fn note_chip_ui(ui: &mut Ui, text: &str) -> bool {
    let mut gone = false;
    ui.horizontal(|ui| {
        gone = icon_button(ui, "\u{d7}", "Dismiss this note").clicked();
        one_line_label(ui, text);
    });
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_match_app_ts() {
        assert_eq!(thought_label(Some(4_250.0)), "Thought for 4.3s");
        assert_eq!(thought_label(Some(12_400.0)), "Thought for 12s");
        assert_eq!(thought_label(None), "Thinking");
        assert_eq!(provider_label("anthropic/claude-x"), "Anthropic");
        assert_eq!(provider_label("openai/o3-mini"), "OpenAI");
        assert_eq!(provider_label("zoo3"), "the provider");
        assert_eq!(
            no_response("gpt-5", Some("end_turn"), None).0,
            "No response from OpenAI"
        );
        let h = |action: &str, reason: &str, needs_user: bool| {
            health_note(&ChatEvent::Health {
                action: action.into(),
                reason: reason.into(),
                needs_user,
            })
        };
        assert_eq!(
            h("recover", "stuck", true).as_deref(),
            Some("The session was restarted: stuck")
        );
        assert_eq!(
            h("probe", "", true).as_deref(),
            Some("Checked on this session")
        );
        assert_eq!(h("probe", "x", false), None);
    }
}
