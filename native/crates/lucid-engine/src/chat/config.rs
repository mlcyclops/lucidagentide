// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The models, modes and commands of the main chat, and what the user chose of them: `config()`, `setConfig()`,
//! `getModes()`, `setUiMode()`, `getCommands()`, `applyStartupModel()` and `syncModelEnv()` of
//! `desktop/acp_backend.ts`, with the catalog of `desktop/lean_start.ts`.
//!
//! omp starts only when someone needs it. Until it has given its lists, the windows get those of the last run, with
//! the time they are from. No turn goes by them.

use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::write_atomic;
use lucid_base::build_flavor::{
    OmpMode, PermissionMode, UiMode, normalize_ui_mode, ui_mode_posture,
};
use lucid_base::version::APP_VERSION;
use lucid_models::acp::{AcpClient, AcpError, RequestOpts};
use lucid_session::turn_life::{Chat, Opened};
use lucid_session::util::js_trim;
use lucid_settings::change::Object;
use serde_json::{Map, Value, json};

use super::host::Host;
use super::launch::{array, models_of};
use crate::log::log;

/// For omp to take a change.
const CHANGE: Duration = Duration::from_secs(30);
/// How long the list is waited for that a start of omp gives.
const FRESH: Duration = Duration::from_secs(10);
/// How long "Refresh models" waits for the new omp.
const REFRESH: Duration = Duration::from_secs(6);
/// How many models are remembered.
const SEEN_MAX: usize = 600;

/// What omp offers and what is chosen of it.
#[derive(Debug, Default)]
pub(super) struct Lists {
    /// The session they are of.
    pub(super) session: String,
    /// `configOptions`.
    pub(super) options: Value,
    modes: Value,
    /// omp's own mode.
    pub(super) mode: String,
    commands: Value,
    /// The model omp is asked to change to and has not said yet.
    pub(super) next: Option<String>,
    /// When omp gave the lists; none once it gave them in this run.
    as_of: Option<u64>,
    /// They are of this workspace and this version.
    known: bool,
    pub(super) chosen: Chosen,
    /// Why no prompt goes to omp: it is not in the mode the window shows.
    pub(super) not_in_mode: Option<&'static str>,
}

/// What the composer is set to, beside omp's own mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Chosen {
    #[default]
    Agent,
    Creator,
    /// Every tool asks first.
    Ask,
    /// Nothing asks.
    FullAuto,
}

impl Lists {
    fn option(&self, id: &str) -> Option<&str> {
        let option = array(&self.options).find(|option| option["id"] == id)?;
        option["currentValue"].as_str().or(option["value"].as_str())
    }

    /// The model of the session, empty when omp named none.
    pub(super) fn model(&self) -> String {
        self.option("model").unwrap_or_default().to_owned()
    }

    /// The options with the model that is being changed to.
    fn shown(&self) -> Value {
        let mut out: Vec<Value> = array(&self.options).cloned().collect();
        if let Some(next) = &self.next {
            for option in out.iter_mut().filter(|o| o["id"] == "model") {
                option["currentValue"] = json!(next);
            }
        }
        Value::Array(out)
    }

    /// Another engine had `session` open, or none when it is empty, and the composer showed `ui`. Full auto stands in the settings.
    pub(super) fn goes_on(&mut self, session: &str, ui: &str) {
        session.clone_into(&mut self.session);
        let plan = ui == "plan";
        let mode = if plan {
            OmpMode::Plan
        } else {
            OmpMode::Default
        };
        mode.as_str().clone_into(&mut self.mode);
        match ui {
            "ask" => self.chosen = Chosen::Ask,
            "creator" => self.chosen = Chosen::Creator,
            _ => {}
        }
    }

    /// What the composer shows (`uiMode`).
    pub(super) fn ui(&self) -> &'static str {
        if self.mode == OmpMode::Plan.as_str() {
            return "plan";
        }
        match self.chosen {
            Chosen::Agent => "agent",
            Chosen::Creator => "creator",
            Chosen::Ask => "ask",
            Chosen::FullAuto => "auto",
        }
    }

    fn mode_state(&self) -> Map<String, Value> {
        let permission = if self.chosen == Chosen::Ask {
            PermissionMode::Ask
        } else {
            PermissionMode::Auto
        };
        let mode = if self.mode.is_empty() {
            OmpMode::Default.as_str()
        } else {
            &self.mode
        };
        let mut out = Map::new();
        out.insert("available".into(), list(&self.modes));
        out.insert("current".into(), json!(mode));
        out.insert("ui".into(), json!(self.ui()));
        out.insert("permissionMode".into(), json!(permission.as_str()));
        out
    }
}

/// Why a change was not made.
pub(super) enum NotMade {
    /// The user reads this.
    Refused(String),
    /// omp refused it: why, and what holds now.
    NotTaken(String, Value),
    /// Something else is wrong, which the log says.
    Broken(String),
}

impl From<String> for NotMade {
    fn from(why: String) -> Self {
        Self::Broken(why)
    }
}

fn not_taken(e: &AcpError, now: Value) -> NotMade {
    let why = match e {
        AcpError::Agent(e) => e.message.clone(),
        e => e.to_string(),
    };
    NotMade::NotTaken(format!("The agent did not take the change: {why}"), now)
}

fn list(value: &Value) -> Value {
    Value::Array(array(value).cloned().collect())
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(now.unwrap_or_default().as_millis()).unwrap_or(u64::MAX)
}

fn is_true(values: &Object, name: &str) -> bool {
    values.get(name) == Some(&Value::Bool(true))
}

/// Whether the user ever accepted what full auto means: a time, so not 0.
fn accepted(values: &Object) -> bool {
    values
        .get("fleetAutoRiskAcceptedAt")
        .and_then(Value::as_f64)
        .is_some_and(|at| at != 0.0)
}

impl Host {
    pub(super) fn lists(&self) -> MutexGuard<'_, Lists> {
        self.lists.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What was known and chosen when LUCID ran last.
    pub(super) fn restore(&self) {
        let full_auto = match self.launcher.values() {
            Ok(values) => is_true(&values, "mainFullAuto") && self.launcher.full_auto_allowed(),
            Err(e) => {
                log(format_args!("chat: full auto stays off: {e}"));
                false
            }
        };
        let read = self.launcher.catalog().and_then(|f| std::fs::read(f).ok());
        let mut catalog: Value = read
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let folder = self.launcher.chosen_folder();
        let whole = ["configOptions", "modes", "commands"]
            .iter()
            .all(|name| catalog[*name].is_array());
        let mut lists = self.lists();
        if full_auto {
            lists.chosen = Chosen::FullAuto;
        }
        lists.as_of = Some(0);
        if catalog["v"] != 1 || !whole || array(&catalog["configOptions"]).next().is_none() {
            return;
        }
        lists.as_of = Some(catalog["at"].as_u64().unwrap_or(0));
        lists.options = catalog["configOptions"].take();
        // Of another folder or version only the models are of use.
        lists.known = catalog["version"] == APP_VERSION
            && folder.is_some_and(|f| catalog["workspace"].as_str().map(Path::new) == Some(&*f));
        if lists.known {
            lists.modes = catalog["modes"].take();
            lists.commands = catalog["commands"].take();
        }
    }

    /// Writes the lists down for the next run, and the model for the next start. In the background.
    fn keep(&self) {
        let host = self.clone();
        self.launcher.runtime().spawn_blocking(move || {
            let _one = host.keeping.lock().unwrap_or_else(PoisonError::into_inner);
            host.write_down();
        });
    }

    fn write_down(&self) {
        let (catalog, model, offered) = {
            let lists = self.lists();
            if !lists.known {
                return;
            }
            let catalog = json!({
                "v": 1, "at": now(), "version": APP_VERSION, "workspace": self.launcher.last().0,
                "configOptions": lists.shown(), "modes": list(&lists.modes), "commands": list(&lists.commands),
            });
            // Not omp's own one, which it is about to leave.
            let model = lists.next.is_none().then(|| lists.model());
            (
                catalog,
                model.unwrap_or_default(),
                models_of(&lists.options),
            )
        };
        if let Some(file) = self.launcher.catalog()
            && let Err(e) = write_atomic(&file, catalog.to_string().as_bytes())
        {
            log(format_args!("chat: the lists of omp are not kept: {e}"));
        }
        let kept = self.launcher.change(|values| {
            let model = model.trim();
            if !model.is_empty() && values.get("lastModel") != Some(&json!(model)) {
                values.insert("lastModel".into(), json!(model));
            }
            let mut seen: Vec<Value> = match values.get("modelsSeen") {
                Some(Value::Array(seen)) => seen.clone(),
                _ => Vec::new(),
            };
            let have: HashSet<&str> = seen.iter().filter_map(Value::as_str).collect();
            let fresh: Vec<Value> = offered
                .iter()
                .filter(|m| !have.contains(m.as_str()))
                .map(|m| json!(m))
                .collect();
            if !fresh.is_empty() {
                seen.extend(fresh);
                seen.drain(..seen.len().saturating_sub(SEEN_MAX));
                values.insert("modelsSeen".into(), Value::Array(seen));
            }
        });
        if let Err(e) = kept {
            log(format_args!("chat: the model is not remembered: {e}"));
        }
    }

    /// omp opened `session`: its lists, the model of a new one, the mode the window shows for one it had before.
    pub(super) fn opened(&self, client: &AcpClient, session: &str, reply: &Value, how: Opened) {
        // What was chosen for this session, when an omp had it before.
        let (shown, model, thinking) = {
            let mut lists = self.lists();
            let before = if lists.session == session || how == Opened::InPlace {
                (
                    lists.mode.clone(),
                    lists.next.take().unwrap_or_else(|| lists.model()),
                    lists.option("thinking").unwrap_or_default().to_owned(),
                )
            } else {
                Default::default()
            };
            session.clone_into(&mut lists.session);
            // None: the model is not known, and then a rule for models stops the turn.
            lists.options = reply["configOptions"].clone();
            if reply["modes"].is_object() {
                lists.modes = list(&reply["modes"]["availableModes"]);
            }
            let mode = reply["modes"]["currentModeId"].as_str();
            mode.unwrap_or(OmpMode::Default.as_str())
                .clone_into(&mut lists.mode);
            lists.as_of = None;
            lists.known = true;
            lists.next = None;
            lists.not_in_mode = None;
            before
        };
        if how == Opened::New || (how == Opened::InPlace && model.is_empty()) {
            self.start_model(client, session);
        }
        if how != Opened::New {
            self.set_again(client, session, &shown, &model, &thinking);
        }
        self.keep();
    }

    /// Another omp has the session now: the mode, model and thinking it had, as `wake()` sets them.
    fn set_again(
        &self,
        client: &AcpClient,
        session: &str,
        mode: &str,
        model: &str,
        thinking: &str,
    ) {
        if !mode.is_empty()
            && mode != self.lists().mode
            && let Err(e) = self.set_mode(client, session, mode)
        {
            log(format_args!("chat: the mode {mode} is not set again: {e}"));
            if mode == OmpMode::Plan.as_str() {
                self.lists().not_in_mode = Some(
                    "The agent did not go back to Plan mode, so your message was not sent. Choose the mode again.",
                );
            }
        }
        if !model.is_empty() && model != self.lists().model() {
            self.lists().next = Some(model.to_owned());
            self.change_model(client, session);
            let (now, due) = {
                let lists = self.lists();
                (lists.model(), lists.next.is_some())
            };
            if now != model && !due {
                let on = if now.is_empty() {
                    String::new()
                } else {
                    format!(" This chat goes on with {now}.")
                };
                self.not_set_again(format!("The model {model} could not be set again.{on}"));
            }
        }
        let now = self.lists().option("thinking").map(str::to_owned);
        if !thinking.is_empty()
            && now.is_some_and(|now| now != thinking)
            && let Err(e) = self.set_option(client, session, "thinking", thinking)
        {
            log(format_args!(
                "chat: the thinking {thinking} is not set again: {e}"
            ));
            let now = self.lists().option("thinking").map(str::to_owned);
            self.not_set_again(format!(
                "The thinking level {thinking} could not be set again. This chat goes on with {}.",
                now.unwrap_or_default()
            ));
        }
    }

    /// The model a new session starts on: the user's, then what the policy makes of it.
    fn start_model(&self, client: &AcpClient, session: &str) {
        let current = self.lists().model();
        match self.start_choice(&current) {
            Ok(model) if model != current => {
                self.lists().next = Some(model);
                self.change_model(client, session);
            }
            Ok(_) => {}
            Err(e) => log(format_args!("chat: the session keeps omp's model: {e}")),
        }
    }

    fn start_choice(&self, current: &str) -> Result<String, String> {
        let values = self.launcher.values()?;
        let options = self.lists().options.clone();
        let mut model = current.to_owned();
        if !self.launcher.locked(&values) {
            let last = values.get("lastModel").and_then(Value::as_str);
            let calls = self.launcher.calls();
            let asked = calls.chat_start_model(&options, last.unwrap_or_default());
            let chosen = self.launcher.runtime().block_on(asked);
            let chosen = chosen.map_err(|e| e.to_string())?;
            if !chosen.is_empty() {
                model = chosen;
            }
        }
        let rule = self.launcher.turn_rule(&models_of(&options), &model)?;
        Ok(rule.for_turn()?.unwrap_or(model))
    }

    /// Asks omp for the model that is due. It stays due when omp does not answer in time.
    pub(super) fn change_model(&self, client: &AcpClient, session: &str) {
        let Some(model) = self.lists().next.clone() else {
            return;
        };
        match self.set_option(client, session, "model", &model) {
            Ok(()) => {}
            Err(e @ AcpError::TimedOut { .. }) => log(format_args!("chat: {e}")),
            Err(e) => {
                log(format_args!("chat: the model was not changed: {e}"));
                self.lists().next = None;
            }
        }
    }

    /// Changes an option of the session. What omp answers for one that is no longer open says nothing about the open one.
    pub(super) fn set_option(
        &self,
        client: &AcpClient,
        session: &str,
        id: &str,
        value: &str,
    ) -> Result<(), AcpError> {
        let params = json!({ "sessionId": session, "configId": id, "value": value });
        let mut reply = client
            .request("session/set_config_option", Some(params), limit())
            .wait()?;
        let mut lists = self.lists();
        if lists.session == session {
            if reply["configOptions"].is_array() {
                lists.options = reply["configOptions"].take();
            }
            if id == "model" {
                lists.next = None;
            }
        }
        Ok(())
    }

    fn set_mode(&self, client: &AcpClient, session: &str, mode: &str) -> Result<(), AcpError> {
        let params = json!({ "sessionId": session, "modeId": mode });
        client
            .request("session/set_mode", Some(params), limit())
            .wait()?;
        let mut lists = self.lists();
        if lists.session == session {
            mode.clone_into(&mut lists.mode);
            lists.not_in_mode = None;
        }
        Ok(())
    }

    /// omp says that something of `session` is another now.
    pub(super) fn updated(&self, session: &str, update: &Value) {
        {
            let mut lists = self.lists();
            let open = lists.session == session;
            match update["sessionUpdate"].as_str() {
                // They come before the answer that names a new session too.
                Some("available_commands_update") => {
                    lists.commands = list(&update["availableCommands"]);
                }
                Some("config_option_update") if open && update["configOptions"].is_array() => {
                    lists.options = update["configOptions"].clone();
                }
                Some("current_mode_update") if open => {
                    if let Some(mode) = update["currentModeId"].as_str() {
                        mode.clone_into(&mut lists.mode);
                    }
                    return;
                }
                _ => return,
            }
        }
        self.keep();
    }

    /// `/api/config`: what is known, at once. `Fresh::Yes` waits for omp's own list.
    pub(super) fn config(&self, chat: &Chat, fresh: Fresh) -> Value {
        let known = || {
            let lists = self.lists();
            (lists.as_of.is_none(), lists.known)
        };
        if fresh == Fresh::Yes {
            let until = Instant::now() + FRESH;
            while known() == (false, true) && !chat.opening() && Instant::now() < until {
                thread::sleep(Duration::from_millis(200));
            }
            let (given, known) = known();
            if !given
                && (chat.opening() || !known)
                && let Err(e) = chat.in_session(|_, _| ())
            {
                log(format_args!("chat: omp gave no list of models: {e}"));
            }
        }
        let lists = self.lists();
        let mut out = json!({ "ok": true, "data": lists.shown() });
        if let Some(at) = lists.as_of {
            out["asOf"] = json!(at);
        }
        out
    }

    /// The next omp may offer something else.
    pub(super) fn forget_lists(&self) {
        let mut lists = self.lists();
        lists.as_of = Some(0);
        lists.known = false;
    }

    /// `/api/config/refresh`: a new omp, which reads the accounts again. The conversation goes on in it.
    pub(super) fn refresh(&self, chat: &Chat) -> Value {
        self.forget_lists();
        let (done, wait) = mpsc::channel();
        let chat = chat.clone();
        self.launcher.runtime().spawn_blocking(move || {
            let again = chat.recover();
            if let Err(e) = again.and_then(|()| chat.in_session(|_, _| ())) {
                log(format_args!(
                    "chat: the new omp gave no list of models: {e}"
                ));
            }
            let _ = done.send(());
        });
        // A slow omp does not hold the picker: the window asks again.
        let _ = wait.recv_timeout(REFRESH);
        self.lists().shown()
    }

    /// `/api/setConfig`.
    pub(super) fn choose(&self, chat: &Chat, id: &str, value: &str) -> Result<Value, NotMade> {
        let taken =
            chat.in_session(|client, session| self.set_option(client, session, id, value))?;
        self.keep();
        self.chat_changed();
        let now = list(&self.lists().options);
        match taken {
            Ok(()) => Ok(now),
            Err(e) => Err(not_taken(&e, now)),
        }
    }

    /// `GET /api/modes`.
    pub(super) fn modes(&self, chat: &Chat) -> Result<Value, NotMade> {
        if !self.lists().known {
            chat.in_session(|_, _| ())?;
        }
        self.mode_answer()
    }

    fn mode_answer(&self) -> Result<Value, NotMade> {
        let values = self.launcher.values()?;
        let mut out = self.lists().mode_state();
        let full_auto = json!({
            "allowed": self.launcher.full_auto_allowed(), "accepted": accepted(&values),
            "guests": values.get("guestFullAuto") != Some(&Value::Bool(false)),
        });
        out.insert("fullAuto".into(), full_auto);
        Ok(Value::Object(out))
    }

    /// `POST /api/modes`: omp's own mode.
    pub(super) fn omp_mode(&self, chat: &Chat, mode: &str) -> Result<Value, NotMade> {
        if let Err(e) = chat.in_session(|client, session| self.set_mode(client, session, mode))? {
            return Err(not_taken(&e, self.mode_answer()?));
        }
        let lists = self.lists();
        Ok(json!({ "available": list(&lists.modes), "current": lists.mode }))
    }

    /// `POST /api/uimode`: what the composer is set to.
    pub(super) fn ui_mode(&self, chat: &Chat, body: &Map<String, Value>) -> Result<Value, NotMade> {
        let asked = body.get("uiMode").unwrap_or(&Value::Null);
        let mode = normalize_ui_mode(asked, self.launcher.creator_build());
        // Agent without its questions, which the shared list of modes does not have.
        let full_auto = mode == UiMode::Agent
            && asked
                .as_str()
                .is_some_and(|m| js_trim(m).eq_ignore_ascii_case("auto"));
        let values = self.launcher.values()?;
        if full_auto {
            if !self.launcher.full_auto_allowed() {
                return Err(NotMade::Refused(
                    "your organization turned full auto off".into(),
                ));
            }
            if !accepted(&values) && body.get("acceptRisk") != Some(&Value::Bool(true)) {
                return Err(NotMade::Refused(
                    "full auto needs an explicit risk acceptance first".into(),
                ));
            }
        } else if is_true(&values, "mainFullAuto") {
            // Off is kept before omp answers, on after.
            self.launcher.change(|values| {
                values.insert("mainFullAuto".into(), json!(false));
            })?;
        }
        let to = ui_mode_posture(mode).omp_mode.as_str();
        {
            let mut lists = self.lists();
            // Full auto is off at once, and on only when omp took the mode.
            lists.chosen = match mode {
                _ if full_auto && lists.chosen == Chosen::FullAuto => Chosen::FullAuto,
                UiMode::Creator => Chosen::Creator,
                UiMode::Ask => Chosen::Ask,
                UiMode::Agent | UiMode::Plan => Chosen::Agent,
            };
        }
        // A goal there goes by it, also when omp does not take the mode.
        self.chat_changed();
        if let Err(e) = chat.in_session(|client, session| self.set_mode(client, session, to))? {
            return Err(not_taken(&e, self.mode_answer()?));
        }
        if full_auto {
            self.launcher.change(|values| {
                values.insert("mainFullAuto".into(), json!(true));
                if !accepted(values) {
                    values.insert("fleetAutoRiskAcceptedAt".into(), json!(now()));
                }
            })?;
            self.lists().chosen = Chosen::FullAuto;
            self.chat_changed();
        }
        self.mode_answer()
    }

    /// `/api/commands`.
    pub(super) fn commands(&self, chat: &Chat) -> Result<Value, NotMade> {
        if !self.lists().known {
            chat.in_session(|_, _| ())?;
        }
        let lists = self.lists();
        let shown = array(&lists.commands).map(|command| {
            let mut out = Map::new();
            for (name, value) in [
                ("name", &command["name"]),
                ("description", &command["description"]),
                ("hint", &command["input"]["hint"]),
            ] {
                if !value.is_null() {
                    out.insert(name.into(), value.clone());
                }
            }
            Value::Object(out)
        });
        Ok(Value::Array(shown.collect()))
    }
}

/// Whether omp's own list is wanted, not the last one known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fresh {
    Yes,
    No,
}

fn limit() -> RequestOpts {
    RequestOpts {
        timeout: Some(CHANGE),
        signal: None,
    }
}

impl fmt::Debug for NotMade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(why) | Self::NotTaken(why, _) | Self::Broken(why) => f.write_str(why),
        }
    }
}
