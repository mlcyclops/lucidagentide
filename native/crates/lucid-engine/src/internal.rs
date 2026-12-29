// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What this program asks the TypeScript engine to do while both run (`docs/parity/internal-calls.md`; the other side is
//! `desktop/internal_routes.ts`).
//!
//! A call goes over the engine's socket file to the engine this program started, with a token that only the two of them
//! have. Like every request it is sent at most once: after [`CallError::NoAnswer`] nobody knows whether it was done.
//! A record (a block, a report's reach-out, a command event) that the engine did not get is kept, and sent once an
//! engine is up.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Bytes;
use hyper::header::{HeaderMap, HeaderValue, InvalidHeaderValue};
use hyper::{Request, client, header};
use hyper_util::rt::TokioIo;
use lucid_base::port_guard::HealthVerdict;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::time::timeout;

use crate::engine::{EngineState, Identity, NOT_IT};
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
#[derive(Clone)]
struct Record {
    path: &'static str,
    body: Bytes,
}

/// The records that wait for an engine.
#[derive(Default)]
struct Kept {
    /// The oldest first.
    waiting: VecDeque<Record>,
    /// Those that had to make room since the log said how many.
    dropped: usize,
    /// A task sends them: as long as it does, a new record goes behind those that wait.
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

#[derive(Deserialize)]
struct Busy {
    busy: Option<String>,
}

#[derive(Serialize)]
struct Nothing {}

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

    /// Restarts the agent program, so that it starts with what is stored now.
    ///
    /// # Errors
    /// See [`CallError`]; the same holds for the other calls.
    pub async fn restart_agent(&self) -> Result<(), CallError> {
        self.done("/internal/agent/restart", &Nothing {}).await
    }

    /// Has the engine read the stored keys again. New ones are set and ones that are gone are removed. Agents started
    /// after that get them.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn reload_credentials(&self) -> Result<(), CallError> {
        self.done("/internal/credentials/reload", &Nothing {}).await
    }

    /// Records a block where the Security panel shows it. `Ok` says that the engine has it, or that it is kept and goes
    /// once an engine is up. Dropping the future does not lose it, and the same holds for the other two records.
    ///
    /// # Errors
    /// The engine refused it or gave no answer; it is not sent again. Never [`CallError::NotSent`].
    pub async fn record_block(&self, block: &Block<'_>) -> Result<(), CallError> {
        self.record("/internal/security/block", block).await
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
        self.record("/internal/security/event", &body).await
    }

    /// Writes down what became of a drafted `/` command. `Ok` as for [`Self::record_block`].
    ///
    /// # Errors
    /// See [`Self::record_block`].
    pub async fn command_event(&self, event: CommandEvent<'_>) -> Result<(), CallError> {
        self.record("/internal/command/event", &event).await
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

    /// What would be cut off if the engine ended now (a chat turn, an import, a render), or `None`.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn busy(&self) -> Result<Option<String>, CallError> {
        let busy: Option<Busy> = self.data("/internal/busy", &Nothing {}, ANSWER_MAX).await?;
        Ok(busy.ok_or_else(no_data)?.busy)
    }

    /// Why the engine should not be ended now. One that is not up has nothing to lose, and one that is silent hangs. One
    /// that gives another answer than a yes or a no works, and may work on something.
    pub(crate) async fn why_not_end(&self) -> Option<String> {
        let asked = timeout(BUSY_WAIT, self.busy()).await.ok()?;
        if matches!(&*self.engine.borrow(), EngineState::Down(_)) {
            return None;
        }
        asked.unwrap_or_else(|e| Some(format!("nobody knows whether it is busy: {e}")))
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

    /// Sends a record now, or keeps it while no engine takes it.
    async fn record(&self, path: &'static str, body: &impl Serialize) -> Result<(), CallError> {
        let record = Record {
            path,
            body: encoded(body)?,
        };
        {
            let mut kept = self.kept();
            // Behind those that wait, so that their order holds.
            if kept.sending {
                kept.waiting.push_back(record);
                kept.make_room();
                return Ok(());
            }
        }
        let calls = self.clone();
        // A task of its own: a caller that stops waiting must not lose the record.
        let send = tokio::spawn(async move {
            match calls.send(&record).await {
                Err(CallError::NotSent(_)) => {
                    calls.keep(record);
                    Ok(())
                }
                sent => sent,
            }
        });
        send.await.map_err(|e| CallError::NoAnswer(e.to_string()))?
    }

    async fn send(&self, record: &Record) -> Result<(), CallError> {
        let body = record.body.clone();
        let answer = self.exchange(record.path, body, Some(ANSWER_WAIT), ANSWER_MAX);
        let _: Option<serde_json::Value> = taken(answer.await?)?;
        Ok(())
    }

    /// Puts a record that did not reach the engine where the task that sends them finds it, which it starts when none
    /// runs.
    fn keep(&self, record: Record) {
        let mut kept = self.kept();
        kept.waiting.push_back(record);
        kept.make_room();
        if !kept.sending {
            kept.sending = true;
            tokio::spawn(self.clone().send_kept());
        }
    }

    /// Sends the kept records, one after the other, while an engine is up, and ends when none is left.
    async fn send_kept(self) {
        let mut engine = self.engine.clone();
        // Fails when nobody looks after an engine any more: the program ends.
        while engine
            .wait_for(|s| matches!(s, EngineState::Up(_)))
            .await
            .is_ok()
        {
            let record = {
                let mut kept = self.kept();
                kept.say_dropped();
                let Some(record) = kept.waiting.pop_front() else {
                    kept.sending = false;
                    return;
                };
                kept.on_its_way = true;
                record
            };
            match self.send(&record).await {
                Err(CallError::NotSent(_)) => {
                    self.kept().put_back(record);
                    // Until the engine's state changes, or a moment when it stays up.
                    if let Ok(Err(_)) = timeout(SEND_AGAIN, engine.changed()).await {
                        return;
                    }
                }
                sent => {
                    self.kept().on_its_way = false;
                    // It may have arrived, or the engine does not take it.
                    if let Err(e) = sent {
                        let path = record.path;
                        log(format_args!(
                            "internal: a kept record for {path} is not sent again: {e}"
                        ));
                    }
                }
            }
        }
    }

    /// A connection to the engine this program started, and who has to answer there before it is asked.
    async fn connect(&self) -> Result<(Stream, Arc<Identity>), String> {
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
        Ok((stream, who))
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
        let (stream, who) = self.connect().await.map_err(not_sent)?;
        let handshake = client::conn::http1::handshake(TokioIo::new(stream)).await;
        let (mut sender, connection) = handshake.map_err(|e| not_sent(e.to_string()))?;
        let exchange = async {
            let answer = async {
                // As on every connection: nothing before the engine has proven itself.
                let proven = health::verdict(&mut sender, Full::default(), &who).await;
                if proven != Some(HealthVerdict::Ours) || sender.ready().await.is_err() {
                    return Err(not_sent(NOT_IT.to_owned()));
                }
                let failed = |e: hyper::Error| CallError::NoAnswer(e.to_string());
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
            Some(wait) => timeout(wait, exchange)
                .await
                .map_err(|_| CallError::NoAnswer("it took too long".to_owned()))?,
            None => exchange.await,
        }?;
        serde_json::from_slice(&body).map_err(|_| {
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
