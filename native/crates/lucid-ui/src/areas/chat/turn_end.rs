// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How a turn reads as it ends: the reasoning block (app.ts `createReasoning`), the no-response
//! card (`renderNoResponseNotice`), the health note chip (`noteHealth` / `addNoteChip`) and the
//! reconnect banner text (`showTurnReconnect`).

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Id, Ui, vec2};
use lucid_base::number::to_fixed;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::thread::{Fold, Lead, Open, Run, boxed};
use lucid_ui_kit::type_scale::{BODY, ROW, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value as Json;

use super::events::ChatEvent;
use super::views::common::{HEAD, PartSize, event_row, padded, part_button, text_width};
use crate::areas::{AreaCtx, EngineCall};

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
/// The engine's refusal of a send while a turn runs (`TURN_ALREADY_RUNNING` in `acp_backend.ts`).
pub const SEND_REFUSED_BUSY: &str = "A chat turn is already running";
/// The card's title when the session did not start.
pub const DID_NOT_START: &str = "The agent did not start";
/// Whether a stream's error is a session that did not start (`harness/omp/protection_refusal.ts`).
#[must_use]
pub fn did_not_start(error: &str) -> bool {
    error.starts_with("LUCID did not start ")
}
/// The note once the refused prompt is back in the composer.
pub const BACK_IN_COMPOSER: &str =
    "Your message is back in the composer. Send it again when you are ready.";

/// The reasoning head once settled: "Thought for 4.2s", "Thought for 12s", or "Thinking" with no
/// known length (a replayed transcript).
#[must_use]
pub fn thought_label(ms: Option<f64>) -> String {
    match ms {
        None => "Thinking".to_owned(),
        Some(ms) => {
            let s = ms / 1000.0;
            if s < 10.0 {
                format!("Thought for {}s", to_fixed(s, 1))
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
    /// How wide the text wants to be, and the length and pixels per point it was measured at. The fold
    /// keeps that width while it is closed, and measuring lays the whole text out.
    width: Option<(usize, f32, f32)>,
    /// The head of a restored turn's block, in place of the live wording.
    label: Option<String>,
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
            width: None,
            label: None,
        }
    }
}

impl Reasoning {
    /// The collapsed block of a restored turn under the head `label`.
    pub(super) fn restored(label: String) -> Self {
        Self {
            open: false,
            finished: Finished::After(None),
            width: None,
            label: Some(label),
        }
    }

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
        if let Some(label) = &self.label {
            return label.clone();
        }
        match self.finished {
            Finished::Live => "Thinking\u{2026}".to_owned(),
            Finished::After(ms) => thought_label(ms),
        }
    }

    /// Draws the block over `text` (plain text, not markdown); `salt` keeps each turn's scroll apart.
    pub fn ui(&mut self, ui: &mut Ui, text: &str, salt: impl std::hash::Hash + std::fmt::Debug) {
        let l = look(ui.ctx());
        let live = matches!(self.finished, Finished::Live);
        let head = self.head();
        // `.reasoning-body`: 12px mono at 1.55, `padding: 2px 12px 10px`.
        let style = SMALL.mono();
        let ppp = ui.ctx().pixels_per_point();
        let width = match self.width {
            Some((len, at, w)) if len == text.len() && at.to_bits() == ppp.to_bits() => w,
            _ => text_width(ui, style, text),
        };
        self.width = Some((text.len(), ppp, width));
        let fold = Fold::new(
            Id::unique(("lucid-reasoning", salt)),
            &head,
            Lead::Icon("bulb"),
            if live { l.accent_2 } else { l.txt_4 },
            vec![Run {
                text: &head,
                style: HEAD,
                color: if live { l.txt_2 } else { l.txt_3 },
            }],
        )
        .edge(l.accent_dim)
        .body_width(width + 24.0)
        .max_height(280.0);
        // Restored thinking is complete: it opens at its beginning.
        let fold = if self.label.is_some() {
            fold
        } else {
            fold.follow()
        };
        let pressed = fold.show(ui, Open::from(self.open), |ui| {
            padded(ui, vec2(12.0, 2.0), |ui| {
                style.label(ui, text, l.txt_3);
            });
            ui.add_space(8.0);
        });
        if pressed {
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

/// The head of the card for an agent process that never came up (`renderStartupFailed`).
pub const STARTUP_HEAD: &str = "The agent engine did not start";

/// The two calls the user makes on a turn whose agent is in trouble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Remedy {
    /// `/api/recovery/recover`: restart the agent process.
    Restart,
    /// `/api/liveness/stop-call`: end what the stuck tool call started.
    StopCall,
}

impl Remedy {
    const fn at(self) -> usize {
        match self {
            Self::Restart => 0,
            Self::StopCall => 1,
        }
    }
}

/// How long a remedy may take before it counts as unanswered (bridge.ts `postTimed`).
const REMEDY_S: f64 = 90.0;

type Answers = Arc<Mutex<Vec<(Remedy, Option<String>)>>>;

/// The remedies of one turn: at most one of each in flight.
#[derive(Debug, Default)]
pub(super) struct Remedies {
    answers: Answers,
    /// When each was asked, egui seconds, indexed by [`Remedy`].
    asked: [Option<f64>; 2],
    /// Stop command worked: its button goes until the next progress view.
    pub(super) stopped: bool,
}

impl Remedies {
    /// Still waiting for the engine.
    pub(super) fn busy(&self, what: Remedy) -> bool {
        self.asked[what.at()].is_some()
    }

    /// Sends `what`, unless it is already in flight.
    pub(super) fn ask(&mut self, what: Remedy, ctx: &AreaCtx<'_>, now: f64) {
        if self.busy(what) {
            return;
        }
        self.asked[what.at()] = Some(now);
        let (path, body) = match what {
            Remedy::Restart => ("/api/recovery/recover", "{}"),
            Remedy::StopCall => ("/api/liveness/stop-call", r#"{"target":"master"}"#),
        };
        let answers = Arc::clone(&self.answers);
        ctx.engine().call(
            EngineCall::post(path, body.to_owned()),
            Box::new(move |r| {
                answers
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((what, r.ok()));
            }),
        );
    }

    /// Toasts what the engine answered. `restarted` is the text after a restart; `None` uses the
    /// engine's own reason. Anything but a clear yes is a failure.
    pub(super) fn poll(&mut self, ctx: &AreaCtx<'_>, now: f64, restarted: Option<&str>) {
        let mut answers: Vec<_> =
            std::mem::take(&mut *self.answers.lock().unwrap_or_else(PoisonError::into_inner));
        for what in [Remedy::Restart, Remedy::StopCall] {
            if self.asked[what.at()].is_some_and(|t| now - t > REMEDY_S) {
                answers.push((what, None));
            }
        }
        for (what, body) in answers {
            // A late answer to a call already given up on says nothing new.
            if self.asked[what.at()].take().is_none() {
                continue;
            }
            let v: Json = body
                .and_then(|b| serde_json::from_str(&b).ok())
                .unwrap_or_default();
            let ok = v["data"]["ok"].as_bool() == Some(true);
            let reason = v["data"]["reason"]
                .as_str()
                .or_else(|| v["error"].as_str())
                .filter(|s| !s.is_empty());
            let t = match (what, ok) {
                (Remedy::Restart, true) => {
                    ToastOpts::new("Agent restarted", restarted.or(reason).unwrap_or_default())
                        .timeout(6000.0)
                }
                (Remedy::StopCall, true) => {
                    self.stopped = true;
                    ToastOpts::new("Command stopped", reason.unwrap_or_default()).timeout(6000.0)
                }
                (what, false) => ToastOpts::new(
                    if what == Remedy::Restart {
                        "The agent did not restart"
                    } else {
                        "Nothing was stopped"
                    },
                    reason.unwrap_or("The engine did not answer."),
                )
                .tone(ToastTone::Warn)
                .timeout(9000.0),
            };
            ctx.toast(t);
        }
    }
}

/// The head and body of the card for an agent process that never came up (`renderStartupFailed`).
#[must_use]
pub fn startup_failed(reason: Option<&str>) -> (&'static str, String) {
    let reason = reason.unwrap_or_default();
    let body = if reason.to_ascii_lowercase().contains("appcontainer") {
        "LUCID started its agent process inside the Windows sandbox, and it did not answer in time, even after retrying. This is not a problem with your model. Restart the agent below. If it keeps happening, the Security panel shows the sandbox state, and the engine log records each attempt."
    } else {
        "LUCID's agent process did not answer in time, even after retrying. This is not a problem with your model. Restart the agent below; the engine log records each attempt."
    };
    let body = if reason.is_empty() {
        body.to_owned()
    } else {
        format!("{body}\n\n{reason}")
    };
    (STARTUP_HEAD, body)
}

/// The head and body of the "No response" card; `name` is the model's name in the picker.
#[must_use]
pub fn no_response(
    model: &str,
    name: &str,
    stop_reason: Option<&str>,
    reason: Option<&str>,
) -> (String, String) {
    let head = format!("No response from {}", provider_label(model));
    let body = match reason {
        Some(r) => format!(
            "{name} didn't respond ({r}). The provider may be overloaded, or this model may be unavailable right now. Switch to another model and try again:"
        ),
        None => format!(
            "{name} returned nothing. The provider may be overloaded or oversubscribed right now{}. Switch to another model and try again:",
            stop_reason.map(|s| format!(" ({s})")).unwrap_or_default()
        ),
    };
    (head, body)
}

/// The head and body of the card under a reply the provider refused with `status`.
#[must_use]
pub fn refusal(model: &str, account: Option<&str>, status: u16) -> (String, String) {
    let head = match status {
        429 => "Usage limit reached",
        401 | 403 => "The provider refused the key or sign-in",
        _ => "The provider returned an error",
    };
    let whose = account.map_or_else(
        || "The reply above is its error.".to_owned(),
        |a| format!("The account in use is \"{a}\"."),
    );
    let next = match status {
        429 => "Wait for the limit to reset, or switch to another account or model in Providers.",
        401 | 403 => "Check the key or sign in again in Providers, or switch to another account.",
        _ => "Try again, or pick another model in Providers.",
    };
    (
        head.to_owned(),
        format!(
            "{} answered {status}. {whose} {next}",
            match provider_label(model) {
                "the provider" => "The provider",
                named => named,
            }
        ),
    )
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

/// Draws a plain failure card (`.noresp-card`); true when the startup card's Restart agent was
/// pressed.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "whether a restart is in flight"
)]
pub fn no_response_ui(ui: &mut Ui, head: &str, body: &str, restarting: bool) -> bool {
    let l = look(ui.ctx());
    let mut restart = false;
    boxed(ui, &l.no_response, Some(l.amber), |ui| {
        ui.set_min_width(ui.available_width());
        BODY.weight(600.0).label(ui, head, l.txt);
        ui.add_space(8.0);
        ROW.line(1.5).label(ui, body, l.txt_2);
        if head == STARTUP_HEAD {
            ui.add_space(10.0);
            let label = if restarting {
                "Restarting\u{2026}"
            } else {
                "Restart agent"
            };
            let icon = Some(("refresh", 12.0));
            ui.add_enabled_ui(!restarting, |ui| {
                restart = part_button(ui, &l.button, icon, label, PartSize::Fit).clicked();
            });
        }
    });
    restart
}

/// Draws a note chip; true when its dismiss was pressed.
pub fn note_chip_ui(ui: &mut Ui, text: &str) -> bool {
    event_row(ui, "send", text, Some("Dismiss this note"))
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
            no_response("gpt-5", "GPT 5", Some("end_turn"), None).0,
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
