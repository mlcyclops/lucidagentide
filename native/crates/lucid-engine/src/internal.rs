// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What this program asks the TypeScript engine to do while both run (`docs/parity/internal-calls.md`; the other side is
//! `desktop/internal_routes.ts`).
//!
//! A call goes over the engine's socket file to the engine this program started, with a token that only the two of them
//! have. Like every request it is sent at most once: after [`CallError::NoAnswer`] nobody knows whether it was done.

use std::path::{Path, PathBuf};
use std::sync::Arc;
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
struct Recorded {
    id: String,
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

    /// Records a block where the Security panel shows it, and gives its id.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn record_block(&self, block: &Block<'_>) -> Result<String, CallError> {
        let recorded: Option<Recorded> = self
            .data("/internal/security/block", block, ANSWER_MAX)
            .await?;
        recorded.map(|r| r.id).ok_or_else(no_data)
    }

    /// Puts a report's reach-out to the network into the audit. `reason` says where to and how it went, in 1 to 300
    /// characters (UTF-16 units); anything else is refused.
    ///
    /// # Errors
    /// See [`CallError`].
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
        self.done("/internal/security/event", &body).await
    }

    /// Writes down what became of a drafted `/` command.
    ///
    /// # Errors
    /// See [`CallError`].
    pub async fn command_event(&self, event: CommandEvent<'_>) -> Result<(), CallError> {
        self.done("/internal/command/event", &event).await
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
        let answer: Answer<T> = self.ask(path, body, Some(ANSWER_WAIT), max).await?;
        if answer.ok {
            Ok(answer.data)
        } else {
            let why = answer.error;
            Err(CallError::Refused(
                why.unwrap_or_else(|| "no reason given".to_owned()),
            ))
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
        let not_sent = |e: String| CallError::NotSent(e);
        let body = serde_json::to_vec(body).map_err(|e| not_sent(e.to_string()))?;
        let request = Request::post(path)
            .header(header::HOST, format!("127.0.0.1:{}", self.public_port))
            .header(header::CONTENT_TYPE, "application/json")
            .header(HEADER, &*self.token)
            .body(Full::new(Bytes::from(body)))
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
