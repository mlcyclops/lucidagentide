// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a window hears of a chat, and its JSON.

use serde_json::{Value, json};

use crate::agent_turn::TurnEvent;
use crate::session_steps::StepEventLike;
use crate::turn_recovery::{TurnEvent as Seen, TurnEventData};

/// What happens in a turn, between the state a window gets first and the end.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ChatEvent {
    /// An event of omp's turn. Never one of its end: a turn that was taken up again ends once.
    Turn(TurnEvent),
    /// The turn said and did nothing.
    Nothing {
        /// The model it ran on.
        model: String,
        /// omp's reason for the end.
        stop_reason: Option<String>,
        /// What failed.
        reason: Option<String>,
        /// The account's limit is used up.
        usage_limit: bool,
    },
    /// An event the app made, as the stream carries it.
    App(Value),
    /// Where the turn stands (`ProgressView`).
    Progress(Value),
    /// LUCID looked after a turn that stopped moving, or whose omp is gone.
    Health {
        /// `probe` or `recover`.
        action: &'static str,
        /// Why, in one sentence for the person.
        reason: String,
        /// LUCID does nothing more by itself.
        needs_user: bool,
    },
}

impl TurnEventData for ChatEvent {
    /// Only a question has to be told apart: a window that comes later gets it again.
    fn event_type(&self) -> &str {
        match self {
            Self::Turn(TurnEvent::Question(_)) => "permission",
            Self::Turn(_) | Self::App(_) | Self::Progress(_) => "",
            Self::Nothing { .. } => "no-response",
            Self::Health { .. } => "health",
        }
    }

    fn id(&self) -> Option<&str> {
        match self {
            Self::Turn(TurnEvent::Question(question)) => Some(&question.id),
            _ => None,
        }
    }
}

/// The event as the window's stream carries it (`ChatEvent` in `desktop/acp_backend.ts`).
pub fn to_json(event: &Seen<ChatEvent>) -> Value {
    match event {
        Seen::Live(ChatEvent::Turn(event)) => event.to_json(),
        Seen::Live(ChatEvent::App(event)) => event.clone(),
        Seen::Live(ChatEvent::Progress(view)) => json!({ "type": "progress", "progress": view }),
        Seen::Live(ChatEvent::Nothing {
            model,
            stop_reason,
            reason,
            usage_limit,
        }) => {
            let event = TurnEvent::NoResponse {
                model: model.clone(),
                stop_reason: stop_reason.clone(),
                reason: reason.clone(),
            };
            let mut out = event.to_json();
            if *usage_limit {
                out["usageLimit"] = json!(true);
            }
            out
        }
        Seen::Live(ChatEvent::Health {
            action,
            reason,
            needs_user,
        }) => {
            let mut out = json!({ "type": "health", "action": action, "reason": reason });
            if *action == "recover" {
                out["needsUser"] = json!(needs_user);
            }
            out
        }
        Seen::Snapshot(s) => {
            let pending = s.pending.iter();
            let pending: Vec<_> = pending
                .map(|p| json!({ "label": p.label, "elapsedMs": p.elapsed_ms.round() }))
                .collect();
            json!({ "type": "turn-snapshot", "snapshot": {
                "turnId": s.turn_id, "sessionId": s.session_id, "startedAt": s.started_at,
                "running": s.running, "prompt": s.prompt, "text": s.text, "pending": pending,
            } })
        }
        Seen::Done { text, end } => {
            let mut out = json!({ "type": "done", "text": text });
            if let Some(model) = &end.model {
                out["model"] = json!(model);
            }
            if end.usage_limit == Some(true) {
                out["usageLimit"] = json!(true);
            }
            if let Some(status) = end.provider_status {
                out["providerStatus"] = json!(status);
            }
            out
        }
    }
}

/// What the file of a session's steps keeps of `event`.
pub(super) fn step(event: &TurnEvent) -> Option<StepEventLike> {
    let kind = |event_type: &str| StepEventLike {
        event_type: event_type.to_owned(),
        ..StepEventLike::default()
    };
    match event {
        TurnEvent::Thinking(text) => Some(StepEventLike {
            text: Some(text.clone()),
            ..kind("thinking")
        }),
        TurnEvent::Tool {
            name,
            detail,
            tasks,
            ..
        } if tasks.is_empty() => Some(StepEventLike {
            name: Some(name.clone()),
            detail: Some(detail.clone()),
            ..kind("tool")
        }),
        TurnEvent::ToolFailed {
            tool,
            reason,
            command,
            detail,
        } => Some(StepEventLike {
            tool: Some(tool.clone()),
            reason: Some(reason.clone()),
            command: command.clone(),
            detail: detail.clone(),
            quarantined: Some(false),
            ..kind("block")
        }),
        _ => None,
    }
}
