// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the agent of the main chat may do: `permitByMode()`, `askExec()`, `askEgress()`, `webRead()`, `approveCall()`
//! and `guestSpoke()` of `desktop/acp_backend.ts`.
//!
//! The rules are those of `lucid_session::agent_turn::Rules`, read from the user's files, the settings and the
//! organization's policy at every question. The agent asks the TypeScript engine about the calls omp does not ask about,
//! with a token of that engine; it hands them on among the events of the turn and gets the answer back.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use lucid_base::build_flavor::OmpMode;
use lucid_policy::egress_policy::{EgressChoice, load_egress, record_egress_at};
use lucid_policy::exec_policy::{
    DialType, ExecStore, LoopDial, clamp_exec, load_exec, update_exec,
};
use lucid_policy::gate_audit::gate_deny_reason;
use lucid_policy::managed_config::{
    DangerKind, ManagedConfig, RiskTier, danger_mode_allowed, managed_sandbox_folders_locked,
};
use lucid_policy::network_whitelist::{WhitelistContext, load_whitelist, within_call_budget};
use lucid_session::agent_turn::{
    CONFINED, Decided, Decision, Folder, GoalStop, NOBODY, Network, Policy, Rules, Site, Turns,
    WebRule, WebTarget,
};
use lucid_session::turn_life::Say;
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::task::AbortHandle;

use super::beside::{locked, text};
use super::config::Chosen;
use super::host::Host;
use super::launch::Launcher;
use crate::internal::{CallAnswer, GateDecision, GateKind, Goal};
use crate::log::log;

/// How often a call looks whether omp has the prompt of the turn.
const PROMPT_LOOK: Duration = Duration::from_millis(20);
/// What the agent reads when a call it was asked about may not run.
const NOT_ANSWERED: &str = "the turn ended before anybody answered";

/// The names of `Command::reach` (`RiskTier`).
const TIERS: [&str; 5] = ["T0", "T1", "T2", "T3", "T4"];

/// What the calls are decided with that omp does not ask about, and whose words the turn holds.
#[derive(Default)]
pub(super) struct Approvals {
    /// Somebody else than the user speaks in this turn, and full auto is not for them.
    guest: AtomicBool,
    /// The calls that wait, by the id the TypeScript engine gave them.
    waiting: std::sync::Mutex<HashMap<String, AbortHandle>>,
    /// Addresses a person allowed in this turn.
    opened: std::sync::Mutex<HashSet<String>>,
    /// One question about an address at a time.
    one: tokio::sync::Mutex<()>,
    /// The goal whose turn runs.
    goal: std::sync::Mutex<Option<Goal>>,
    /// The goal of the message sent last, with the window's id of it.
    sent: std::sync::Mutex<Option<(Option<String>, Goal)>>,
    /// The calls of a goal so far to each address that may have a number of them.
    spent: std::sync::Mutex<(String, HashMap<String, f64>)>,
}

impl Approvals {
    pub(super) fn turn_began(&self) {
        locked(&self.opened).clear();
        self.guest.store(false, Ordering::SeqCst);
        locked(&self.goal).take();
    }

    /// The message `request` is about to start a turn, in this goal or in none.
    pub(super) fn sends(&self, request: Option<&str>, goal: Option<Goal>) {
        *locked(&self.sent) = goal.map(|goal| (request.map(str::to_owned), goal));
    }

    /// The turn of the message `request` goes by the rules of its goal.
    pub(super) fn goes_by(&self, request: Option<&str>) {
        let sent = locked(&self.sent);
        let of = sent.as_ref().filter(|(id, _)| id.as_deref() == request);
        *locked(&self.goal) = of.map(|(_, goal)| goal.clone());
    }

    /// Whether the message sent last was in a goal and is not named by `request`, which is then not the goal's own word.
    pub(super) fn others_goal(&self, request: Option<&str>) -> bool {
        (locked(&self.sent).as_ref())
            .is_some_and(|(id, goal)| !goal.own || request.is_none() || id.as_deref() != request)
    }

    /// The goal that words from an edit link took full auto away from.
    pub(super) fn guest_goal(&self) -> Option<String> {
        let goal = locked(&self.goal).as_ref().map(|goal| goal.id.clone());
        goal.filter(|_| self.guest.load(Ordering::SeqCst))
    }
}

/// The user's file `name` in omp's folder of their home.
fn file(launcher: &Launcher, name: &str) -> PathBuf {
    launcher.home().join(".omp").join(name)
}

// The reads and writes of the user's rules, for the chat and for the lanes.

pub(super) fn commands(launcher: &Launcher) -> ExecStore {
    let managed = launcher.policy();
    let managed = managed.policy.config().and_then(ManagedConfig::exec_policy);
    clamp_exec(
        &load_exec(&file(launcher, "lucid-exec.json")),
        managed.as_ref(),
    )
}

pub(super) fn network(launcher: &Launcher) -> Network {
    let managed = launcher.policy();
    Network {
        managed: managed
            .policy
            .config()
            .and_then(ManagedConfig::egress_policy),
        whitelist: load_whitelist(&file(launcher, "lucid-whitelist.json")),
        hosts: load_egress(&file(launcher, "lucid-egress.json")),
    }
}

pub(super) fn keep_program(launcher: &Launcher, program: &str) -> io::Result<()> {
    update_exec(&file(launcher, "lucid-exec.json"), |store| {
        let mut store = store.clone();
        if !store.allow_programs.iter().any(|p| p == program) {
            store.allow_programs.push(program.to_owned());
        }
        store
    })
}

pub(super) fn keep_everything(launcher: &Launcher) -> io::Result<()> {
    update_exec(&file(launcher, "lucid-exec.json"), |store| ExecStore {
        danger_mode: true,
        ..store.clone()
    })
}

pub(super) fn keep_site(launcher: &Launcher, site: &Site, choice: EgressChoice) -> io::Result<()> {
    record_egress_at(
        &file(launcher, "lucid-egress.json"),
        &file(launcher, "lucid-whitelist.json"),
        &site.address,
        choice,
        site.remember,
    )
}

impl Policy for Host {
    fn confined(&self, session: &str) -> Option<BTreeSet<String>> {
        self.launcher.inside(session).unwrap_or_else(|e| {
            log(format_args!("chat: no public site is opened: {e}"));
            Some(BTreeSet::new())
        })
    }

    /// The window of a turn may be gone for a while; its questions wait for it as long as they wait for a person.
    fn person(&self, _: &str) -> bool {
        (locked(&self.approvals.goal).as_ref()).is_none_or(|goal| !goal.unattended)
    }

    fn set_aside(&self, tool: &str, command: Option<&str>) -> Option<String> {
        self.launcher.set_aside(tool, command)
    }

    /// A goal is never asked about everything: its dial decides.
    fn asks_all(&self, _: &str) -> bool {
        self.lists().chosen == Chosen::Ask && locked(&self.approvals.goal).is_none()
    }

    fn dial(&self, _: &str) -> Option<LoopDial> {
        let guest = self.approvals.guest.load(Ordering::SeqCst);
        let goal = locked(&self.approvals.goal);
        let goal = goal.as_ref()?;
        let dial = if guest { &goal.guest_dial } else { &goal.dial };
        let rows = DialType::ALL.into_iter();
        Some(
            rows.filter_map(|row| Some((row, RiskTier::parse(dial.get(row.as_str())?)?)))
                .collect(),
        )
    }

    fn goal_stopped(&self, stop: GoalStop) {
        self.audit(GateDecision {
            kind: GateKind::Goal,
            decision: "block",
            severity: stop.severity,
            tool: start(&stop.tool, 40),
            tier: Some(stop.tier.as_str()),
            reason: start(&stop.reason, 200),
            session_id: None,
            why: Some(stop.rule.as_str()),
        });
    }

    fn within_budget(&self, _: &str, host: &str, budget: f64) -> bool {
        let Some(goal) = locked(&self.approvals.goal).as_ref().map(|g| g.id.clone()) else {
            return false;
        };
        let mut spent = locked(&self.approvals.spent);
        if spent.0 != goal {
            *spent = (goal, HashMap::new());
        }
        let used = spent.1.entry(host.to_owned()).or_default();
        let within = within_call_budget(*used, Some(budget));
        if within {
            *used += 1.0;
        }
        within
    }

    fn context(&self, _: &str) -> WhitelistContext {
        WhitelistContext {
            project: Some(self.launcher.last().0.to_string_lossy().into_owned()),
            r#loop: Some(locked(&self.approvals.goal).is_some()),
        }
    }

    fn full_auto(&self, _: &str, kind: DangerKind) -> bool {
        let chosen = {
            let lists = self.lists();
            let goal = locked(&self.approvals.goal);
            goal.as_ref()
                .map_or(lists.chosen == Chosen::FullAuto, |goal| goal.full_auto)
                && lists.mode != OmpMode::Plan.as_str()
        };
        chosen
            && !self.approvals.guest.load(Ordering::SeqCst)
            && danger_mode_allowed(kind, self.launcher.policy().policy.config())
    }

    fn commands(&self) -> ExecStore {
        commands(&self.launcher)
    }

    fn network(&self) -> Network {
        network(&self.launcher)
    }

    fn keep_program(&self, program: &str) -> io::Result<()> {
        keep_program(&self.launcher, program)
    }

    fn keep_everything(&self) -> io::Result<()> {
        keep_everything(&self.launcher)
    }

    fn keep_site(&self, site: &Site, choice: EgressChoice) -> io::Result<()> {
        keep_site(&self.launcher, site, choice)
    }

    fn can_grant_folders(&self) -> Result<(), String> {
        self.launcher.gives_folders()?;
        if managed_sandbox_folders_locked(self.launcher.policy().policy.config()) {
            // Nobody is asked, so no decision of a person tells of it.
            self.audit(of_a_folder("block", "blocked (folders managed by policy)"));
            return Err("your organization manages which folders the sandbox can reach".to_owned());
        }
        Ok(())
    }

    /// The TypeScript engine keeps the list and changes the folder, when the agent's tool asks it to: with this answer
    /// and not without.
    fn grant_folder(&self, folder: &Folder) -> Result<(), String> {
        self.launcher.rights_changed();
        let mode = if folder.write { "rw" } else { "rx" };
        let calls = self.launcher.calls();
        let granted = calls.chat_folder_granted(&folder.path, mode, &folder.reason);
        tokio::task::block_in_place(|| self.launcher.runtime().block_on(granted))
            .map_err(|e| e.to_string())
    }

    fn record(&self, decision: &Decision) {
        if let Some(of) = audited(decision) {
            self.audit(of);
        }
    }
}

/// How a person's question ended, for the audit; None for what the rules decided without one.
fn how_it_ended(decision: &Decision) -> Option<String> {
    Some(match &decision.how {
        Decided::Person(choice) if !decision.allowed => gate_deny_reason(Some(choice), false),
        Decided::Person(choice) => choice.rsplit(':').next()?.to_owned(),
        Decided::NoAnswer => gate_deny_reason(None, true),
        Decided::Stopped | Decided::NoTurn | Decided::TakenBack => gate_deny_reason(None, false),
        Decided::NotSaved(why) => format!("not saved ({why})"),
        _ => return None,
    })
}

fn of_a_folder(decision: &'static str, reason: &str) -> GateDecision {
    GateDecision {
        kind: GateKind::Folder,
        decision,
        severity: "medium",
        tool: "sandbox_grant_dir".to_owned(),
        tier: None,
        reason: start(reason, 200),
        session_id: None,
        why: None,
    }
}

pub(super) fn audited(decision: &Decision) -> Option<GateDecision> {
    let question = decision.question.as_ref()?;
    let of = |kind, severity, tool: &str, tier, reason: String| GateDecision {
        kind,
        decision: if decision.allowed { "allow" } else { "block" },
        severity,
        tool: tool.to_owned(),
        tier,
        reason: start(&reason, 200),
        session_id: None,
        why: None,
    };
    if let Decided::Rule(why) = &decision.how {
        if decision.allowed || question.grant.is_some() {
            return None;
        }
        let asked = question.tool.as_deref().unwrap_or_default();
        let reaches_out = question.kind.as_deref() == Some("fetch") || asked == "browser";
        let (kind, tool) = match why {
            why if why == CONFINED => (GateKind::Egress, "egress-lockdown-cui"),
            why if !why.ends_with(NOBODY) => return None, // the goal's own record says it
            _ if reaches_out => (GateKind::Egress, "egress"),
            _ => (GateKind::Exec, asked),
        };
        return Some(of(kind, "high", tool, None, format!("{why} · {asked}")));
    }
    let how = how_it_ended(decision)?;
    if let Some(command) = &question.command {
        let severity = match decision.how {
            _ if command.always_ask => "critical",
            Decided::Person(_) | Decided::NotSaved(_) => "medium",
            _ => "high",
        };
        let tool = command.program.as_deref().unwrap_or("shell");
        let reason = format!("{how} · {}", command.reason);
        let tier = Some(TIERS[usize::from(command.reach.min(4))]);
        return Some(of(GateKind::Exec, severity, tool, tier, reason));
    }
    if let Some(folder) = &question.grant {
        let said = if decision.allowed { "allow" } else { "block" };
        let reason = format!("{how} · {} {}", folder.access(), folder.path);
        return Some(of_a_folder(said, &reason));
    }
    let site = question.site.as_ref()?;
    let tool = if site.local_file {
        "egress-local-file"
    } else {
        "egress"
    };
    let reason = format!("{how} · {}", site.address);
    Some(of(GateKind::Egress, "medium", tool, None, reason))
}

/// The start of `text`, of at most `max` UTF-16 units.
fn start(text: &str, max: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= max
        })
        .collect()
}

impl Host {
    /// The rules of the chat.
    pub(super) fn rules(&self) -> Rules<Self> {
        Rules(self.clone())
    }

    /// A guest's words are about to reach the agent. When the user turned full auto off for those, or the settings
    /// cannot be read, this turn asks as Agent does from here on.
    pub(super) fn a_guest_speaks(&self) {
        let values = self.launcher.values();
        if values.map_or(true, |v| {
            v.get("guestFullAuto") == Some(&Value::Bool(false))
        }) {
            self.approvals.guest.store(true, Ordering::SeqCst);
            self.chat_changed();
        }
    }

    fn audit(&self, mut decision: GateDecision) {
        let session = self.lists().session.clone();
        decision.session_id = (!session.is_empty()).then_some(session);
        let calls = self.launcher.calls().clone();
        self.launcher.runtime().spawn(async move {
            if let Err(e) = calls.record_decision(&decision).await {
                log(format_args!("chat: a decision is not in the audit: {e}"));
            }
        });
    }

    /// A call of the agent that omp does not ask about, in the turn of `session` that runs.
    pub(super) fn decide(&self, session: &str, say: Say, event: Value) {
        let id = text(&event, "id").to_owned();
        let (host, session) = (self.clone(), session.to_owned());
        let key = id.clone();
        let mut waiting = locked(&self.approvals.waiting);
        let task = self.launcher.runtime().spawn(async move {
            // What still works from the turn before may ask while omp does not have the new prompt yet.
            while say.in_omp().is_none() && say.runs() {
                tokio::time::sleep(PROMPT_LOOK).await;
            }
            let (allow, reason) = match &say.in_omp() {
                None => (false, NOT_ANSWERED.to_owned()),
                Some(turns) if event["targets"].is_array() => {
                    match host.web_read(&session, turns, &event).await {
                        Ok(()) => (true, String::new()),
                        Err(why) => (false, why),
                    }
                }
                Some(turns) => host.approve_call(&session, turns, &event).await,
            };
            let any_site = allow && event["targets"].is_array() && host.rules().any_site(&session);
            locked(&host.approvals.waiting).remove(&id);
            let answer = CallAnswer {
                id: &id,
                allow,
                reason: &reason,
                any_site,
            };
            if let Err(e) = host.launcher.calls().chat_answer(&answer).await {
                log(format_args!("chat: the agent did not hear an answer: {e}"));
            }
        });
        waiting.insert(key, task.abort_handle());
    }

    /// The agent gave the call `id` up.
    pub(super) fn given_up(&self, turns: Option<Turns>, id: &str) {
        let task = locked(&self.approvals.waiting).remove(id);
        if let Some(task) = task {
            task.abort();
            if let Some(turns) = turns {
                turns.take_back(id);
            }
        }
    }

    async fn approve_call(&self, session: &str, turns: &Turns, event: &Value) -> (bool, String) {
        let tool = text(event, "tool");
        let (done, answer) = oneshot::channel();
        turns.decide(
            session,
            text(event, "id"),
            event["agent"].as_str(),
            (tool, &event["input"]),
            |allow| {
                let _ = done.send(allow);
            },
        );
        if answer.await == Ok(true) {
            return (true, String::new());
        }
        let why = "call was not allowed. Go on without it, or ask the user";
        (false, format!("this {tool} {why}"))
    }

    /// All the addresses of `event`, or why one of them may not be opened (`WebReads` of
    /// `desktop/web_read_policy.ts`).
    async fn web_read(&self, session: &str, turns: &Turns, event: &Value) -> Result<(), String> {
        let rules = self.rules();
        if let Some(why) = rules.dialed(session, DialType::WebFetch, text(event, "tool")) {
            return Err(why);
        }
        for target in super::launch::array(&event["targets"]) {
            let url = text(target, "url");
            let target = WebTarget {
                url,
                direct: target["direct"] == true,
            };
            if self.to_ask(&rules, session, target)?.is_none() {
                continue;
            }
            let _one = self.approvals.one.lock().await;
            // "Always allow this site" answered those behind it.
            let Some(site) = self.to_ask(&rules, session, target)? else {
                continue;
            };
            let (done, answer) = oneshot::channel();
            let id = text(event, "id");
            turns.ask_site(session, id, text(event, "tool"), site, |allow| {
                let _ = done.send(allow);
            });
            if answer.await != Ok(true) {
                let url = start(url, 200);
                return Err(format!(
                    "opening {url} was not allowed. Go on without it, or ask the user"
                ));
            }
            locked(&self.approvals.opened).insert(url.to_owned());
        }
        Ok(())
    }

    fn to_ask(
        &self,
        rules: &Rules<Self>,
        session: &str,
        target: WebTarget<'_>,
    ) -> Result<Option<Site>, String> {
        match rules.web_read(session, target) {
            WebRule::Allow => Ok(None),
            WebRule::Ask(_) if locked(&self.approvals.opened).contains(target.url) => Ok(None),
            WebRule::Ask(site) => Ok(Some(site)),
            WebRule::Refuse(why) => {
                self.audit(GateDecision {
                    kind: GateKind::Egress,
                    decision: "block",
                    severity: "high",
                    tool: "web-read".to_owned(),
                    tier: None,
                    reason: start(&format!("{}: {why}", target.url), 200),
                    session_id: None,
                    why: None,
                });
                Err(why)
            }
        }
    }
}
