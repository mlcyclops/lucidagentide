// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The chat stream's events (`desktop/renderer/chat_events.ts`, `ChatEvent`) as the area draws
//! them, made from what [`super::super::Engine::stream`] delivers or from one NDJSON line.
//!
//! Only the variants the desktop transcript receives are typed. The broadcast-only ones
//! (`fleet-status`, `process-list`, `lane-error`, `preview-snapshot`) and the panel ones the chat
//! area does not draw land in [`ChatEvent::Unknown`] with their type name. Variants whose payload
//! another module reads (`turn-snapshot`, `progress`, `waiting`, `judgment`) keep the raw line.

use std::fmt;

use serde_json::Value as Json;

use super::answer::ChipCode;

/// One image of a `tool-image` event.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolImage {
    /// `data:` URL of the image.
    pub data_url: String,
    /// MIME type.
    pub mime_type: String,
}

/// One answer a `permission` ask offers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PermOption {
    /// Engine id of the option.
    pub option_id: String,
    /// Button text.
    pub name: String,
    /// ACP kind (`allow_once`, `reject_once`, ...), if sent.
    pub kind: Option<String>,
}

/// One open call a `slow` event says the turn waits on.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Pending {
    /// What is open.
    pub label: String,
    /// How long it has been open.
    pub elapsed_ms: f64,
}

/// One event of the chat stream. Missing string fields read as empty, missing numbers as 0, as
/// the TS renderer would see `undefined` coerced in its templates.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ChatEvent {
    /// `turn-snapshot`: the raw line; [`ChatEvent::turn_id`] reads its `snapshot.turnId`.
    TurnSnapshot(String),
    /// `connection`: the stream dropped and is reconnecting, or gave up.
    Connection {
        /// `reconnecting` or `failed`.
        state: String,
        /// Text for the user.
        message: String,
    },
    /// `token`: answer text to append.
    Token(String),
    /// `thinking`: reasoning text to append.
    Thinking(String),
    /// `tool`: a tool call started.
    Tool {
        /// omp's tool call id.
        id: Option<String>,
        /// Coarse ACP kind.
        name: String,
        /// One-line description.
        detail: String,
        /// Bounded arguments.
        input: Option<String>,
        /// The agent's own intent phrase.
        intent: Option<String>,
        /// What the call writes, for the chip's line counts.
        code: Option<ChipCode>,
    },
    /// `tool-meta`: the real name and outcome of a call already streamed as `tool`.
    ToolMeta {
        /// The call's id.
        id: String,
        /// The real tool name.
        name: String,
        /// Pass or fail, once settled.
        ok: Option<bool>,
        /// How long it took, once settled.
        elapsed_ms: Option<f64>,
    },
    /// `progress`: the raw line.
    Progress(String),
    /// `waiting`: the raw line.
    Waiting(String),
    /// `judgment`: the raw line.
    Judgment(String),
    /// `tool-image`: images a tool produced.
    ToolImage {
        /// The images.
        images: Vec<ToolImage>,
        /// The tool, if named.
        tool: Option<String>,
        /// A title, if given.
        title: Option<String>,
    },
    /// `subagent`: a delegation started.
    Subagent {
        /// Delegation id.
        id: String,
        /// Agent kind.
        agent: String,
        /// Title.
        title: String,
        /// One line per task.
        assignments: Vec<String>,
        /// Per-task names, when not all auto-generated.
        names: Option<Vec<String>>,
    },
    /// `permission-resolved`: an ask was answered, in whichever window shows this turn.
    PermissionResolved {
        /// The ask.
        id: String,
    },
    /// `block`: the gate quarantined a call, or (`quarantined == Some(false)`) a tool failed.
    Block {
        /// Tool.
        tool: String,
        /// Why.
        reason: String,
        /// Severity.
        severity: String,
        /// Findings summary.
        findings: String,
        /// Call id.
        id: Option<String>,
        /// `Some(false)` marks an ordinary tool failure, not a security block.
        quarantined: Option<bool>,
        /// The command attempted.
        command: Option<String>,
        /// Full error.
        detail: Option<String>,
    },
    /// `permission`: the agent asks before a tool call.
    Permission {
        /// Ask id.
        id: String,
        /// Tool.
        tool: String,
        /// What it would do.
        detail: String,
        /// Answers offered.
        options: Vec<PermOption>,
        /// The raw line, for the egress and exec fields.
        raw: String,
    },
    /// `usage`: context use and cost.
    Usage {
        /// Tokens used.
        used: f64,
        /// Context size.
        size: f64,
        /// Cost in USD.
        cost: f64,
    },
    /// `slow`: the provider is silent.
    Slow {
        /// How long.
        waited_ms: f64,
        /// Open calls, longest first.
        pending: Vec<Pending>,
    },
    /// `goal-memory`.
    GoalMemory {
        /// Memory file.
        path: String,
    },
    /// `goal-iter`.
    GoalIter {
        /// Iteration.
        n: f64,
        /// Cap.
        max: f64,
    },
    /// `goal-check`.
    GoalCheck {
        /// Iteration.
        n: f64,
        /// Goal met.
        done: bool,
        /// Why.
        reason: String,
    },
    /// `goal-done`.
    GoalDone {
        /// Iterations run.
        iters: f64,
        /// Why.
        reason: String,
    },
    /// `goal-stop`.
    GoalStop {
        /// Why.
        reason: String,
    },
    /// `goal-report`.
    GoalReport {
        /// Report file.
        path: String,
        /// Summary.
        summary: String,
        /// Report body.
        markdown: String,
    },
    /// `no-response`: the model returned nothing.
    NoResponse {
        /// Model id.
        model: String,
        /// Provider stop reason.
        stop_reason: Option<String>,
        /// Error text, when it errored.
        reason: Option<String>,
        /// The engine classified it as a usage limit.
        usage_limit: bool,
    },
    /// `done`: the turn ended.
    Done {
        /// The authoritative full reply.
        text: Option<String>,
        /// The model the turn ran on.
        model: Option<String>,
        /// It died of a usage limit after output.
        usage_limit: bool,
        /// The provider refused the request with this HTTP status; the reply is its error.
        provider_status: Option<u16>,
    },
    /// `note`: one line the transcript keeps as a note chip.
    Note(String),
    /// The engine took nothing of the message just sent, and says why: it goes back into the box.
    Returned(String),
    /// `extension-left-out`: a part of LUCID that protects nothing did not load; its name for the user.
    ExtensionLeftOut(String),
    /// `health`: the harness probed or recovered the session by itself.
    Health {
        /// `probe` or `recover`.
        action: String,
        /// Why.
        reason: String,
        /// The run did not continue on its own.
        needs_user: bool,
    },
    /// `preview-available`: the agent wrote or opened a file the Preview panel can show.
    PreviewAvailable {
        /// The file.
        path: String,
    },
    /// `preview-activity`: the agent looks at or tests its preview.
    PreviewActivity {
        /// What it does, for the pill.
        label: String,
    },
    /// `error`: the engine's stream-failure envelope (outside the TS union; `dev.ts` sends it).
    Error(String),
    /// Any other type, by name.
    Unknown(String),
    /// `slash-command-created`: the command object the agent made, as JSON.
    SlashCommandCreated(String),
}

/// Why a line is not a chat event.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EventError {
    /// Not JSON; the text says where.
    Json(String),
    /// JSON, but not an object with a string `type`.
    NoType,
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(why) => write!(f, "not JSON: {why}"),
            Self::NoType => f.write_str("not an event: no string `type`"),
        }
    }
}

impl std::error::Error for EventError {}

fn s(v: &Json, k: &str) -> String {
    opt_s(v, k).unwrap_or_default()
}

fn opt_s(v: &Json, k: &str) -> Option<String> {
    v.get(k).and_then(Json::as_str).map(str::to_owned)
}

fn n(v: &Json, k: &str) -> f64 {
    v.get(k).and_then(Json::as_f64).unwrap_or(0.0)
}

fn flag(v: &Json, k: &str) -> bool {
    v.get(k).and_then(Json::as_bool) == Some(true)
}

fn strs(v: &Json) -> Vec<String> {
    v.as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

impl ChatEvent {
    /// Reads one NDJSON line (surrounding whitespace allowed).
    ///
    /// # Errors
    ///
    /// [`EventError::Json`] when the line is not JSON, [`EventError::NoType`] when it has no
    /// string `type`. An unknown type is not an error: it is [`ChatEvent::Unknown`].
    pub fn parse(line: &str) -> Result<Self, EventError> {
        let v = serde_json::from_str::<Json>(line).map_err(|e| EventError::Json(e.to_string()))?;
        Self::from_json(&v, || line.trim().to_owned())
    }

    /// Reads one decoded event; `raw` is its JSON text.
    #[expect(clippy::too_many_lines, reason = "one arm per wire type of the union")]
    fn from_json(v: &Json, raw: impl Fn() -> String) -> Result<Self, EventError> {
        let ty = v
            .get("type")
            .and_then(Json::as_str)
            .ok_or(EventError::NoType)?;
        Ok(match ty {
            "turn-snapshot" => Self::TurnSnapshot(raw()),
            "connection" => Self::Connection {
                state: s(v, "state"),
                message: s(v, "message"),
            },
            "token" => Self::Token(s(v, "text")),
            "thinking" => Self::Thinking(s(v, "text")),
            "tool" => Self::Tool {
                id: opt_s(v, "id"),
                name: s(v, "name"),
                detail: s(v, "detail"),
                input: opt_s(v, "input"),
                intent: opt_s(v, "intent"),
                code: v.get("code").and_then(chip_code),
            },
            "tool-meta" => Self::ToolMeta {
                id: s(v, "id"),
                name: s(v, "name"),
                ok: v.get("ok").and_then(Json::as_bool),
                elapsed_ms: v.get("elapsedMs").and_then(Json::as_f64),
            },
            "progress" => Self::Progress(raw()),
            "waiting" => Self::Waiting(raw()),
            "judgment" => Self::Judgment(raw()),
            "slash-command-created" => {
                Self::SlashCommandCreated(v.get("command").map(Json::to_string).unwrap_or_default())
            }
            "tool-image" => Self::ToolImage {
                images: v
                    .get("images")
                    .and_then(Json::as_array)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|i| ToolImage {
                        data_url: s(i, "dataUrl"),
                        mime_type: s(i, "mimeType"),
                    })
                    .collect(),
                tool: opt_s(v, "tool"),
                title: opt_s(v, "title"),
            },
            "subagent" => Self::Subagent {
                id: s(v, "id"),
                agent: s(v, "agent"),
                title: s(v, "title"),
                assignments: v.get("assignments").map(strs).unwrap_or_default(),
                names: v.get("names").map(strs),
            },
            "block" => Self::Block {
                tool: s(v, "tool"),
                reason: s(v, "reason"),
                severity: s(v, "severity"),
                findings: s(v, "findings"),
                id: opt_s(v, "id"),
                quarantined: v.get("quarantined").and_then(Json::as_bool),
                command: opt_s(v, "command"),
                detail: opt_s(v, "detail"),
            },
            "permission" => Self::Permission {
                id: s(v, "id"),
                tool: s(v, "tool"),
                detail: s(v, "detail"),
                options: v
                    .get("options")
                    .and_then(Json::as_array)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|o| PermOption {
                        option_id: s(o, "optionId"),
                        name: s(o, "name"),
                        kind: opt_s(o, "kind"),
                    })
                    .collect(),
                raw: raw(),
            },
            "permission-resolved" => Self::PermissionResolved { id: s(v, "id") },
            "usage" => Self::Usage {
                used: n(v, "used"),
                size: n(v, "size"),
                cost: n(v, "cost"),
            },
            "slow" => Self::Slow {
                waited_ms: n(v, "waitedMs"),
                pending: v
                    .get("pending")
                    .and_then(Json::as_array)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|p| Pending {
                        label: s(p, "label"),
                        elapsed_ms: n(p, "elapsedMs"),
                    })
                    .collect(),
            },
            "goal-memory" => Self::GoalMemory { path: s(v, "path") },
            "preview-available" => Self::PreviewAvailable { path: s(v, "path") },
            "preview-activity" => Self::PreviewActivity {
                label: s(v, "label"),
            },
            "goal-iter" => Self::GoalIter {
                n: n(v, "n"),
                max: n(v, "max"),
            },
            "goal-check" => Self::GoalCheck {
                n: n(v, "n"),
                done: flag(v, "done"),
                reason: s(v, "reason"),
            },
            "goal-done" => Self::GoalDone {
                iters: n(v, "iters"),
                reason: s(v, "reason"),
            },
            "goal-stop" => Self::GoalStop {
                reason: s(v, "reason"),
            },
            "goal-report" => Self::GoalReport {
                path: s(v, "path"),
                summary: s(v, "summary"),
                markdown: s(v, "markdown"),
            },
            "no-response" => Self::NoResponse {
                model: s(v, "model"),
                stop_reason: opt_s(v, "stopReason"),
                reason: opt_s(v, "reason"),
                usage_limit: flag(v, "usageLimit"),
            },
            "done" => Self::Done {
                text: opt_s(v, "text"),
                model: opt_s(v, "model"),
                usage_limit: flag(v, "usageLimit"),
                provider_status: v
                    .get("providerStatus")
                    .and_then(Json::as_u64)
                    .and_then(|s| u16::try_from(s).ok()),
            },
            "health" => Self::Health {
                action: s(v, "action"),
                reason: s(v, "reason"),
                needs_user: flag(v, "needsUser"),
            },
            "note" if v.get("returned") == Some(&Json::Bool(true)) => Self::Returned(s(v, "text")),
            "note" => Self::Note(s(v, "text")),
            "extension-left-out" => Self::ExtensionLeftOut(s(v, "name")),
            "error" => Self::Error(s(v, "message")),
            other => Self::Unknown(other.to_owned()),
        })
    }

    /// The turn reported its own ending (`TERMINAL_EVENT_TYPES`: `done`, `error`, `lane-error`).
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Error(_))
            || matches!(self, Self::Unknown(t) if t == "lane-error")
    }

    /// `snapshot.turnId` of a [`ChatEvent::TurnSnapshot`].
    pub fn turn_id(&self) -> Option<String> {
        let Self::TurnSnapshot(raw) = self else {
            return None;
        };
        let v: Json = serde_json::from_str(raw).ok()?;
        opt_s(v.get("snapshot")?, "turnId")
    }
}

impl From<lucid_api::ChatEvent> for ChatEvent {
    fn from(e: lucid_api::ChatEvent) -> Self {
        use lucid_api::{ChatEvent as Api, ConnectionState};
        match e {
            Api::TurnSnapshot(t) => Self::TurnSnapshot(
                serde_json::json!({ "type": "turn-snapshot", "snapshot": t }).to_string(),
            ),
            Api::Connection { state, message } => Self::Connection {
                state: match state {
                    ConnectionState::Reconnecting => "reconnecting",
                    _ => "failed",
                }
                .to_owned(),
                message,
            },
            Api::Token(t) => Self::Token(t),
            Api::Thinking(t) => Self::Thinking(t),
            Api::Tool(t) => Self::Tool {
                code: t.code.as_ref().and_then(chip_code),
                id: t.id,
                name: t.name,
                detail: t.detail,
                input: t.input,
                intent: t.intent,
            },
            Api::Permission(p) => Self::Permission {
                raw: serde_json::json!(p).to_string(),
                id: p.id,
                tool: p.tool,
                detail: p.detail,
                options: p
                    .options
                    .into_iter()
                    .map(|o| PermOption {
                        option_id: o.option_id,
                        name: o.name,
                        kind: o.kind,
                    })
                    .collect(),
            },
            Api::Done {
                text,
                model,
                usage_limit,
                provider_status,
            } => Self::Done {
                text,
                model,
                usage_limit: usage_limit == Some(true),
                provider_status,
            },
            Api::Error(m) => Self::Error(m),
            Api::LaneError(_) => Self::Unknown("lane-error".to_owned()),
            Api::Other(v) => {
                Self::from_json(&v, || v.to_string()).unwrap_or(Self::Unknown(String::new()))
            }
            _ => Self::Unknown(String::new()),
        }
    }
}

/// A `tool` event's `code`, when it is an object.
fn chip_code(c: &Json) -> Option<ChipCode> {
    c.is_object().then(|| ChipCode {
        path: opt_s(c, "path"),
        content: opt_s(c, "content"),
        old_text: opt_s(c, "oldText"),
        new_text: opt_s(c, "newText"),
        patch: opt_s(c, "patch"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_variants() {
        assert_eq!(
            ChatEvent::parse(r#"{"type":"token","text":"Hi"}"#),
            Ok(ChatEvent::Token("Hi".into()))
        );
        assert_eq!(
            ChatEvent::parse(
                r#"{"type":"block","tool":"bash","reason":"r","severity":"high","findings":"","quarantined":false}"#
            ),
            Ok(ChatEvent::Block {
                tool: "bash".into(),
                reason: "r".into(),
                severity: "high".into(),
                findings: String::new(),
                id: None,
                quarantined: Some(false),
                command: None,
                detail: None,
            })
        );
        let p = ChatEvent::parse(r#"{"type":"permission","id":"p1","tool":"edit","detail":"a.ts","options":[{"optionId":"y","name":"Allow","kind":"allow_once"}]}"#).unwrap();
        let ChatEvent::Permission { options, .. } = p else {
            panic!("not a permission: {p:?}");
        };
        assert_eq!(
            ChatEvent::parse(r#"{"type":"permission-resolved","id":"p1"}"#),
            Ok(ChatEvent::PermissionResolved { id: "p1".into() })
        );
        assert_eq!(options[0].option_id, "y");
        assert_eq!(options[0].kind.as_deref(), Some("allow_once"));
        assert_eq!(
            ChatEvent::parse(r#"{"type":"done"}"#),
            Ok(ChatEvent::Done {
                text: None,
                model: None,
                usage_limit: false,
                provider_status: None,
            })
        );
        assert_eq!(
            ChatEvent::parse(
                r#"{"type":"slow","waitedMs":5,"pending":[{"label":"bash","elapsedMs":3}]}"#
            ),
            Ok(ChatEvent::Slow {
                waited_ms: 5.0,
                pending: vec![Pending {
                    label: "bash".into(),
                    elapsed_ms: 3.0
                }]
            })
        );
    }

    #[test]
    fn raw_variants_and_turn_id() {
        let e =
            ChatEvent::parse(r#" {"type":"turn-snapshot","snapshot":{"turnId":"t9"}} "#).unwrap();
        assert_eq!(e.turn_id().as_deref(), Some("t9"));
        assert!(matches!(
            ChatEvent::parse(r#"{"type":"progress","progress":{}}"#),
            Ok(ChatEvent::Progress(_))
        ));
    }

    #[test]
    fn unknown_and_errors_never_panic() {
        assert_eq!(
            ChatEvent::parse(r#"{"type":"fleet-status","lanes":[]}"#),
            Ok(ChatEvent::Unknown("fleet-status".into()))
        );
        assert_eq!(ChatEvent::parse(r#"{"text":"x"}"#), Err(EventError::NoType));
        assert_eq!(ChatEvent::parse("[1]"), Err(EventError::NoType));
        assert!(matches!(
            ChatEvent::parse("{oops"),
            Err(EventError::Json(_))
        ));
        // Wrong field types read as missing.
        assert_eq!(
            ChatEvent::parse(r#"{"type":"token","text":5}"#),
            Ok(ChatEvent::Token(String::new()))
        );
    }

    /// An event read through `lucid_api` keeps every field the area reads off its own parse.
    #[test]
    fn stream_events_match_the_parsed_line() {
        for line in [
            r#"{"type":"token","text":"Hi"}"#,
            r#"{"type":"thinking","text":"Hm"}"#,
            r#"{"type":"tool","id":"c","name":"edit","detail":"d","input":"{}","intent":"i","code":{"oldText":"a","newText":"b"}}"#,
            r#"{"type":"tool-meta","id":"c","name":"read","ok":true,"elapsedMs":5}"#,
            r#"{"type":"done","text":"x","model":"m","usageLimit":true}"#,
            r#"{"type":"error","message":"no"}"#,
            r#"{"type":"lane-error","message":"no"}"#,
            r#"{"type":"connection","state":"reconnecting","message":"r"}"#,
            r#"{"type":"connection","state":"failed","message":"f"}"#,
            r#"{"type":"slow","waitedMs":5,"pending":[{"label":"bash","elapsedMs":3}]}"#,
            r#"{"type":"fleet-status","lanes":[]}"#,
        ] {
            let v: Json = serde_json::from_str(line).unwrap();
            assert_eq!(
                Ok(ChatEvent::from(lucid_api::ChatEvent::from_value(v))),
                ChatEvent::parse(line),
                "{line}"
            );
        }
        // The two kept as raw JSON: the same fields, whatever their order.
        let same = |line: &str, raw: &str| {
            let (a, b): (Json, Json) = (
                serde_json::from_str(line).unwrap(),
                serde_json::from_str(raw).unwrap(),
            );
            for (k, v) in a.as_object().unwrap().iter().filter(|(k, _)| *k != "type") {
                assert_eq!(&b[k], v, "{k}");
            }
        };
        let line = r#"{"type":"permission","id":"p","tool":"t","detail":"d","options":[{"optionId":"y","name":"Allow","kind":"allow_once"}],"url":"u","egress":true,"localFile":true,"exec":true,"program":"rm","reason":"r","danger":true}"#;
        let e = lucid_api::ChatEvent::from_value(serde_json::from_str(line).unwrap());
        assert!(matches!(e, lucid_api::ChatEvent::Permission(_)));
        let ChatEvent::Permission { raw, options, .. } = e.into() else {
            panic!("not a permission");
        };
        assert_eq!(options[0].option_id, "y");
        same(line, &raw);
        let line = r#"{"type":"turn-snapshot","snapshot":{"turnId":"t9","sessionId":"s","startedAt":5.0,"running":true,"prompt":"p","text":"x","pending":[{"label":"bash","elapsedMs":3.0}]}}"#;
        let e = lucid_api::ChatEvent::from_value(serde_json::from_str(line).unwrap());
        assert!(matches!(e, lucid_api::ChatEvent::TurnSnapshot(_)));
        let e = ChatEvent::from(e);
        assert_eq!(e.turn_id().as_deref(), Some("t9"));
        let ChatEvent::TurnSnapshot(raw) = e else {
            panic!("not a snapshot");
        };
        same(line, &raw);
    }

    #[test]
    fn deep_nesting_errors_instead_of_crashing() {
        let deep = format!("{{\"type\":\"token\",\"x\":{}}}", "[".repeat(10_000));
        assert!(matches!(ChatEvent::parse(&deep), Err(EventError::Json(_))));
        let deep = "[".repeat(10_000);
        assert!(matches!(ChatEvent::parse(&deep), Err(EventError::Json(_))));
    }
}
