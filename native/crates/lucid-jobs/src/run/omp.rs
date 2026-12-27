// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent and the checker of a loop on the engine's own parts: an omp from
//! [`lucid_models::omp_start`], turns from [`lucid_session::agent_turn`], short answers from
//! [`lucid_models::short_answers`].
//!
//! A loop does no more than a chat may: every request of omp goes to the [`Judge`] the engine
//! gives, the one of the chat. What the judge would ask a person is refused, since a loop has
//! nobody to ask.

use std::fmt;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError};
use std::time::Duration;

use lucid_models::acp::RequestOpts;
use lucid_models::omp_start::{Omp, Ready};
use lucid_models::short_answers::{End, Question, ShortAnswers};
use lucid_session::agent_turn::{Judge, Limits, Prompt, TurnEvent, Turns};
use serde_json::{Value, json};

use super::goal::{Agent, Watch};

/// How a run's omp is opened.
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct Open {
    /// The start, with the budget of the run as its cap
    /// ([`Launch::max_cost_cents`](lucid_models::omp_start::Launch::max_cost_cents)).
    pub ready: Ready,
    /// The judge of the chat.
    pub judge: Box<dyn Judge>,
    /// The clocks of a turn.
    pub limits: Limits,
    /// The watch of the goal's command.
    pub watch: Option<Watch>,
    /// The folder of the session, by absolute path.
    pub workspace: String,
    /// The model the session runs on; empty: not known.
    pub model: String,
    /// The MCP servers of the session, as `session/new` takes them.
    pub mcp_servers: Vec<Value>,
    /// Where omp's stderr goes.
    pub log: Option<PathBuf>,
    /// How long omp may take to answer `initialize` and `session/new`.
    pub start: Duration,
}

impl fmt::Debug for Open {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Open")
            .field("ready", &self.ready)
            .finish_non_exhaustive()
    }
}

/// The agent of one run. Its omp ends when this is dropped.
pub struct OmpAgent {
    omp: Omp,
    turns: Arc<Turns>,
    session: String,
    model: String,
    workspace: String,
}

impl fmt::Debug for OmpAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OmpAgent")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl OmpAgent {
    /// Start omp and open its session.
    ///
    /// # Errors
    /// Why there is no session; omp is ended again.
    pub fn open(open: Open) -> Result<Self, String> {
        let turns = Arc::new(Turns::new(open.judge, open.limits));
        let session = Arc::new(OnceLock::<String>::new());
        let mut handlers = turns.handlers();
        if let Some(watch) = open.watch {
            let (seen, turn) = (Arc::clone(&session), handlers.on_notify);
            handlers.on_notify = Box::new(move |method, params| {
                // Only the agent's own session: a sub-agent's run of the command is not the agent's.
                if method == "session/update"
                    && seen.get().map(String::as_str) == params["sessionId"].as_str()
                {
                    watch
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .update(&params["update"]);
                }
                turn(method, params);
            });
        }
        let omp = open.ready.connect(handlers, open.log);
        omp.client().start();
        let call = |method: &str, params: Value| {
            let opts = RequestOpts {
                timeout: Some(open.start),
                signal: None,
            };
            omp.client()
                .request(method, Some(params), opts)
                .wait()
                .map_err(|e| {
                    omp.client().stop();
                    e.to_string()
                })
        };
        let abilities = json!({ "protocolVersion": 1, "clientCapabilities": { "elicitation": { "form": {} } } });
        call("initialize", abilities)?;
        let made = call(
            "session/new",
            json!({ "cwd": open.workspace, "mcpServers": open.mcp_servers }),
        )?;
        let Some(id) = made["sessionId"].as_str().filter(|id| !id.is_empty()) else {
            omp.client().stop();
            return Err("omp opened no session".into());
        };
        let _ = session.set(id.to_owned());
        Ok(Self {
            omp,
            turns,
            session: id.to_owned(),
            model: open.model,
            workspace: open.workspace,
        })
    }

    /// The process id of omp while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.omp.client().pid()
    }
}

impl Agent for OmpAgent {
    fn turn(&mut self, text: &str, hear: &mut dyn FnMut(&TurnEvent)) -> Option<String> {
        let prompt = Prompt {
            session: self.session.clone(),
            blocks: vec![json!({ "type": "text", "text": text })],
            model: self.model.clone(),
            workspace: self.workspace.clone(),
        };
        let turns = &self.turns;
        let end = turns.run(&self.omp, prompt, |event| {
            if let TurnEvent::Question(question) = event {
                turns.answer(&question.id, None);
            }
            hear(event);
            ControlFlow::Continue(())
        });
        match end {
            Err(running) => Some(running.to_string()),
            Ok(_) if self.omp.client().is_dead() => Some("omp ended".into()),
            Ok(_) => None,
        }
    }

    fn stopper(&self) -> Box<dyn Fn() + Send + Sync> {
        let turns = Arc::clone(&self.turns);
        Box::new(move || {
            turns.stop();
        })
    }
}

impl Drop for OmpAgent {
    fn drop(&mut self) {
        self.omp.client().stop();
    }
}

/// Ask the checker through the short answers: text in, text out, no tool. Empty unless the model
/// finished its answer.
pub fn check(
    answers: &ShortAnswers,
    model: Option<&str>,
    system: &str,
    user: &str,
    idle: Duration,
) -> String {
    let question = Question {
        system: system.to_owned(),
        user: user.to_owned(),
        model: model.map(str::to_owned),
        idle: Some(idle),
        ..Question::default()
    };
    let answer = answers.ask(&question, |_| {});
    if answer.end == End::Done {
        answer.text
    } else {
        String::new()
    }
}
