// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What goes over `POST /api/ask-lucid` and what comes back, plus the pure text helpers of
//! `desktop/renderer/ask_lucid_panel.ts` (`seenLine`, `phaseLine`, `waitClock`, `historyToSend`).
//!
//! Bodies are read with `serde_json`. The request body is written by hand so its keys keep the
//! bridge's order (`serde_json` without `preserve_order` sorts object keys).

use std::fmt::Write as _;

use serde_json::Value as Json;

/// The route a question is posted to.
pub const ASK_PATH: &str = "/api/ask-lucid";

/// How many earlier turns go back with a question (`ASK_HISTORY_TURNS`; the engine bounds it again).
pub const ASK_HISTORY_TURNS: usize = 12;

/// The fixed welcome questions (`ASK_SUGGESTIONS`).
pub const ASK_SUGGESTIONS: [&str; 4] = [
    "What are my fleet agents doing right now?",
    "Is anything waiting on me?",
    "Where does the Fleet Orbit goal stand?",
    "What does the knowledge graph say about this project?",
];

/// The question "Brief me" sends (`BRIEF_QUESTION`, `desktop/ask_lucid_briefing.ts`).
pub const BRIEF_QUESTION: &str = "Brief me on what is going on: what needs me, what is running, what finished, and what you would do next.";

/// Shown when the request itself failed or no reply came back.
pub const COULD_NOT_REACH: &str =
    "Lucid could not be reached. Check that the app is still running, then try again.";

/// How every question body ends; attachments are spliced in before it.
pub const STREAM_TAIL: &str = ",\"stream\":true}";

/// Who said a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Role {
    /// The user.
    User,
    /// Lucid.
    Lucid,
}

impl Role {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Lucid => "lucid",
        }
    }
}

/// One turn of the side conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// Who said it.
    pub role: Role,
    /// What was said.
    pub text: String,
}

/// What kind of question is posted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ask {
    /// A question the user typed or picked.
    Question,
    /// The "Brief me" chip: the engine gives the activity and sessions views the long size.
    Brief,
}

/// The JSON body the renderer posts: `{text, history, brief?, stream: true}`, keys in the bridge's
/// order, `history` the last [`ASK_HISTORY_TURNS`] of `turns`.
// Omitted against the Electron renderer, which the Rust side cannot produce yet: `screen` (screen
// digest), `shot` (screen picture), `settings` and `unusedFeatures` (extras), `images` and
// `attachments` (attachments, PR 4 of the chain).
pub fn request_body(text: &str, turns: &[Turn], ask: Ask) -> String {
    let mut out = String::from("{\"text\":");
    quote_into(&mut out, text);
    out.push_str(",\"history\":[");
    let from = turns.len().saturating_sub(ASK_HISTORY_TURNS);
    for (i, t) in turns.iter().skip(from).enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"role\":\"");
        out.push_str(t.role.as_str());
        out.push_str("\",\"text\":");
        quote_into(&mut out, &t.text);
        out.push('}');
    }
    out.push(']');
    if ask == Ask::Brief {
        out.push_str(",\"brief\":true");
    }
    out.push_str(STREAM_TAIL);
    out
}

/// Appends `s` as a JSON string; `serde_json` escapes exactly as `JSON.stringify` does.
fn quote_into(out: &mut String, s: &str) {
    out.push_str(&serde_json::to_string(s).expect("a str serializes"));
}

/// How much Lucid was shown (`AskSeen`). Counts are JS numbers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Seen {
    /// Fleet agents.
    pub lanes: f64,
    /// Orbit tasks.
    pub tasks: f64,
    /// Knowledge pages.
    pub hits: f64,
    /// Screen surfaces.
    pub screen: f64,
    /// Agent conversations read.
    pub activity: f64,
    /// Sessions listed.
    pub sessions: f64,
}

/// The engine's answer (`AskReply`), the fields the panel shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    /// Whether it answered.
    pub ok: bool,
    /// The answer, markdown.
    pub reply: Option<String>,
    /// Why not, already in the user's words.
    pub error: Option<String>,
    /// The model that answered.
    pub model: Option<String>,
    /// What Lucid was shown.
    pub seen: Seen,
    /// Views the security scan kept from the model.
    pub withheld: Vec<String>,
    /// `timing.totalMs`.
    pub total_ms: Option<f64>,
    /// `"sent"` when a picture of the screen went with the question, else why not.
    pub picture: Option<String>,
    /// The proposed actions, as sent (read by `cards`).
    pub actions: Vec<Json>,
    /// How many proposals were not turned into cards.
    pub actions_dropped: f64,
    /// What happened to the user's images: `"sent"` or `"model-refused"`.
    pub attached: Option<String>,
    /// Follow-up questions the engine kept (scanned, one line each, at most three).
    // quirk: the renderer takes the list as sent, uncapped and unchecked; the engine's
    // `splitFollowups` caps it at three and drops control characters (newlines).
    pub followups: Vec<String>,
}

impl Reply {
    fn from_json(v: &Json) -> Self {
        let seen = v.get("seen");
        let n = |k: &str| {
            seen.and_then(|s| s.get(k))
                .and_then(Json::as_f64)
                .unwrap_or(0.0)
        };
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
        Self {
            ok: matches!(v.get("ok"), Some(Json::Bool(true))),
            reply: s("reply"),
            error: s("error"),
            model: s("model"),
            seen: Seen {
                lanes: n("lanes"),
                tasks: n("tasks"),
                hits: n("hits"),
                screen: n("screen"),
                activity: n("activity"),
                sessions: n("sessions"),
            },
            withheld: v
                .get("withheld")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter_map(|w| w.as_str().map(str::to_owned))
                .collect(),
            total_ms: v
                .get("timing")
                .and_then(|t| t.get("totalMs"))
                .and_then(Json::as_f64),
            picture: s("picture"),
            actions: v
                .get("actions")
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default(),
            actions_dropped: v
                .get("actionsDropped")
                .and_then(Json::as_f64)
                .unwrap_or(0.0),
            attached: s("attached"),
            followups: v
                .get("followups")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .filter_map(|q| q.as_str().map(str::to_owned))
                .collect(),
        }
    }

    /// The answer to show, when there is one (`r.ok && r.reply`).
    pub fn answer(&self) -> Option<&str> {
        self.reply.as_deref().filter(|r| self.ok && !r.is_empty())
    }
}

/// One `phase` line: where the answer is while it is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phase {
    /// reading, scanning, asking, queued, starting, writing.
    pub phase: String,
    /// The model id, when the line names one.
    pub model: Option<String>,
}

/// A parsed response body.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    /// The phase lines, in order.
    pub phases: Vec<Phase>,
    /// The reply line; `None` when none came (the request failed).
    pub reply: Option<Reply>,
}

/// Reads a response body as `askLucidStream` in desktop/renderer/bridge.ts does: NDJSON `phase`
/// lines then one `reply` line. A plain JSON body (the route's refusals are never streamed) is read
/// as `{data}`, as the bridge does for an `application/json` answer. Lines that are not JSON or not
/// one of those kinds (`ping`, `error`, `done`) are skipped.
// quirk: the bridge tells the two bodies apart by content type, which `Engine::call` does not
// return; here any line with a `data` object and no `type` counts as the JSON answer.
pub fn parse_answer(body: &str) -> Answer {
    let mut out = Answer::default();
    for line in body.split('\n') {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Json>(line) else {
            continue;
        };
        match v.get("type") {
            Some(Json::String(t)) if t == "phase" => {
                if let Some(phase) = v.get("phase").and_then(Json::as_str) {
                    out.phases.push(Phase {
                        phase: phase.to_owned(),
                        model: v.get("model").and_then(Json::as_str).map(str::to_owned),
                    });
                }
            }
            Some(Json::String(t)) if t == "reply" => {
                if let Some(d @ Json::Object(_)) = v.get("data") {
                    out.reply = Some(Reply::from_json(d));
                }
            }
            None => {
                if let Some(d @ Json::Object(_)) = v.get("data") {
                    out.reply = Some(Reply::from_json(d));
                }
            }
            Some(_) => {}
        }
    }
    out
}

/// A model id without its provider prefix (`id.replace(/^[^/]*\//, "")`), the panel's name for it
/// when the app has no model picker to ask.
pub fn bare_model(id: &str) -> &str {
    id.split_once('/').map_or(id, |(_, rest)| rest)
}

/// The waiting line for one phase (`phaseLine`).
pub fn phase_line(phase: &str, model: &str) -> String {
    let m = if model.is_empty() { "the model" } else { model };
    match phase {
        "reading" => "Reading the fleet and the knowledge graph".to_owned(),
        "scanning" => "Checking what he read with the security scanner".to_owned(),
        "queued" => "Waiting for another Lucid task to finish".to_owned(),
        "starting" => format!("Starting {m}"),
        "writing" => format!("{m} is writing"),
        _ => format!("Asking {m}"),
    }
}

/// Elapsed time as the waiting line's timer (`waitClock`): "0:07", "1:12".
pub fn wait_clock(ms: f64) -> String {
    let s = if ms.is_finite() {
        (ms / 1000.0).floor().max(0.0)
    } else {
        0.0
    };
    let sec = s % 60.0;
    let pad = if sec < 10.0 { "0" } else { "" };
    format!("{}:{pad}{sec}", (s / 60.0).floor())
}

fn plural(n: f64, one: &str, many: &str) -> String {
    #[expect(clippy::float_cmp, reason = "JS `n === 1`")]
    let word = if n == 1.0 { one } else { many };
    format!("{n} {word}")
}

/// `x.toFixed(1)` for the timing line: JS rounds an exact tie up, Rust's formatter to even.
fn to_fixed1(x: f64) -> String {
    // A tie at one decimal is exactly representable only as an odd multiple of 0.25.
    let tie = (x * 4.0).fract() == 0.0 && (x * 2.0).fract() != 0.0;
    if tie {
        format!("{:.1}", (x * 10.0).ceil() / 10.0)
    } else {
        format!("{x:.1}")
    }
}

/// The line under a reply saying what Lucid was shown and what was kept from him (`seenLine`).
pub fn seen_line(r: &Reply) -> String {
    let sn = &r.seen;
    let pic = if r.picture.as_deref() == Some("sent") {
        ", with a picture"
    } else {
        ""
    };
    let screen = if sn.screen > 0.0 {
        format!(
            "your screen ({}{pic}), ",
            plural(sn.screen, "surface", "surfaces")
        )
    } else {
        String::new()
    };
    let talk = if sn.activity > 0.0 {
        format!(
            " ({} read)",
            plural(sn.activity, "conversation", "conversations")
        )
    } else {
        String::new()
    };
    let sessions = if sn.sessions > 0.0 {
        format!("{}, ", plural(sn.sessions, "session", "sessions"))
    } else {
        String::new()
    };
    let mut out = format!(
        "Saw {screen}{}{talk}, {sessions}{} and {}.",
        plural(sn.lanes, "agent", "agents"),
        plural(sn.tasks, "orbit task", "orbit tasks"),
        plural(sn.hits, "knowledge page", "knowledge pages")
    );
    if !r.withheld.is_empty() {
        let kept: Vec<&str> = r
            .withheld
            .iter()
            .map(|w| match w.as_str() {
                "screen" => "your screen",
                "activity" => "the agent conversations",
                "sessions" => "the sessions",
                "fleet" => "the fleet agents",
                "orbit" => "the Fleet Orbit",
                "knowledge" => "the knowledge graph",
                "history" => "the earlier turns",
                other => other,
            })
            .collect();
        let _ = write!(out, " Withheld by the security scan: {}.", kept.join(", "));
    }
    // quirk: an empty model string is falsy in JS, so no "Answered by" at all.
    if let Some(model) = r.model.as_deref().filter(|m| !m.is_empty()) {
        let took = match r.total_ms {
            Some(ms) if ms > 0.0 => format!(" in {} s", to_fixed1(ms / 1000.0)),
            _ => String::new(),
        };
        let _ = write!(out, " Answered by {model}{took}.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str =
        include_str!("../../../../../fixtures/lucid-ui/ask_lucid/panel_golden.json");

    fn golden() -> Json {
        serde_json::from_str::<Json>(GOLDEN).expect("golden parses")
    }

    fn s<'a>(v: &'a Json, k: &str) -> &'a str {
        v.get(k).and_then(Json::as_str).unwrap_or_default()
    }

    fn reply_from(v: &Json) -> Reply {
        Reply::from_json(v)
    }

    #[test]
    fn bodies_match_route_replies() {
        let g = golden();
        for case in [
            "answered",
            "model_unavailable",
            "provider_http",
            "provider_rate",
            "stream_failed",
            "blank_question",
        ] {
            let c = g.get(case).expect(case);
            let a = parse_answer(s(c, "body"));
            let want_reply = c.get("reply").and_then(Json::as_str);
            let want_error = c.get("error").and_then(Json::as_str);
            match &a.reply {
                Some(r) => {
                    assert_eq!(r.answer(), want_reply, "{case}");
                    assert_eq!(r.error.as_deref(), want_error, "{case}");
                    assert_eq!(seen_line(r), s(c, "meta"), "{case}");
                }
                None => assert_eq!(case, "stream_failed"),
            }
        }
        let a = parse_answer(s(g.get("answered").expect("answered"), "body"));
        let phases: Vec<_> = a.phases.iter().map(|p| p.phase.as_str()).collect();
        assert_eq!(
            phases,
            ["reading", "scanning", "asking", "starting", "writing"]
        );
        assert_eq!(
            a.phases[2].model.as_deref(),
            Some("anthropic/claude-haiku-4-5")
        );
    }

    #[test]
    fn seen_line_matches_ts() {
        for c in golden()
            .get("seen_lines")
            .and_then(Json::as_array)
            .expect("seen_lines")
        {
            let r = reply_from(c.get("reply").expect("reply"));
            assert_eq!(seen_line(&r), s(c, "line"));
        }
    }

    #[test]
    fn phase_line_and_wait_clock_match_ts() {
        let g = golden();
        for c in g
            .get("phase_lines")
            .and_then(Json::as_array)
            .expect("phases")
        {
            // Deliberate deviation (review #965): no screen context is sent yet, so the
            // reading line leaves out "your screen, " that the TS golden still carries.
            let want = s(c, "line").replace("Reading your screen, the", "Reading the");
            assert_eq!(phase_line(s(c, "phase"), s(c, "model")), want);
        }
        for c in g.get("wait_clock").and_then(Json::as_array).expect("clock") {
            let ms = c.get("ms").and_then(Json::as_f64).expect("ms");
            assert_eq!(wait_clock(ms), s(c, "line"), "{ms}");
        }
        assert_eq!(wait_clock(f64::NAN), "0:00");
        assert_eq!(wait_clock(-5.0), "0:00");
    }

    #[test]
    fn request_body_matches_bridge() {
        for c in golden()
            .get("requests")
            .and_then(Json::as_array)
            .expect("requests")
        {
            let turns: Vec<Turn> = c
                .get("turns")
                .and_then(Json::as_array)
                .expect("turns")
                .iter()
                .map(|t| Turn {
                    role: if s(t, "role") == "user" {
                        Role::User
                    } else {
                        Role::Lucid
                    },
                    text: s(t, "text").to_owned(),
                })
                .collect();
            let ask = if c.get("brief") == Some(&Json::Bool(true)) {
                Ask::Brief
            } else {
                Ask::Question
            };
            assert_eq!(request_body(s(c, "text"), &turns, ask), s(c, "body"));
        }
    }

    #[test]
    fn constants_match_ts() {
        let g = golden();
        let sugs: Vec<&str> = g
            .get("suggestions")
            .and_then(Json::as_array)
            .expect("suggestions")
            .iter()
            .filter_map(Json::as_str)
            .collect();
        assert_eq!(sugs, ASK_SUGGESTIONS);
        assert_eq!(s(&g, "brief_question"), BRIEF_QUESTION);
    }

    #[test]
    fn quote_escapes_like_json_stringify() {
        let mut q = String::new();
        quote_into(&mut q, "\u{1}\u{7f}");
        assert_eq!(q, "\"\\u0001\u{7f}\"");
    }

    #[test]
    fn bare_model_strips_one_prefix() {
        assert_eq!(bare_model("anthropic/claude-haiku-4-5"), "claude-haiku-4-5");
        assert_eq!(bare_model("a/b/c"), "b/c");
        assert_eq!(bare_model("plain"), "plain");
    }
}
