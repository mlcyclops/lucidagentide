// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What this program asks the TypeScript engine to do while both run (`docs/parity/internal-calls.md`; the other side is
//! `desktop/internal_routes.ts`).
//!
//! A call goes over the engine's socket file to the engine this program started, with a token that only the two of them
//! have. Like every request it is sent at most once: after [`CallError::NoAnswer`] nobody knows whether it was done.
//! The records (a block, a report's reach-out, a command event) go one after the other through a queue. One that the
//! engine did not get waits there, and is sent once an engine is up.

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::header::{HeaderMap, HeaderValue, InvalidHeaderValue};
use hyper::{Request, client, header};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::HealthVerdict;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;

use crate::engine::{Engine, EngineState, Identity, NOT_IT};
use crate::health;
use crate::link::{self, Stream};
use crate::log::log;
use crate::security_review::Reviewed;
use crate::settings::{SignInPlan, SignInSeen};

pub(crate) const HEADER: &str = "x-lucid-internal";
/// Longer than [`BUSY_WAIT`], so that one that takes no connection counts as silent there.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// For everything but a clone, which takes as long as the network does.
const ANSWER_WAIT: Duration = Duration::from_secs(30);
/// For the files of a message, which are scanned.
const FILES_WAIT: Duration = Duration::from_mins(2);
/// A message with the text of its files.
const MESSAGE_MAX: usize = 32 * 1024 * 1024;
/// For the question whether it is busy. One that is silent for longer hangs.
const BUSY_WAIT: Duration = Duration::from_secs(5);
const ANSWER_MAX: usize = 64 * 1024;
/// For the list of skills, which grows with what is installed.
const SKILLS_MAX: usize = 4 * 1024 * 1024;
/// For the recorded activity of a session, which grows with its turns.
const STEPS_MAX: usize = 32 * 1024 * 1024;
/// How many records are kept. The oldest goes first.
const KEPT_MAX: usize = 200;
/// Before a kept record goes again to an engine that stayed up and did not get it.
const SEND_AGAIN: Duration = Duration::from_secs(1);

/// Why a call has no result.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CallError {
    /// The engine did not get it. It can be made again.
    #[error("the TypeScript engine was not asked: {0}")]
    NotSent(String),
    /// The engine may have done it.
    #[error("the TypeScript engine did not answer, it may have done what it was asked: {0}")]
    NoAnswer(String),
    /// The engine did not do it, for this reason.
    #[error("the TypeScript engine refused: {0}")]
    Refused(String),
}

/// A call or a text that was blocked, for the Security panel. Never the content itself.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Block<'a> {
    /// What was blocked, such as `skill_import`.
    pub tool: &'a str,
    /// `critical`, `high`, `medium`, `low` or `info`.
    pub severity: &'a str,
    /// A short summary of what was found.
    pub findings: &'a str,
    /// Why it was blocked.
    pub reason: &'a str,
    /// The session it happened in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<&'a str>,
}

/// What a report did on the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ReachoutKind {
    /// It fetched from a repository's remote.
    ReportFetch,
    /// It listed a repository's pull requests.
    ReportPrList,
}

/// What the agent wanted to do, for the audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum GateKind {
    /// It wanted to run a command or code.
    #[serde(rename = "exec_decision")]
    Exec,
    /// It wanted to reach a site, or to open a file in the browser.
    #[serde(rename = "egress_decision")]
    Egress,
    /// It wanted a folder for good.
    #[serde(rename = "sandbox_grant")]
    Folder,
    /// The rules of a goal kept it from something.
    #[serde(rename = "loop_block")]
    Goal,
}

/// A decision about a call of the agent, for the audit. Never the command itself.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GateDecision {
    #[serde(rename = "type")]
    pub(crate) kind: GateKind,
    /// `allow` or `block`.
    pub(crate) decision: &'static str,
    /// `critical`, `high` or `medium`.
    pub(crate) severity: &'static str,
    /// The program, or what kind of reach.
    pub(crate) tool: String,
    /// The risk of a command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tier: Option<&'static str>,
    /// At most 300 UTF-16 units.
    pub(crate) reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) session_id: Option<String>,
    /// Which rule of a goal it was, for the goal's report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) why: Option<&'static str>,
}

/// The answer to a call the agent asked the TypeScript engine about.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CallAnswer<'a> {
    pub(crate) id: &'a str,
    pub(crate) allow: bool,
    /// Why not, for the agent.
    pub(crate) reason: &'a str,
    /// Every site is open, so it does not matter where one leads.
    pub(crate) any_site: bool,
}

/// Whether a commit from the commit panel may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "a commit runs or does not")]
pub enum CommitDecision {
    /// It runs, and so do the repository's hooks.
    Allow,
    /// It is refused.
    Block,
}

/// How a `/` command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CommandMode {
    /// Its text is sent as a chat turn.
    Send,
    /// Its text is applied as a skill.
    Skill,
}

/// What became of a drafted `/` command, for the telemetry. Never its text.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "event")]
#[non_exhaustive]
pub enum CommandEvent<'a> {
    /// It was saved.
    #[serde(rename = "command_created")]
    Created {
        /// The command's name.
        name: &'a str,
        /// How it runs.
        mode: CommandMode,
    },
    /// It was not saved.
    #[serde(rename = "command_rejected")]
    Rejected {
        /// The command's name, empty when the draft was not valid.
        name: &'a str,
        /// Why, 1 to 300 characters (UTF-16 units). Anything else is refused.
        reason: &'a str,
    },
}

/// What only the TypeScript engine knows of the browser relay host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the fields of the call")]
pub struct RelayHost {
    /// LUCID's gated launcher as an argv, on that engine's Bun.
    pub host_command: Option<Vec<String>>,
    /// The omp that engine resolved, when it was asked for.
    pub omp_bin: Option<String>,
    /// Why that engine cannot start an omp.
    #[serde(default)]
    pub failed: Option<String>,
}

/// One skill omp would load for a workspace, without the hidden and the nameless ones.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DiscoveredSkill {
    /// Unique across roots.
    pub name: String,
    /// From its frontmatter, empty when it has none.
    pub description: String,
    /// omp's `provider:level`.
    pub source: String,
    /// The `SKILL.md`.
    pub file_path: PathBuf,
    /// Its folder.
    pub base_dir: PathBuf,
    /// `/skill:<name>` as the running session knows it.
    pub native_invocation: Option<String>,
}

/// What a main agent that this program starts needs of the TypeScript engine.
#[derive(Clone, PartialEq, Deserialize)]
#[non_exhaustive]
pub struct PreparedAgent {
    /// The settings file with the skills of its workspace.
    pub skills: PathBuf,
    /// The addresses for LUCID's extensions, each with the agents' token of that engine.
    pub env: BTreeMap<String, String>,
    /// `mcpServers` of a session, some with a key.
    #[serde(rename = "mcpServers")]
    pub mcp_servers: serde_json::Value,
}

/// Folders of a contained start on Windows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::exhaustive_structs, reason = "the two lists of the call")]
pub struct Folders {
    /// To read.
    pub rx: Vec<String>,
    /// To read and write.
    pub rw: Vec<String>,
}

/// What the TypeScript engine makes of a message of the window.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
#[expect(clippy::exhaustive_enums, reason = "the caller must handle both")]
pub enum ChatAsk {
    /// It does not go to the agent.
    Refused {
        /// Why, for the person.
        refused: String,
    },
    /// It goes to the agent.
    Ready {
        /// What the agent gets.
        text: String,
        /// What the windows show.
        shown: String,
        /// What a turn that runs already gets instead. May be empty.
        note: String,
        /// The goal that runs, in whose turn the message is.
        #[serde(default)]
        goal: Option<Box<Goal>>,
    },
}

/// What the turn of a goal goes by. The TypeScript engine has the goal and runs its rounds as messages.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Goal {
    /// The same over all rounds.
    pub id: String,
    /// The message is the goal's own and not the user's.
    pub own: bool,
    /// Nobody is there to answer a card.
    pub unattended: bool,
    /// The goal runs in full auto.
    pub full_auto: bool,
    /// The tier of each row, by their names.
    pub dial: BTreeMap<String, String>,
    /// The same from the moment on that words from an edit link reach the agent.
    pub guest_dial: BTreeMap<String, String>,
}

/// Without the texts, which are the person's.
impl std::fmt::Debug for ChatAsk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Refused { .. } => "Refused",
            Self::Ready { .. } => "Ready",
        })
    }
}

/// Whether the window is in Creator mode, which has rules of its own for the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a switch")]
pub enum CreatorMode {
    /// It is.
    On,
    /// It is not.
    Off,
}

/// How the main chat stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the chat builds it")]
pub struct ChatState {
    /// The session that is open.
    pub session_id: Option<String>,
    /// When the turn that runs began, epoch ms.
    pub started_at: Option<u64>,
    /// What the user asked for last.
    pub task: String,
    /// The model of the session.
    pub model: String,
    /// The user chose full auto for the chat.
    pub full_auto: bool,
    /// The goal that words from an edit link took full auto away from.
    pub guest_goal: Option<String>,
}

/// A want that was carried out, and whether it went well.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the chat builds it")]
pub struct Done {
    /// The number of the want.
    pub n: u64,
    /// It went well.
    pub ok: bool,
}

/// What the engine wants of the chat.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct Wanted {
    /// The process of the engine, by which the numbers count.
    pub from: String,
    /// In this order. One is said again until it is done.
    pub wants: Vec<Want>,
}

/// One want.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct Want {
    /// Its number.
    pub n: u64,
    /// What is to be done.
    #[serde(flatten)]
    pub what: What,
}

/// What the chat is to do.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
#[non_exhaustive]
pub enum What {
    /// A new agent and a new session.
    Restart,
    /// A new agent, the same session.
    Keep,
    /// A new session.
    New,
    /// No agent, until [`Free`](Self::Free).
    Hold,
    /// The agent may start again.
    Free,
    /// Give the agent a note.
    Note {
        /// What it says.
        text: String,
        /// It came over the edit link of a shared session.
        guest: bool,
    },
}

/// What the agent's tools told the engine for a turn.
#[derive(Debug, Deserialize)]
#[non_exhaustive]
pub struct TurnEvents {
    /// The number of this answer, for the next question.
    pub n: u64,
    /// In the order they came.
    pub events: Vec<serde_json::Value>,
}

/// A chat turn of this program that is over, for the profile and the logs of the TypeScript engine.
#[derive(Clone, Serialize)]
#[expect(clippy::exhaustive_structs, reason = "the chat builds it")]
pub struct EndedTurn {
    /// omp's session.
    pub session: String,
    /// What the agent got.
    pub asked: String,
    /// The whole answer.
    pub answer: String,
    /// Its model.
    pub model: String,
    /// How it ran; `None` when omp never got the prompt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ran: Option<Ran>,
}

/// Without the texts.
impl std::fmt::Debug for EndedTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EndedTurn")
            .field("session", &self.session)
            .field("model", &self.model)
            .field("ran", &self.ran)
            .finish_non_exhaustive()
    }
}

/// The clocks and counts of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::exhaustive_structs, reason = "the chat builds it")]
pub struct Ran {
    /// When omp got the prompt, in milliseconds since 1970.
    pub started_at: u64,
    /// Milliseconds from then to the end.
    pub took_ms: u64,
    /// Milliseconds from then to the first text or thinking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_ms: Option<u64>,
    /// Whether there was output and nothing failed.
    pub ok: bool,
    /// What the context held.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_in: Option<f64>,
    /// What it cost, in US dollars.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

/// Names only: the addresses carry a token.
impl std::fmt::Debug for PreparedAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparedAgent")
            .field("skills", &self.skills)
            .field("env", &self.env.keys())
            .finish_non_exhaustive()
    }
}

/// What stands in the way of an end of the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EndNow {
    /// Nothing.
    Free,
    /// What would be cut off, for the user.
    Busy(String),
    /// It cannot say: it is not up, or it is silent.
    NoAnswer,
}

/// The key a lane signs its calls with.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LaneKey<'a> {
    pub(crate) lane_id: &'a str,
    pub(crate) key: &'a str,
    /// Refuse it again. A key the lane got since stays.
    pub(crate) drop: bool,
}

/// The way to the engine's internal calls.
#[derive(Clone)]
pub struct InternalCalls {
    engine: watch::Receiver<EngineState>,
    public_port: u16,
    token: Arc<str>,
    /// One for all copies.
    kept: Arc<Mutex<Kept>>,
}

/// Which records make room when there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rank {
    /// The oldest of all goes.
    Held,
    /// It goes before any other.
    Spare,
}

/// A record as it goes out.
struct Record {
    path: &'static str,
    body: Bytes,
    /// What the log calls it.
    what: Cow<'static, str>,
    /// The caller, when it waits to hear what became of this one. Dropping it says that the record waits.
    reply: Option<oneshot::Sender<Result<(), CallError>>>,
    rank: Rank,
}

impl Record {
    /// Says in the log that this one did not go out right away, so that it leaves a trace if it never does.
    fn say_waits(&self) {
        log(format_args!(
            "internal: {} waits for the TypeScript engine",
            self.what
        ));
    }

    /// Nobody waits for an answer to it any more.
    fn let_go(&mut self) {
        if self.reply.take().is_some() {
            self.say_waits();
        }
    }
}

/// The records that are not sent yet.
#[derive(Default)]
struct Kept {
    /// The oldest first. Only that one can have a caller that waits: it came when nothing was before it.
    waiting: VecDeque<Record>,
    /// Those that had to make room since the log said how many.
    dropped: usize,
    /// A task sends them.
    sending: bool,
    /// It has taken one out and does not know yet what became of it.
    on_its_way: bool,
}

impl Kept {
    fn make_room(&mut self) {
        while self.waiting.len() > KEPT_MAX {
            let spare = self
                .waiting
                .iter()
                .position(|record| record.rank == Rank::Spare);
            self.waiting.remove(spare.unwrap_or(0));
            self.dropped += 1;
        }
    }

    /// The one on its way did not arrive: it is the oldest again.
    fn put_back(&mut self, record: Record) {
        self.on_its_way = false;
        self.waiting.push_front(record);
        self.make_room();
    }

    fn say_dropped(&mut self) {
        let dropped = std::mem::take(&mut self.dropped);
        if dropped > 0 {
            log(format_args!(
                "internal: {dropped} older records for the TypeScript engine were dropped: more than {KEPT_MAX} waited"
            ));
        }
    }
}

/// The token is never printed.
impl std::fmt::Debug for InternalCalls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InternalCalls").finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Answer<T> {
    ok: bool,
    data: Option<T>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Cloned {
    ok: bool,
    path: Option<PathBuf>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Discovered {
    skills: Vec<DiscoveredSkill>,
}

#[derive(Deserialize)]
struct Names {
    names: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenChat {
    pub(crate) session_id: Option<String>,
    /// omp wrote it down, so that another omp can open it.
    #[serde(default)]
    pub(crate) stored: bool,
    /// The mode of the composer.
    #[serde(default)]
    pub(crate) ui: String,
    /// What waits for the next turn.
    #[serde(default)]
    pub(crate) notes: Vec<WaitingNote>,
}

/// A note that changes the engine it waits in.
#[derive(Serialize, Deserialize)]
pub(crate) struct WaitingNote {
    pub(crate) text: String,
    /// Somebody else than the user wrote it.
    pub(crate) guest: bool,
}

/// One lane of the fleet, as far as it decides who holds a session.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct LiveLane {
    /// The lane's id.
    pub id: String,
    /// The name it is shown by.
    pub name: String,
    /// The session it runs, once it has one.
    pub session_id: Option<String>,
    /// As the fleet says it; `stopped` and `error` hold nothing.
    pub status: String,
}

/// Which sessions the running chats hold, and which engine holds them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Live {
    /// The version of that engine, which an export names.
    pub app_version: String,
    /// The main chat's session.
    pub session_id: Option<String>,
    /// Whether the main chat is at work, so that opening another session would stop something.
    pub busy: bool,
    /// The session of the lane the main composer drives.
    pub driven: Option<String>,
    /// Every lane of the fleet.
    pub lanes: Vec<LiveLane>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StepsAsk<'a> {
    session_id: &'a str,
    user_total: u64,
}

#[derive(Deserialize)]
struct Steps {
    steps: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Busy {
    busy: Option<String>,
}

#[derive(Serialize)]
struct Nothing {}

/// The longest answer of the model that is read.
const COMPLETE_MAX: usize = 4 * 1024 * 1024;

#[derive(Deserialize)]
struct Completion {
    text: String,
}

/// For the text of an attached PDF: up to 4,000,000 UTF-16 units, each at most six bytes of JSON.
const PDF_MAX: usize = 32 * 1024 * 1024;

/// What the engine's PDF reader made of a file (`PdfTextReply` of `desktop/attachments.ts`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum PdfText {
    /// Its text, the pages joined, and how many pages it has.
    Text {
        /// The text.
        text: String,
        /// The page count.
        pages: u64,
    },
    /// The text is over the extraction limit.
    Over {
        /// Always true.
        over: bool,
    },
    /// Why there is no text.
    Unreadable {
        /// The reader's words.
        error: String,
    },
}

impl InternalCalls {
    /// `token` is the one the engine was handed at its start ([`crate::engine::HandOver::internal_token`]), and
    /// `public_port` the port it expects in `Host`.
    pub fn new(engine: watch::Receiver<EngineState>, public_port: u16, token: &str) -> Self {
        Self {
            engine,
            public_port,
            token: token.into(),
            kept: Arc::default(),
        }
    }

    /// The model's answer to a prompt, `""` when the engine has none. There is no time limit, for a local model takes
    /// long; dropping the future closes the connection, and the engine stops the model.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn complete(&self, system: &str, user: &str) -> Result<String, CallError> {
        #[derive(Serialize)]
        struct Prompt<'a> {
            system: &'a str,
            user: &'a str,
        }
        let prompt = Prompt { system, user };
        let answer = self.ask("/internal/complete", &prompt, None, COMPLETE_MAX);
        let completion: Option<Completion> = taken(answer.await?)?;
        Ok(completion.ok_or_else(no_data)?.text)
    }

    /// What that engine holds for a question asked beside the chat (`sideView` of `desktop/dev.ts`). `arg` is the
    /// query, the session, the lane or the window the view is about.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn side_view(&self, view: &str, arg: &str) -> Result<serde_json::Value, CallError> {
        #[derive(Serialize)]
        struct View<'a> {
            view: &'a str,
            arg: &'a str,
        }
        #[derive(Deserialize)]
        struct Seen {
            view: serde_json::Value,
        }
        let asked = View { view, arg };
        let found: Option<Seen> = self.data("/internal/side/view", &asked, SKILLS_MAX).await?;
        Ok(found.ok_or_else(no_data)?.view)
    }

    /// A question about a sender of a browser or preview request, or word of the browser's state
    /// (`browserAndPreview` of `desktop/dev.ts`).
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn browser(&self, said: &serde_json::Value) -> Result<serde_json::Value, CallError> {
        let told: Option<serde_json::Value> =
            self.data("/internal/browser", said, SKILLS_MAX).await?;
        Ok(told.unwrap_or_default())
    }

    /// Restarts the agent program, so that it starts with what is stored now.
    ///
    /// # Errors
    /// See [`CallError`]; the same holds for the other calls.
    pub async fn restart_agent(&self) -> Result<(), CallError> {
        self.done("/internal/agent/restart", &Nothing {}).await
    }

    /// The same without ending the open chat, as after a change of the account in use.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn restart_agent_keeping(&self) -> Result<(), CallError> {
        let keep = serde_json::json!({ "keep": true });
        self.done("/internal/agent/restart", &keep).await
    }

    /// The workspace was changed here: restarts the agent in it and tells the guests of a shared session.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn workspace_changed(&self) -> Result<(), CallError> {
        self.done("/internal/workspace/changed", &Nothing {}).await
    }

    /// Has the engine read the stored keys again. New ones are set and ones that are gone are removed. Agents started
    /// after that get them.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn reload_credentials(&self) -> Result<(), CallError> {
        self.done("/internal/credentials/reload", &Nothing {}).await
    }

    /// Records a block where the Security panel shows it. `Ok` says that the engine has it, or that it waits: behind
    /// others, or for an engine. Dropping the future does not lose it, and the same holds for the other two records.
    ///
    /// # Errors
    /// The engine refused it or gave no answer; it is not sent again. Only a record that had nothing before it says so,
    /// for the others the log does. Never [`CallError::NotSent`].
    pub async fn record_block(&self, block: &Block<'_>) -> Result<(), CallError> {
        let what = format!("a block of {}", block.tool);
        self.record("/internal/security/block", what.into(), block)
            .await
    }

    /// Puts a report's reach-out to the network into the audit. `reason` says where to and how it went, in 1 to 300
    /// characters (UTF-16 units); anything else is refused. `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn record_reachout(&self, kind: ReachoutKind, reason: &str) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Reachout<'a> {
            #[serde(rename = "type")]
            kind: ReachoutKind,
            tool: &'static str,
            reason: &'a str,
        }
        let tool = match kind {
            ReachoutKind::ReportFetch => "git",
            ReachoutKind::ReportPrList => "gh",
        };
        let body = Reachout { kind, tool, reason };
        let what = "a report's reach-out".into();
        self.record("/internal/security/event", what, &body).await
    }

    /// Puts into the audit what became of the agent's wish for a secret: `prompt`, `allow` or `block`. `reason` has
    /// names only.
    pub(crate) async fn record_secret(
        &self,
        decision: &str,
        reason: &str,
    ) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Asked<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            tool: &'static str,
            decision: &'a str,
            reason: &'a str,
        }
        let body = Asked {
            kind: "secret_intake",
            tool: "request_secret",
            decision,
            reason,
        };
        self.record(
            "/internal/security/event",
            "a request for a secret".into(),
            &body,
        )
        .await
    }

    /// Puts a decision about a call of the agent into the audit. `Ok` as for [`Self::record_block`].
    pub(crate) async fn record_decision(&self, decision: &GateDecision) -> Result<(), CallError> {
        let what = format!("a decision about {}", decision.tool);
        self.record("/internal/security/event", what.into(), decision)
            .await
    }

    /// Answers a call that came as a `decide` among the events of a turn.
    pub(crate) async fn chat_answer(&self, answer: &CallAnswer<'_>) -> Result<(), CallError> {
        self.done("/internal/chat/answer", answer).await
    }

    /// Puts into the audit whether a commit from the commit panel may run the repository's hooks, and why, in 1 to 300
    /// characters (UTF-16 units). `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn record_commit(
        &self,
        decision: CommitDecision,
        reason: &str,
    ) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Commit<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            tool: &'static str,
            decision: CommitDecision,
            reason: &'a str,
        }
        let body = Commit {
            kind: "exec_decision",
            tool: "git_ai.commit",
            decision,
            reason,
        };
        let what = "a commit decision".into();
        self.record("/internal/security/event", what, &body).await
    }

    /// Puts into the audit that the user started an app from the preview panel; `reason` is cut to 300 characters.
    /// `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn record_launch(&self, reason: &str) -> Result<(), CallError> {
        let cut: String = reason.chars().take(150).collect();
        let body = serde_json::json!({
            "type": "preview_electron_launch",
            "tool": "preview",
            "reason": if reason.encode_utf16().count() > 300 { cut.as_str() } else { reason },
        });
        let what = "an app launch".into();
        self.record("/internal/security/event", what, &body).await
    }

    /// Puts what the user did with rows of the Security panel into the audit: the acts of one request as one record,
    /// so that they take one place among those kept. `Ok` as for [`Self::record_block`].
    pub(crate) async fn record_review(&self, acts: &[Reviewed]) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Reviews<'a> {
            r#type: &'static str,
            acts: &'a [Reviewed],
        }
        let what = "a review of the Security panel".into();
        let body = Reviews {
            r#type: "reviews",
            acts,
        };
        self.record("/internal/security/event", what, &body).await
    }

    /// The omp and the launcher command the group `browser-relay` goes by. `omp` asks for the omp too, which the
    /// engine may have to probe first.
    ///
    /// # Errors
    /// [`CallError`] when the engine was not asked or did not answer.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the one field of the call"
    )]
    pub async fn relay_host(&self, omp: bool) -> Result<RelayHost, CallError> {
        let body = serde_json::json!({ "omp": omp });
        let answer = self.ask(
            "/internal/browser-relay/host",
            &body,
            Some(FILES_WAIT),
            ANSWER_MAX,
        );
        taken(answer.await?)?.ok_or_else(no_data)
    }

    /// Puts something that happened to a scheduled job into the audit, in 1 to 200 characters.
    /// `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the event's two two-way fields"
    )]
    pub async fn record_job(
        &self,
        allowed: bool,
        medium: bool,
        reason: &str,
    ) -> Result<(), CallError> {
        let body = serde_json::json!({
            "type": "scheduled_job",
            "tool": "scheduled_job",
            "decision": if allowed { "allow" } else { "block" },
            "severity": if medium { "medium" } else { "info" },
            "reason": reason,
        });
        let what = "a scheduled job's event".into();
        self.record("/internal/security/event", what, &body).await
    }

    /// Writes down what became of a drafted `/` command. `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn command_event(&self, event: CommandEvent<'_>) -> Result<(), CallError> {
        let what = "a command event".into();
        self.record("/internal/command/event", what, &event).await
    }

    /// Says in the log how many records the TypeScript engine never got. For the end of the program.
    pub fn report_unsent(&self) {
        let mut kept = self.kept();
        kept.say_dropped();
        let unsent = kept.waiting.len() + usize::from(kept.on_its_way);
        if unsent > 0 {
            log(format_args!(
                "internal: {unsent} records for the TypeScript engine were not sent"
            ));
        }
    }

    /// The skills omp would load for the workspace, which is a full path. The list is empty when the engine cannot find
    /// them out.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn discover_skills(
        &self,
        workspace: &Path,
    ) -> Result<Vec<DiscoveredSkill>, CallError> {
        #[derive(Serialize)]
        struct Discover<'a> {
            workspace: &'a Path,
        }
        let found: Option<Discovered> = self
            .data(
                "/internal/skills/discover",
                &Discover { workspace },
                SKILLS_MAX,
            )
            .await?;
        Ok(found.ok_or_else(no_data)?.skills)
    }

    /// Every name a skill of the workspace has, hidden ones included. The workspace is a full path.
    ///
    /// # Errors
    /// See [`CallError`]. The engine refuses when omp cannot find them out.
    pub async fn skill_names(&self, workspace: &Path) -> Result<Vec<String>, CallError> {
        #[derive(Serialize)]
        struct Ask<'a> {
            workspace: &'a Path,
            names: bool,
        }
        let ask = Ask {
            workspace,
            names: true,
        };
        let found: Option<Names> = self
            .data("/internal/skills/discover", &ask, SKILLS_MAX)
            .await?;
        Ok(found.ok_or_else(no_data)?.names)
    }

    /// Has the engine prepare the start of a main agent in the workspace, which is a full path.
    ///
    /// # Errors
    /// See [`CallError`]. Then nothing may be started.
    pub async fn prepare_agent(&self, workspace: &Path) -> Result<PreparedAgent, CallError> {
        #[derive(Serialize)]
        struct Prepare<'a> {
            workspace: &'a Path,
        }
        let prepared = self
            .data(
                "/internal/agent/prepare",
                &Prepare { workspace },
                SKILLS_MAX,
            )
            .await?;
        prepared.ok_or_else(no_data)
    }

    /// What `asked`, the body of a message without its images, is for the agent and the windows: its files read and
    /// scanned, and who watches. `model` is the one it would run on.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_ask(
        &self,
        model: &str,
        asked: &serde_json::Map<String, serde_json::Value>,
    ) -> Result<ChatAsk, CallError> {
        #[derive(Serialize)]
        struct Message<'a> {
            model: &'a str,
            asked: &'a serde_json::Map<String, serde_json::Value>,
        }
        let body = Message { model, asked };
        let answer = self.ask("/internal/chat/ask", &body, Some(FILES_WAIT), MESSAGE_MAX);
        taken(answer.await?)?.ok_or_else(no_data)
    }

    /// What stands before the text of the next turn in `session`: persona, skill, profile and the rest that engine
    /// keeps. A session gets the recalled memory once.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_preamble(
        &self,
        session: &str,
        creator: CreatorMode,
    ) -> Result<String, CallError> {
        #[derive(Serialize)]
        struct Turn<'a> {
            session: &'a str,
            creator: bool,
        }
        #[derive(Deserialize)]
        struct Built {
            preamble: String,
        }
        let built: Option<Built> = self
            .data(
                "/internal/chat/preamble",
                &Turn {
                    session,
                    creator: creator == CreatorMode::On,
                },
                SKILLS_MAX,
            )
            .await?;
        Ok(built.ok_or_else(no_data)?.preamble)
    }

    /// The chat's agent wrote the file `path`, which the other agents on that checkout leave alone.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_wrote(&self, path: &str) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Wrote<'a> {
            path: &'a str,
        }
        self.done("/internal/chat/wrote", &Wrote { path }).await
    }

    /// Hands a turn that is over to the profile, the turn log and the latency log.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_ended(&self, turn: &EndedTurn) -> Result<(), CallError> {
        self.done("/internal/chat/ended", turn).await
    }

    /// What the agent's tools told that engine for the turn in `session` since the last call: events of the window's
    /// stream, and `{"type":"beat"}`. Waits for the first, but not for long. `got`: the number of the last answer that
    /// arrived, 0 before the first; what went into a later one comes again.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_events(&self, session: &str, got: u64) -> Result<TurnEvents, CallError> {
        #[derive(Serialize)]
        struct Turn<'a> {
            session: &'a str,
            got: u64,
        }
        let turn = Turn { session, got };
        let came = self.data("/internal/chat/events", &turn, MESSAGE_MAX);
        came.await?.ok_or_else(no_data)
    }

    /// Says how the chat stands and which wants it carried out, and gets what that engine wants of it. Waits for the
    /// first, but not for long.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_sync(&self, state: &ChatState, done: &[Done]) -> Result<Wanted, CallError> {
        #[derive(Serialize)]
        struct Now<'a> {
            state: &'a ChatState,
            done: &'a [Done],
        }
        let now = Now { state, done };
        let wanted = self.data("/internal/chat/sync", &now, SKILLS_MAX).await?;
        wanted.ok_or_else(no_data)
    }

    /// The lane that has `session` open, as the window reads it, or none.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_held(&self, session: &str) -> Result<Option<serde_json::Value>, CallError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Which<'a> {
            session_id: &'a str,
        }
        #[derive(Deserialize)]
        struct Holder {
            held: Option<serde_json::Value>,
        }
        let which = Which {
            session_id: session,
        };
        let holder: Option<Holder> = self.data("/internal/chat/held", &which, ANSWER_MAX).await?;
        Ok(holder.ok_or_else(no_data)?.held)
    }

    /// Why the chat's agent must not be ended though the chat does not use it, or none.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_needed(&self) -> Result<Option<String>, CallError> {
        #[derive(Deserialize)]
        struct Needed {
            why: Option<String>,
        }
        let needed: Option<Needed> = self
            .data("/internal/chat/needed", &Nothing {}, ANSWER_MAX)
            .await?;
        Ok(needed.ok_or_else(no_data)?.why)
    }

    /// The folders the user gave the agent for good, of those that a start with the folders `given` may add. Each was
    /// looked at again there.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_folders(&self, given: &Folders) -> Result<Folders, CallError> {
        let kept = self
            .data("/internal/chat/folders", given, ANSWER_MAX)
            .await?;
        kept.ok_or_else(no_data)
    }

    /// A person gave the agent a folder for good: its tool may fetch it there now, once.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_folder_granted(
        &self,
        path: &str,
        mode: &str,
        reason: &str,
    ) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Granted<'a> {
            path: &'a str,
            mode: &'a str,
            reason: &'a str,
        }
        let granted = Granted { path, mode, reason };
        self.done("/internal/chat/folder-granted", &granted).await
    }

    /// Asks the TypeScript engine `/internal/share/{what}` for a share this program hosts. `max`: the largest answer.
    pub(crate) async fn share_ask(
        &self,
        what: &str,
        body: &serde_json::Value,
        max: usize,
    ) -> Result<Option<serde_json::Value>, CallError> {
        self.data(&format!("/internal/share/{what}"), body, max)
            .await
    }

    /// The engine's states, as they change.
    pub(crate) fn engine_states(&self) -> watch::Receiver<EngineState> {
        self.engine.clone()
    }

    /// Puts what happened to a share or a guest of it into the audit. `Ok` as for [`Self::record_block`]. That a guest
    /// came or left makes room for any other record, and takes none: guests decide how often it happens.
    pub(crate) async fn share_audit(
        &self,
        action: &str,
        meta: &serde_json::Value,
    ) -> Result<(), CallError> {
        let body = serde_json::json!({ "action": action, "meta": meta });
        let what = "what happened to a share".into();
        let rank = if action.starts_with("guest_") {
            Rank::Spare
        } else {
            Rank::Held
        };
        self.keep("/internal/share/audit", what, &body, rank).await
    }

    /// Gives that engine a note that waited here. `Ok` as for [`Self::record_block`].
    pub(crate) async fn hand_note(&self, note: &WaitingNote) -> Result<(), CallError> {
        let what = "a note for the agent".into();
        self.record("/internal/chat/note", what, note).await
    }

    /// The drafts for the user in a tool call of this title and these arguments, as events of the window's stream.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_handoff(
        &self,
        title: &str,
        args: &serde_json::Value,
    ) -> Result<Vec<serde_json::Value>, CallError> {
        #[derive(Serialize)]
        struct Call<'a> {
            title: &'a str,
            args: &'a serde_json::Value,
        }
        self.events("/internal/chat/handoff", &Call { title, args })
            .await
    }

    async fn events(
        &self,
        path: &str,
        body: &impl Serialize,
    ) -> Result<Vec<serde_json::Value>, CallError> {
        #[derive(Deserialize)]
        struct Came {
            events: Vec<serde_json::Value>,
        }
        let came: Option<Came> = self.data(path, body, MESSAGE_MAX).await?;
        Ok(came.ok_or_else(no_data)?.events)
    }

    /// Records a block and says its id, to show it with. [`record_block`](Self::record_block) keeps one that did not
    /// get there.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn block_id(&self, block: &Block<'_>) -> Result<String, CallError> {
        #[derive(Deserialize)]
        struct Recorded {
            id: String,
        }
        let recorded: Option<Recorded> = self
            .data("/internal/security/block", block, ANSWER_MAX)
            .await?;
        Ok(recorded.ok_or_else(no_data)?.id)
    }

    /// The model a new session starts on, of those in its `options` (omp's `configOptions`); "" leaves omp's.
    /// `last`: the one the chat ran on last.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn chat_start_model(
        &self,
        options: &serde_json::Value,
        last: &str,
    ) -> Result<String, CallError> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Offered<'a> {
            config_options: &'a serde_json::Value,
            remembered: &'a str,
        }
        #[derive(Deserialize)]
        struct Start {
            model: String,
        }
        let offered = Offered {
            config_options: options,
            remembered: last,
        };
        let start: Option<Start> = self
            .data("/internal/chat/startup-model", &offered, ANSWER_MAX)
            .await?;
        Ok(start.ok_or_else(no_data)?.model)
    }

    /// Whether what a provider said means that the account's limit is used up, by omp's own list of texts.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn is_usage_limit(&self, error: &str) -> Result<bool, CallError> {
        #[derive(Serialize)]
        struct Said<'a> {
            error: &'a str,
        }
        #[derive(Deserialize)]
        struct Limit {
            limited: bool,
        }
        let limit: Option<Limit> = self
            .data("/internal/chat/usage-limit", &Said { error }, ANSWER_MAX)
            .await?;
        Ok(limit.ok_or_else(no_data)?.limited)
    }

    /// The session of the main chat, if it has one.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn current_session(&self) -> Result<Option<String>, CallError> {
        Ok(self.open_chat().await?.session_id)
    }

    /// The same with the mode of the composer.
    pub(crate) async fn open_chat(&self) -> Result<OpenChat, CallError> {
        let open = self.data("/internal/session", &Nothing {}, ANSWER_MAX);
        open.await?.ok_or_else(no_data)
    }

    /// Whether the sign-in or sign-out (`verb`) of `body` may start, and how its program is started.
    ///
    /// # Errors
    /// See [`CallError`]. Then nothing may be started.
    pub(crate) async fn auth_broker(
        &self,
        verb: &str,
        body: &serde_json::Value,
    ) -> Result<SignInPlan, CallError> {
        #[derive(Serialize)]
        struct Broker<'a> {
            verb: &'a str,
            body: &'a serde_json::Value,
        }
        let sign_in = Broker { verb, body };
        let plan = self.data("/internal/auth/broker", &sign_in, SKILLS_MAX);
        plan.await?.ok_or_else(no_data)
    }

    /// Tells the TypeScript engine why a sign-in it never saw was ended, for its own card of that provider. `Ok` as
    /// for [`Self::record_block`].
    pub(crate) async fn sign_in_ended(&self, oauth_id: &str, why: &str) -> Result<(), CallError> {
        let ended =
            serde_json::json!({ "verb": "ended", "body": { "oauthId": oauth_id, "why": why } });
        let what = "the end of a sign-in".into();
        self.record("/internal/auth/broker", what, &ended).await
    }

    /// The models the user is on and the version that ran before, which `GET /api/auth` needs.
    ///
    /// # Errors
    /// See [`CallError`].
    pub(crate) async fn auth_seen(&self) -> Result<SignInSeen, CallError> {
        let seen = self.data("/internal/auth/seen", &Nothing {}, ANSWER_MAX);
        seen.await?.ok_or_else(no_data)
    }

    /// Which sessions the main chat and the lanes hold.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn live_sessions(&self) -> Result<Live, CallError> {
        let live = self
            .data("/internal/history/live", &Nothing {}, SKILLS_MAX)
            .await?;
        live.ok_or_else(no_data)
    }

    /// Which sessions are held, and by which agent `id` is. With `release`, the main chat, if it holds `id` and no
    /// agent does, opens a new session first, which can take as long as starting an agent.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn held_sessions(&self, id: &str, release: Release) -> Result<Held, CallError> {
        let asked = AskHeld {
            id,
            release: release == Release::Main,
        };
        let answer = self.ask(
            "/internal/history/held",
            &asked,
            Some(FILES_WAIT),
            SKILLS_MAX,
        );
        taken(answer.await?)?.ok_or_else(no_data)
    }

    /// Tells the engine what of the running plugins it needs: their MCP servers, and where the remote-agents hub
    /// takes its calls. With `panel`, the answer is where that hub's panel opens.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn plugin_state(
        &self,
        state: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>, CallError> {
        let answer = self.ask(
            "/internal/plugins/state",
            state,
            Some(FILES_WAIT),
            ANSWER_MAX,
        );
        taken(answer.await?)
    }

    /// The activity recorded beside a session, after the recorder of the chat counts on from `user_total`, the user
    /// messages of its transcript.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn session_steps(
        &self,
        session_id: &str,
        user_total: u64,
    ) -> Result<Vec<serde_json::Value>, CallError> {
        let ask = StepsAsk {
            session_id,
            user_total,
        };
        let found: Option<Steps> = self
            .data("/internal/history/steps", &ask, STEPS_MAX)
            .await?;
        Ok(found.ok_or_else(no_data)?.steps)
    }

    /// The text of an attached PDF, whose reader is in that engine. It waits as long as the reader takes.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn pdf_text(&self, data: &[u8]) -> Result<PdfText, CallError> {
        #[derive(Serialize)]
        struct Pdf {
            data: String,
        }
        let body = Pdf {
            data: STANDARD.encode(data),
        };
        let answer = self.ask("/internal/attachments/pdf", &body, None, PDF_MAX);
        taken(answer.await?)?.ok_or_else(no_data)
    }

    /// Records that the scan refused an attached file or a change to a picture, as an event of the security panel with
    /// nothing to approve. `reason` is 1 to 300 characters (UTF-16 units). `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn record_scan_refusal(
        &self,
        tool: &'static str,
        reason: &str,
    ) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Refused<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            tool: &'static str,
            reason: &'a str,
        }
        let body = Refused {
            kind: "scanner_block",
            tool,
            reason,
        };
        let what = format!("a refusal of {tool}").into();
        self.record("/internal/security/event", what, &body).await
    }

    /// What would be cut off if the engine ended now (a chat turn, an import, a render), or `None`.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn busy(&self) -> Result<Option<String>, CallError> {
        let busy: Option<Busy> = self.data("/internal/busy", &Nothing {}, ANSWER_MAX).await?;
        Ok(busy.ok_or_else(no_data)?.busy)
    }

    /// The engine that is up, to tell it from a later one.
    pub(crate) fn who_is_up(&self) -> Option<Arc<Identity>> {
        match &*self.engine.borrow() {
            EngineState::Up(engine) => engine.identity(),
            EngineState::Down(_) => None,
        }
    }

    /// Whether the engine answers a call.
    pub(crate) async fn answers(&self) -> bool {
        matches!(timeout(BUSY_WAIT, self.busy()).await, Ok(Ok(_)))
    }

    /// Whether the engine should be ended now. One that is not up cannot say, and one that is silent hangs. One that
    /// gives another answer than a yes or a no works, and may work on something.
    pub(crate) async fn why_not_end(&self) -> EndNow {
        let Ok(asked) = timeout(BUSY_WAIT, self.busy()).await else {
            return EndNow::NoAnswer;
        };
        if matches!(&*self.engine.borrow(), EngineState::Down(_)) {
            return EndNow::NoAnswer;
        }
        match asked {
            Ok(None) => EndNow::Free,
            Ok(Some(why)) => EndNow::Busy(why),
            Err(e) => EndNow::Busy(format!("nobody knows whether it is busy: {e}")),
        }
    }

    /// Clones a repository into LUCID's folder for clones, or finds it there, and gives its folder. It waits as long as
    /// git takes. Dropping the future does not stop git.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn clone_repository(&self, url: &str) -> Result<PathBuf, CallError> {
        #[derive(Serialize)]
        struct Clone<'a> {
            url: &'a str,
        }
        let cloned: Cloned = self
            .ask(
                "/internal/workspace/clone",
                &Clone { url },
                None,
                ANSWER_MAX,
            )
            .await?;
        match cloned {
            Cloned {
                ok: true,
                path: Some(path),
                ..
            } => Ok(path),
            Cloned { error, .. } => Err(CallError::Refused(
                error.unwrap_or_else(|| "no reason given".to_owned()),
            )),
        }
    }

    /// Has the engine accept, or refuse again, the calls that a lane of this program signs.
    ///
    /// # Errors
    /// See [`CallError`].
    pub(crate) async fn lane_channel(&self, key: &LaneKey<'_>) -> Result<(), CallError> {
        self.done("/internal/lanes/channel", key).await
    }

    /// Changes each time the engine goes or comes back.
    pub(crate) fn engine_starts(&self) -> watch::Receiver<EngineState> {
        let mut starts = self.engine.clone();
        starts.mark_unchanged();
        starts
    }

    /// Marks a request that is passed on to the engine as one of this program, whatever it carried before. The engine
    /// answers it for a group it does not own when the table lends the route ([`crate::owners::OwnerTable::is_lent`]).
    /// Everything else it checks as for any request, the sender's own token included.
    ///
    /// # Errors
    /// The token cannot stand in a header.
    pub fn mark(&self, headers: &mut HeaderMap) -> Result<(), InvalidHeaderValue> {
        let mut token = HeaderValue::from_str(&self.token)?;
        token.set_sensitive(true);
        headers.insert(HEADER, token);
        Ok(())
    }

    async fn done(&self, path: &str, body: &impl Serialize) -> Result<(), CallError> {
        let _: Option<serde_json::Value> = self.data(path, body, ANSWER_MAX).await?;
        Ok(())
    }

    async fn data<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
        max: usize,
    ) -> Result<Option<T>, CallError> {
        taken(self.ask(path, body, Some(ANSWER_WAIT), max).await?)
    }

    /// The lock is never held while anything can fail.
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().expect("lock poisoned")
    }

    /// Puts a record in the queue, which every one goes through so that their order holds. With nothing before it, it
    /// says what became of it; `Ok` for one that waits.
    async fn record(
        &self,
        path: &'static str,
        what: Cow<'static, str>,
        body: &impl Serialize,
    ) -> Result<(), CallError> {
        self.keep(path, what, body, Rank::Held).await
    }

    /// [`Self::record`], with the rank it has when there is no room.
    async fn keep(
        &self,
        path: &'static str,
        what: Cow<'static, str>,
        body: &impl Serialize,
        rank: Rank,
    ) -> Result<(), CallError> {
        let body = encoded(body)?;
        let outcome = {
            let mut kept = self.kept();
            let first = kept.waiting.is_empty() && !kept.on_its_way;
            let (reply, outcome) = first.then(oneshot::channel).unzip();
            let record = Record {
                path,
                body,
                what,
                reply,
                rank,
            };
            if !first {
                record.say_waits();
            }
            kept.waiting.push_back(record);
            kept.make_room();
            // A task of its own: a caller that stops waiting must not lose the record.
            if !kept.sending {
                kept.sending = true;
                tokio::spawn(self.clone().send_kept());
            }
            outcome
        };
        match outcome {
            Some(outcome) => outcome.await.unwrap_or(Ok(())),
            None => Ok(()),
        }
    }

    async fn send(&self, record: &Record) -> Result<(), CallError> {
        let body = record.body.clone();
        let answer = self.exchange(record.path, body, Some(ANSWER_WAIT), ANSWER_MAX);
        let _: Option<serde_json::Value> = taken(answer.await?)?;
        Ok(())
    }

    /// Sends the records of the queue, one after the other, while an engine is up, and ends when none is left.
    async fn send_kept(self) {
        let mut engine = self.engine.clone();
        loop {
            let up = matches!(&*engine.borrow_and_update(), EngineState::Up(_));
            {
                let mut kept = self.kept();
                if kept.waiting.is_empty() {
                    kept.sending = false;
                    return;
                }
                if !up && let Some(first) = kept.waiting.front_mut() {
                    first.let_go();
                }
            }
            // Fails when nobody looks after an engine any more: the program ends.
            if !up
                && engine
                    .wait_for(|s| matches!(s, EngineState::Up(_)))
                    .await
                    .is_err()
            {
                return;
            }
            let mut record = {
                let mut kept = self.kept();
                kept.say_dropped();
                // Nobody else takes one out, and the queue was not empty.
                let Some(record) = kept.waiting.pop_front() else {
                    continue;
                };
                kept.on_its_way = true;
                record
            };
            match self.send(&record).await {
                Err(CallError::NotSent(_)) => {
                    record.let_go();
                    self.kept().put_back(record);
                    // Until the engine's state changes, or a moment when it stays up.
                    if let Ok(Err(_)) = timeout(SEND_AGAIN, engine.changed()).await {
                        return;
                    }
                }
                sent => {
                    self.kept().on_its_way = false;
                    let unheard = match record.reply {
                        // The caller may have stopped waiting.
                        Some(reply) => reply.send(sent).err().and_then(Result::err),
                        None => sent.err(),
                    };
                    // It may have arrived, or the engine does not take it.
                    if let Some(e) = unheard {
                        let what = record.what;
                        log(format_args!("internal: {what} is not sent again: {e}"));
                    }
                }
            }
        }
    }

    /// A connection to the engine this program started, who has to answer there before it is asked, and the engine,
    /// which whoever asks holds until it has its answer: a change of owner does not end an engine that is still asked.
    async fn connect(&self) -> Result<(Stream, Arc<Identity>, Engine), String> {
        let engine = match &*self.engine.borrow() {
            EngineState::Up(engine) => engine.clone(),
            EngineState::Down(reason) => return Err(reason.clone()),
        };
        let Some(who) = engine.identity() else {
            return Err("it was started by somebody else".to_owned());
        };
        let connecting = timeout(CONNECT_WAIT, link::connect(&engine.place));
        let (stream, listener) = connecting
            .await
            .map_err(|_| "no connection in time".to_owned())?
            .map_err(|e| e.to_string())?;
        if !engine.runs().await {
            return Err("it has just ended".to_owned());
        }
        if !engine.is(listener) {
            return Err(NOT_IT.to_owned());
        }
        Ok((stream, who, engine))
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
        wait: Option<Duration>,
        max: usize,
    ) -> Result<T, CallError> {
        self.exchange(path, encoded(body)?, wait, max).await
    }

    async fn exchange<T: DeserializeOwned>(
        &self,
        path: &str,
        body: Bytes,
        wait: Option<Duration>,
        max: usize,
    ) -> Result<T, CallError> {
        let not_sent = |e: String| CallError::NotSent(e);
        let request = Request::post(path)
            .header(header::HOST, format!("127.0.0.1:{}", self.public_port))
            .header(header::CONTENT_TYPE, "application/json")
            .header(HEADER, &*self.token)
            .body(Full::new(body))
            .map_err(|e| not_sent(e.to_string()))?;
        let (stream, who, _engine) = self.connect().await.map_err(not_sent)?;
        let handshake = client::conn::http1::handshake(TokioIo::new(stream)).await;
        let (mut sender, connection) = handshake.map_err(|e| not_sent(e.to_string()))?;
        // Set when the request goes out: a limit that runs out before says that the engine did not get it.
        let out = AtomicBool::new(false);
        let exchange = async {
            let answer = async {
                // As on every connection: nothing before the engine has proven itself.
                let proven = health::verdict(&mut sender, Full::default(), &who).await;
                if proven != Some(HealthVerdict::Ours) || sender.ready().await.is_err() {
                    return Err(not_sent(NOT_IT.to_owned()));
                }
                let failed = |e: hyper::Error| CallError::NoAnswer(e.to_string());
                out.store(true, Ordering::Relaxed);
                let response = sender.send_request(request).await.map_err(failed)?;
                let status = response.status();
                let body = Limited::new(response.into_body(), max);
                let body = body.collect().await;
                let body = body.map_err(|e| CallError::NoAnswer(e.to_string()))?;
                Ok((status, body.to_bytes()))
            };
            tokio::pin!(answer);
            // The connection has to be driven while the answer is read; its own end says nothing the answer does not.
            tokio::select! {
                answer = &mut answer => answer,
                _ = connection => answer.await,
            }
        };
        let (status, body) = match wait {
            Some(wait) => timeout(wait, exchange).await.map_err(|_| {
                let why = "it took too long".to_owned();
                if out.load(Ordering::Relaxed) {
                    CallError::NoAnswer(why)
                } else {
                    CallError::NotSent(why)
                }
            })?,
            None => exchange.await,
        }?;
        // The engine writes JSON as JavaScript does, which may hold half a surrogate pair.
        lucid_base::json::from_slice(&body).map_err(|_| {
            if status.is_success() {
                CallError::NoAnswer("its answer cannot be read".to_owned())
            } else {
                CallError::Refused(format!("status {}", status.as_u16()))
            }
        })
    }
}

fn no_data() -> CallError {
    CallError::NoAnswer("its answer cannot be read".to_owned())
}

fn encoded(body: &impl Serialize) -> Result<Bytes, CallError> {
    let body = serde_json::to_vec(body).map_err(|e| CallError::NotSent(e.to_string()))?;
    Ok(body.into())
}

/// What the main chat lets go of before it says which sessions are held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "one of two")]
pub enum Release {
    /// Nothing.
    Nothing,
    /// The named session, if it is the one it has open, by opening a new one.
    Main,
}

#[derive(Serialize)]
struct AskHeld<'a> {
    id: &'a str,
    release: bool,
}

/// The sessions that must stay where they are.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[non_exhaustive]
pub struct Held {
    /// The name of the agent that runs the session asked about.
    pub holder: Option<String>,
    /// What this app's main chat and agents hold.
    pub own: Vec<String>,
    /// What other LUCID windows hold.
    pub elsewhere: Vec<String>,
    /// Every session an agent ran.
    pub spokes: Vec<String>,
}

/// The data of an answer that says yes.
fn taken<T>(answer: Answer<T>) -> Result<Option<T>, CallError> {
    if answer.ok {
        Ok(answer.data)
    } else {
        let why = answer.error;
        Err(CallError::Refused(
            why.unwrap_or_else(|| "no reason given".to_owned()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(what: &'static str, rank: Rank) -> Record {
        Record {
            path: "/internal/share/audit",
            body: Bytes::new(),
            what: what.into(),
            reply: None,
            rank,
        }
    }

    #[test]
    fn a_spare_record_makes_room_before_any_other() {
        let mut kept = Kept::default();
        kept.waiting.push_back(record("kept", Rank::Held));
        kept.waiting.push_back(record("guest", Rank::Spare));
        for _ in 2..=KEPT_MAX {
            kept.waiting.push_back(record("other", Rank::Held));
        }
        kept.make_room();
        assert_eq!(kept.waiting.len(), KEPT_MAX);
        assert_eq!(kept.waiting[0].what, "kept");
        assert!(kept.waiting.iter().all(|record| record.rank == Rank::Held));
        // Full of others, a further spare one takes the place of none.
        kept.waiting.push_back(record("guest", Rank::Spare));
        kept.make_room();
        assert_eq!(kept.waiting[0].what, "kept");
        assert!(kept.waiting.iter().all(|record| record.rank == Rank::Held));
        assert_eq!(kept.dropped, 2);
    }
}
