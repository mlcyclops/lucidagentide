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
use std::collections::VecDeque;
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

const HEADER: &str = "x-lucid-internal";
/// Longer than [`BUSY_WAIT`], so that one that takes no connection counts as silent there.
const CONNECT_WAIT: Duration = Duration::from_secs(10);
/// For everything but a clone, which takes as long as the network does.
const ANSWER_WAIT: Duration = Duration::from_secs(30);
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

/// The way to the engine's internal calls.
#[derive(Clone)]
pub struct InternalCalls {
    engine: watch::Receiver<EngineState>,
    public_port: u16,
    token: Arc<str>,
    /// One for all copies.
    kept: Arc<Mutex<Kept>>,
}

/// A record as it goes out.
struct Record {
    path: &'static str,
    body: Bytes,
    /// What the log calls it.
    what: Cow<'static, str>,
    /// The caller, when it waits to hear what became of this one. Dropping it says that the record waits.
    reply: Option<oneshot::Sender<Result<(), CallError>>>,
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
            self.waiting.pop_front();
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
struct Session {
    session_id: Option<String>,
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

    /// Restarts the agent program, so that it starts with what is stored now.
    ///
    /// # Errors
    /// See [`CallError`]; the same holds for the other calls.
    pub async fn restart_agent(&self) -> Result<(), CallError> {
        self.done("/internal/agent/restart", &Nothing {}).await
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

    /// The session of the main chat, if it has one.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn current_session(&self) -> Result<Option<String>, CallError> {
        let session: Option<Session> = self
            .data("/internal/session", &Nothing {}, ANSWER_MAX)
            .await?;
        Ok(session.ok_or_else(no_data)?.session_id)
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

    /// Records that the scan refused an attached file, in the audit of the security panel. `reason` is 1 to 300
    /// characters (UTF-16 units). `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn record_attachment_block(&self, reason: &str) -> Result<(), CallError> {
        #[derive(Serialize)]
        struct Refused<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            tool: &'static str,
            reason: &'a str,
        }
        let body = Refused {
            kind: "scanner_block",
            tool: "attachment",
            reason,
        };
        let what = "a blocked attachment".into();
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
