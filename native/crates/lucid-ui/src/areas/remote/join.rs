// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Someone else's session in this window (`openJoinPanel`, `app.ts`): what the engine's guest
//! reads off the room (`POST /api/collab/join`), and the prompts an edit link may send back.
//!
//! The invite link holds the room key: it leaves this struct only in the join call. Whether this
//! guest may drive is what the host's welcome says; until then, and after the end, nothing is sent.

use std::sync::{Arc, Mutex, PoisonError};

use lucid_api::remote::{CollabGuestFrame, CollabSessionHeader, CollabTranscriptLine};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::share::{Answer, answer};
use crate::areas::{AreaCtx, EngineCall, EngineStream, StreamCall, StreamItem};

const JOIN: &str = "/api/collab/join";
const LEAVE: &str = "/api/collab/leave";
const PROMPT: &str = "/api/collab/guest-prompt";
const ABORT: &str = "/api/collab/guest-abort";
/// How long the host may stay silent before the dock says so, and a send unanswered.
const WELCOME_WITHIN: f64 = 20.0;
const SEND_WITHIN: f64 = 15.0;

const NO_LINK: &str = "Paste the invite link you were sent.";
const YOU_LEFT: &str = "you left the session";

/// One tool call, delegation or block of the host's agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Tool {
    pub(super) name: String,
    /// Its file, or else what it was asked.
    pub(super) path: Option<String>,
    pub(super) detail: String,
}

/// One turn of the host's session.
#[derive(Debug, Default)]
pub(super) struct Turn {
    pub(super) from_host: bool,
    pub(super) text: String,
    pub(super) thinking: String,
    pub(super) tools: Vec<Tool>,
    /// The thinking is folded out.
    pub(super) open: bool,
    /// Its height at a width, so a turn out of view is not laid out again.
    pub(super) size: Option<egui::Vec2>,
}

impl Turn {
    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.thinking.is_empty() && self.tools.is_empty()
    }
}

impl From<CollabTranscriptLine> for Turn {
    fn from(line: CollabTranscriptLine) -> Self {
        Self {
            from_host: matches!(line.role.as_str(), "user" | "host"),
            text: line.text,
            ..Self::default()
        }
    }
}

/// Where the join stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Phase {
    /// The invite form.
    #[default]
    Asking,
    /// Joined, or on the way.
    Watching,
    /// It is over; what was read stays.
    Ended,
}

#[derive(Debug)]
struct Notice {
    message: String,
    /// The link is lost and being dialed again.
    redialing: bool,
}

#[derive(Debug)]
enum Reply {
    /// The answer to send number `.0`.
    Sent(u64, Answer),
    Stopped(Answer),
    Left(Answer),
}

#[derive(Default)]
pub(super) struct Join {
    pub(super) phase: Phase,
    /// The pasted invite; cleared once joined.
    pub(super) link: String,
    pub(super) link_error: Option<&'static str>,
    stream: Option<EngineStream>,
    joined_at: f64,
    pub(super) header: Option<CollabSessionHeader>,
    pub(super) context_pct: Option<f64>,
    pub(super) turns: Vec<Turn>,
    /// The turn that streams in.
    pub(super) pending: Turn,
    pub(super) watchers: usize,
    /// Why it ended, or what went wrong.
    pub(super) note: Option<String>,
    /// What the engine says about the link while the session goes on.
    notice: Option<Notice>,
    may_drive: bool,
    pub(super) draft: String,
    /// The prompt under way: its text, when it was sent, and its number.
    sending: Option<(String, f64, u64)>,
    /// Numbers the sends, so a late answer to one that timed out is not taken for the next.
    sends: u64,
    inbox: Arc<Mutex<Vec<Reply>>>,
}

impl std::fmt::Debug for Join {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Join")
            .field("phase", &self.phase)
            .field("link_len", &self.link.len())
            .field("turns", &self.turns.len())
            .field("note", &self.note)
            .field("may_drive", &self.may_drive)
            .finish_non_exhaustive()
    }
}

impl Join {
    pub(super) fn is_live(&self) -> bool {
        self.phase == Phase::Watching
    }

    /// Whether what the host does arrives: the live dots.
    pub(super) fn is_linked(&self) -> bool {
        self.is_live() && !self.is_redialing()
    }

    /// The session goes on and its link is lost; the engine dials again.
    pub(super) fn is_redialing(&self) -> bool {
        self.is_live() && self.notice.as_ref().is_some_and(|n| n.redialing)
    }

    /// The line under the transcript: why it ended or what went wrong, or else what the link does.
    pub(super) fn said(&self) -> Option<&str> {
        let notice = || self.notice.as_ref().map(|n| n.message.as_str());
        self.note.as_deref().or_else(notice)
    }

    /// Whether this guest may send prompts, as the host said.
    pub(super) fn drives(&self) -> bool {
        self.may_drive && self.is_live()
    }

    pub(super) fn is_sending(&self) -> bool {
        self.sending.is_some()
    }

    /// The dock's title.
    pub(super) fn title(&self) -> String {
        match (self.phase, &self.header) {
            (Phase::Asking, _) => "Join a shared session".to_owned(),
            (Phase::Ended, _) => "Session ended".to_owned(),
            (Phase::Watching, Some(h)) if self.is_redialing() => {
                format!("Reconnecting \u{b7} {}", h.title)
            }
            (Phase::Watching, Some(h)) => format!("Watching \u{b7} {}", h.title),
            (Phase::Watching, None) => "Watching\u{2026}".to_owned(),
        }
    }

    /// What the empty transcript says.
    pub(super) fn waiting_words(&self, now: f64) -> &'static str {
        if self.header.is_none() && now >= self.joined_at + WELCOME_WITHIN {
            "No answer from the host yet. The share may have ended, or the link may be old."
        } else {
            "Waiting for the host\u{2026}"
        }
    }

    fn send_call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        wrap: impl FnOnce(Answer) -> Reply + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |r| {
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(wrap(answer(r)));
            }),
        );
    }

    /// Joins by the pasted link.
    pub(super) fn connect(&mut self, ctx: &AreaCtx<'_>) {
        let link = self.link.trim();
        if link.is_empty() {
            self.link_error = Some(NO_LINK);
            return;
        }
        let body = json!({ "link": link }).to_string();
        self.stream = Some(ctx.engine().stream(StreamCall::Lines {
            path: JOIN.to_owned(),
            body,
        }));
        self.link.clear();
        self.link_error = None;
        self.joined_at = ctx.time();
        self.phase = Phase::Watching;
    }

    /// Reads what arrived. Returns when to look again without a new frame from the engine.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) -> Option<f64> {
        let items = self.stream.as_ref().map(EngineStream::poll);
        for item in items.into_iter().flatten() {
            match item {
                StreamItem::Line(line) => self.on_line(&line),
                StreamItem::End(end) => {
                    self.stream = None;
                    if self.phase == Phase::Watching {
                        self.phase = Phase::Ended;
                        // A refusal already said why.
                        if self.note.is_none() {
                            self.note = Some(match end {
                                Ok(()) => "the connection to the session was lost".to_owned(),
                                Err(e) => format!("the connection to the session was lost: {e}"),
                            });
                        }
                    }
                }
                // A join delivers lines only.
                _ => {}
            }
        }
        let replies =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for reply in replies {
            self.on_reply(ctx, reply);
        }
        let now = ctx.time();
        if let Some((_, at, _)) = &self.sending {
            if now < at + SEND_WITHIN {
                return Some(at + SEND_WITHIN);
            }
            self.sending = None;
            refused(
                ctx,
                "The engine has not answered; the host may still get it.",
            );
        }
        let silent = self.is_live() && self.header.is_none();
        (silent && now < self.joined_at + WELCOME_WITHIN).then_some(self.joined_at + WELCOME_WITHIN)
    }

    fn on_reply(&mut self, ctx: &AreaCtx<'_>, reply: Reply) {
        match reply {
            Reply::Sent(seq, a) => {
                if self.sending.as_ref().is_none_or(|s| s.2 != seq) {
                    return;
                }
                let sent = self.sending.take();
                match a {
                    Ok(_) => {
                        // What was typed meanwhile stays.
                        if sent.is_some_and(|(text, _, _)| self.draft.trim() == text) {
                            self.draft.clear();
                        }
                        ctx.toast(
                            ToastOpts::new(
                                "Sent to the host",
                                "It runs there, through the host's security gate.",
                            )
                            .timeout(2600.0),
                        );
                    }
                    Err(why) => refused(ctx, &why),
                }
            }
            Reply::Stopped(Ok(_)) => ctx.toast(
                ToastOpts::new(
                    "Asked the host to stop",
                    "The turn ends there; you see it here when it does.",
                )
                .timeout(2600.0),
            ),
            Reply::Stopped(Err(why)) => refused(ctx, &why),
            Reply::Left(Ok(_)) => {}
            Reply::Left(Err(why)) => ctx.toast(
                ToastOpts::new(
                    "Leaving was not confirmed",
                    format!("The host may still see you in the session. {why}"),
                )
                .tone(ToastTone::Warn),
            ),
        }
    }

    fn on_line(&mut self, line: &str) {
        let Ok(v) = lucid_base::json::parse(line) else {
            return;
        };
        // A join refused before the room was opened answers with one plain reply.
        if v["ok"].as_bool() == Some(false) {
            let why = v["error"].as_str().unwrap_or("The engine refused.");
            self.end(why.to_owned());
            return;
        }
        if let Ok(frame) = serde_json::from_value::<CollabGuestFrame>(v) {
            self.on_frame(frame);
        }
    }

    fn end(&mut self, why: String) {
        self.note = Some(why);
        self.notice = None;
        self.phase = Phase::Ended;
        self.may_drive = false;
        let pending = std::mem::take(&mut self.pending);
        if !pending.is_empty() {
            self.turns.push(pending);
        }
    }

    fn on_frame(&mut self, frame: CollabGuestFrame) {
        if self.phase != Phase::Watching {
            return;
        }
        match frame {
            CollabGuestFrame::Welcome {
                header,
                transcript,
                participants,
                read_only,
            } => {
                self.replay(transcript);
                self.header = Some(header);
                self.watchers = participants.len();
                self.may_drive = !read_only;
                self.note = None;
                self.notice = None;
            }
            CollabGuestFrame::Event { event } => {
                self.note = None;
                self.on_event(&event);
            }
            CollabGuestFrame::State {
                participants,
                model,
                context_pct,
            } => {
                self.note = None;
                self.notice.take_if(|n| n.redialing);
                self.watchers = participants.len();
                self.context_pct = context_pct;
                if let Some(h) = self.header.as_mut().filter(|_| !model.is_empty()) {
                    h.model = model;
                }
            }
            CollabGuestFrame::Error { message } => self.note = Some(message),
            CollabGuestFrame::Notice { message, redialing } => {
                self.notice = Some(Notice { message, redialing });
            }
            CollabGuestFrame::End { reason } => self.end(if reason.is_empty() {
                "the session ended".to_owned()
            } else {
                reason
            }),
            // A frame of a newer engine.
            _ => {}
        }
    }

    /// The turns a welcome brings. After a reconnect the host replays only what was missed: it is
    /// added, unless it starts where this transcript starts.
    fn replay(&mut self, transcript: Vec<CollabTranscriptLine>) {
        self.pending = Turn::default();
        let starts_over = match (self.turns.first(), transcript.first()) {
            (Some(ours), Some(theirs)) => self.header.is_none() || ours.text == theirs.text,
            _ => false,
        };
        if starts_over {
            self.turns.clear();
        }
        for line in transcript {
            if line.live {
                self.pending = line.into();
            } else {
                self.turns.push(line.into());
            }
        }
    }

    fn on_event(&mut self, e: &Value) {
        let s = |k: &str| e[k].as_str().unwrap_or_default();
        let tool = |name: String, detail: &str, path: Option<&str>| Tool {
            name,
            path: path.filter(|p| !p.is_empty()).map(str::to_owned),
            detail: detail.chars().take(90).collect(),
        };
        let p = &mut self.pending;
        match s("type") {
            "token" => p.text.push_str(s("text")),
            "thinking" => p.thinking.push_str(s("text")),
            "tool" => {
                let path = e["code"]["path"].as_str();
                p.tools.push(tool(s("name").to_owned(), s("detail"), path));
            }
            "subagent" => {
                let name = format!("delegate \u{b7} {}", s("agent"));
                p.tools.push(tool(name, s("title"), None));
            }
            "block" => {
                let name = format!("blocked \u{b7} {}", s("tool"));
                p.tools.push(tool(name, s("reason"), None));
            }
            "done" => {
                let mut turn = std::mem::take(p);
                // The whole answer, which repairs what the stream lost.
                if !s("text").trim().is_empty() {
                    s("text").clone_into(&mut turn.text);
                }
                turn.open = false;
                if !turn.is_empty() {
                    self.turns.push(turn);
                }
            }
            _ => {}
        }
    }

    /// Sends the draft to the host.
    pub(super) fn send(&mut self, ctx: &AreaCtx<'_>) {
        let text = self.draft.trim();
        if text.is_empty() || self.sending.is_some() || !self.drives() {
            return;
        }
        let body = json!({ "text": text }).to_string();
        self.sends += 1;
        let seq = self.sends;
        self.sending = Some((text.to_owned(), ctx.time(), seq));
        let wrap = move |a| Reply::Sent(seq, a);
        self.send_call(ctx, EngineCall::post(PROMPT, body), wrap);
    }

    /// Asks the host to stop the turn that runs.
    pub(super) fn stop_turn(&self, ctx: &AreaCtx<'_>) {
        if self.drives() {
            self.send_call(ctx, EngineCall::post(ABORT, "{}"), Reply::Stopped);
        }
    }

    /// Whether the host's agent is at work, as far as this guest sees.
    pub(super) fn is_busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Leaves the session; the transcript stays to read.
    pub(super) fn leave(&mut self, ctx: &AreaCtx<'_>) {
        if !self.is_live() {
            return;
        }
        // Dropping the stream only stops reading: the engine's guest leaves when told.
        self.stream = None;
        self.end(YOU_LEFT.to_owned());
        if ctx.engine().is_running() {
            self.send_call(ctx, EngineCall::post(LEAVE, "{}"), Reply::Left);
        }
    }

    /// The dock closed: leaves, and starts over the next time.
    pub(super) fn close(&mut self, ctx: &AreaCtx<'_>) {
        self.leave(ctx);
        *self = Self {
            // Whether leaving worked is still to come.
            inbox: Arc::clone(&self.inbox),
            // A late answer to a send from before must not count for a send after joining again.
            sends: self.sends,
            ..Self::default()
        };
    }
}

fn refused(ctx: &AreaCtx<'_>, why: &str) {
    ctx.toast(
        ToastOpts::new("Couldn't send", why)
            .tone(ToastTone::Warn)
            .timeout(4000.0),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watching() -> Join {
        Join {
            phase: Phase::Watching,
            ..Join::default()
        }
    }

    fn texts(j: &Join) -> Vec<&str> {
        j.turns.iter().map(|t| t.text.as_str()).collect()
    }

    fn welcome(turns: &str) -> String {
        format!(
            r#"{{"kind":"welcome","header":{{"sessionId":"s","title":"T","model":"m","hostName":"h","startedAt":1}},"transcript":[{turns}],"participants":[],"readOnly":true}}"#
        )
    }

    #[test]
    fn a_reconnect_adds_what_was_missed_and_a_full_replay_starts_over() {
        let mut j = watching();
        let a = r#"{"role":"user","text":"a"}"#;
        let b = r#"{"role":"assistant","text":"b"}"#;
        let c = r#"{"role":"user","text":"c"}"#;
        j.on_line(&welcome(&format!("{a},{b}")));
        j.on_line(&welcome(c));
        assert_eq!(texts(&j), ["a", "b", "c"]);
        j.on_line(&welcome(&format!("{a},{b},{c}")));
        assert_eq!(texts(&j), ["a", "b", "c"]);
        assert!(j.turns[0].from_host && !j.turns[1].from_host);
    }

    #[test]
    fn a_turn_replayed_while_it_runs_ends_once() {
        let mut j = watching();
        j.on_line(&welcome(
            r#"{"role":"assistant","text":"half","live":true}"#,
        ));
        assert!(j.is_busy() && j.turns.is_empty());
        j.on_line(r#"{"kind":"event","event":{"type":"token","text":" more"}}"#);
        j.on_line(r#"{"kind":"event","event":{"type":"done"}}"#);
        assert_eq!(texts(&j), ["half more"]);
        assert!(!j.is_busy());
    }

    #[test]
    fn a_lone_surrogate_does_not_lose_the_frame() {
        let mut j = watching();
        j.on_line(r#"{"kind":"event","event":{"type":"token","text":"x\ud83d"}}"#);
        assert!(j.pending.text.starts_with('x'));
    }
}
