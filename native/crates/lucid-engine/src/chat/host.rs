// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a turn of the main chat needs of the app around it: `prompt()` of `desktop/acp_backend.ts` without the turn.
//!
//! The rule for the model is kept here, before every prompt. The persona, the profile and the logs of turns are still
//! the TypeScript engine's, so it is asked for them. A turn runs without them when it does not answer, as it does there
//! when one of them cannot be read.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_cli::refusal::refusal_in;
use lucid_models::acp::AcpClient;
use lucid_models::omp_start::Ready;
use lucid_session::turn_life::{App, Ask, Ended, Opened, Prepared, Recovery, Say, Standing};
use serde_json::{Map, Value};

use super::approve::Approvals;
use super::beside::Beside;
use super::config::{Chosen, Lists};
use super::launch::{Launcher, models_of};
use super::link::Link;
use super::secrets::Intake;
use crate::internal::{CallError, ChatAsk, CreatorMode, EndedTurn, Ran};
use crate::log::log;

/// The app around the main chat. A clone is the same one.
#[derive(Clone)]
pub struct Host {
    pub(crate) launcher: Arc<Launcher>,
    pub(super) lists: Arc<Mutex<Lists>>,
    /// Held while they are written down.
    pub(super) keeping: Arc<Mutex<()>>,
    pub(super) beside: Arc<Beside>,
    pub(super) approvals: Arc<Approvals>,
    pub(super) link: Arc<Link>,
    /// What the agent asks the user to type.
    pub(super) secrets: Arc<Intake>,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host")
            .field("launcher", &self.launcher)
            .finish_non_exhaustive()
    }
}

impl Host {
    /// Nothing runs yet.
    pub fn new(launcher: Launcher) -> Self {
        Self {
            launcher: Arc::new(launcher),
            lists: Arc::default(),
            keeping: Arc::default(),
            beside: Arc::default(),
            approvals: Arc::default(),
            link: Arc::default(),
            secrets: Arc::default(),
        }
    }

    /// What the message in `body` is to the agent and to the window. Blocks.
    pub(super) fn ask(&self, body: &Map<String, Value>) -> Result<ChatAsk, CallError> {
        let model = self.lists().model();
        let asked = self.launcher.calls().chat_ask(&model, body);
        self.launcher.runtime().block_on(asked)
    }

    /// The model for this turn (`enforceModelPolicy`). No prompt goes to a model that is not permitted.
    fn permitted_model(&self, client: &AcpClient, session: &str) -> Result<String, String> {
        self.change_model(client, session);
        let (now, offered) = {
            let lists = self.lists();
            if lists.next.is_some() {
                return Err("The agent has not switched to your model yet, so your message was not sent. Send it again in a moment.".into());
            }
            (lists.model(), models_of(&lists.options))
        };
        let rule = self.launcher.turn_rule(&offered, &now)?;
        let Some(wanted) = rule.for_turn()?.filter(|wanted| *wanted != now) else {
            return Ok(now);
        };
        if let Err(e) = self.set_option(client, session, "model", &wanted) {
            log(format_args!("chat: the model was not changed: {e}"));
        }
        // What omp says it is on, not what it was asked for.
        let now = self.lists().model();
        let rule = self.launcher.turn_rule(&offered, &now)?;
        if rule.for_turn()?.is_some_and(|wanted| wanted != now) {
            return Err(rule.not_switched().to_owned());
        }
        Ok(now)
    }
}

impl App for Host {
    fn launch(&self) -> Result<Ready, String> {
        self.launcher.launch()
    }

    fn folder(&self) -> PathBuf {
        self.launcher.last().0
    }

    fn mcp_servers(&self) -> Value {
        self.launcher.last().1
    }

    fn session_opened(&self, client: &AcpClient, session: &str, reply: &Value, how: Opened) {
        self.launcher.started();
        self.opened(client, session, reply, how);
    }

    fn session_update(&self, session: &str, update: &Value) {
        self.updated(session, update);
    }

    fn prepare(&self, client: &AcpClient, session: &str, ask: &Ask) -> Result<Prepared, String> {
        self.approvals.goes_by(ask.request_id.as_deref());
        let creator = {
            let lists = self.lists();
            if let Some(why) = lists.not_in_mode {
                return Err(why.into());
            }
            if lists.chosen == Chosen::Creator {
                CreatorMode::On
            } else {
                CreatorMode::Off
            }
        };
        let model = self.permitted_model(client, session)?;
        let calls = self.launcher.calls();
        let asked = calls.chat_preamble(session, creator);
        let preamble = self.launcher.runtime().block_on(asked);
        Ok(Prepared {
            preamble: preamble.unwrap_or_else(|e| {
                log(format_args!(
                    "chat: a turn without persona and profile: {e}"
                ));
                String::new()
            }),
            model,
        })
    }

    fn guest_spoke(&self) {
        self.a_guest_speaks();
    }

    fn began(&self, session: &str, say: Say) {
        self.secrets.turn(say.clone());
        self.turn_began(session, say);
    }

    fn beside(&self, call: &Value) -> Vec<Value> {
        self.beside_call(call)
    }

    fn progress(&self, at: &Standing<'_>) -> Option<Value> {
        self.how_far(at)
    }

    fn tool_ended(&self, name: &str, took: Duration) {
        self.tool_took(name, took);
    }

    fn file_written(&self, path: &str) {
        let (calls, path) = (self.launcher.calls().clone(), path.to_owned());
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.chat_wrote(&path).await {
                log(format_args!(
                    "chat: a file it wrote counts as nobody's: {e}"
                ));
            }
        });
    }

    fn wrote(&self, session: Option<&str>, line: &str, say: &Say) {
        self.stderr_line(session, line, say);
    }

    fn refusal(&self, error: &str) -> Option<String> {
        refusal_in(error)
    }

    fn provider_refusal(&self, session: &str, since: u64) -> Option<(i64, String)> {
        self.refused_by_provider(session, since)
    }

    fn is_usage_limit(&self, error: &str) -> bool {
        let asked = self.launcher.calls().is_usage_limit(error);
        self.launcher.runtime().block_on(asked).unwrap_or(false)
    }

    fn recovered(&self, recovery: &Recovery) {
        self.came_back(recovery);
    }

    fn changed(&self) {
        self.chat_changed();
    }

    fn ended(&self, ended: &Ended<'_>) {
        let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = ms(now.unwrap_or_default());
        let turn = EndedTurn {
            session: ended.session.unwrap_or_default().to_owned(),
            asked: ended.ask.text.clone(),
            answer: ended.answer.to_owned(),
            model: ended.model.to_owned(),
            ran: ended.last.map(|last| Ran {
                started_at: now.saturating_sub(ms(last.took)),
                took_ms: ms(last.took),
                first_ms: last.first_output.map(ms),
                ok: last.ok,
                tokens_in: last.usage.as_ref().and_then(|u| u.used.as_f64()),
                cost_usd: last.usage.as_ref().and_then(|u| u.cost.as_f64()),
            }),
        };
        let took = ended.last.filter(|last| last.ok).map(|last| last.took);
        self.turn_ended(&turn.model, &turn.session, took);
        let calls = self.launcher.calls().clone();
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.chat_ended(&turn).await {
                log(format_args!("chat: a turn is not in the logs: {e}"));
            }
        });
    }
}
