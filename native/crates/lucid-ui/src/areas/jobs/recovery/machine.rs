// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure half of `desktop/renderer/recovery_supervisor.ts`: the recovery state machine, the
//! incident wire shapes with their fail-closed gates, the probe mapping, the issue-link guard and
//! the plain-language copy. Nothing here draws or calls the engine.

use serde_json::Value as Json;

/// `INCIDENT_REPO` in `desktop/incident_report.ts`.
pub const INCIDENT_REPO: &str = "mlcyclops/lucidagentide";
/// Milliseconds between probes.
pub const PROBE_INTERVAL_MS: i64 = 3_000;
/// Consecutive unreachable probes before the engine restart is asked for.
pub const UNREACHABLE_BEFORE_RESTART: u32 = 3;
/// Probes per run (about a minute at [`PROBE_INTERVAL_MS`]).
pub const MAX_PROBES: u32 = 20;
/// Reattach attempts per run.
pub const MAX_REATTACHES: u32 = 2;
/// Hard cap on steps per run.
pub const MAX_STEPS: u32 = 40;
/// Automatic runs allowed per [`RUN_WINDOW_MS`].
pub const MAX_RUNS_PER_WINDOW: usize = 3;
/// The window [`MAX_RUNS_PER_WINDOW`] counts over.
pub const RUN_WINDOW_MS: i64 = 5 * 60_000;

/// What an incident is about (`IncidentKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum IncidentKind {
    /// `unclean-shutdown`.
    UncleanShutdown,
    /// `leftover-processes`.
    LeftoverProcesses,
    /// `session-unrecoverable`.
    SessionUnrecoverable,
    /// `engine-unreachable`.
    EngineUnreachable,
    /// `agent-child-failed`.
    AgentChildFailed,
    /// `recovery-exhausted`.
    RecoveryExhausted,
}

impl IncidentKind {
    /// Reads the wire name; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "unclean-shutdown" => Self::UncleanShutdown,
            "leftover-processes" => Self::LeftoverProcesses,
            "session-unrecoverable" => Self::SessionUnrecoverable,
            "engine-unreachable" => Self::EngineUnreachable,
            "agent-child-failed" => Self::AgentChildFailed,
            "recovery-exhausted" => Self::RecoveryExhausted,
            _ => return None,
        })
    }
}

/// How an incident ended (`IncidentOutcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum IncidentOutcome {
    /// `recovered`.
    Recovered,
    /// `not-recovered`.
    NotRecovered,
    /// `pending`.
    Pending,
}

impl IncidentOutcome {
    /// Reads the wire name; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "recovered" => Self::Recovered,
            "not-recovered" => Self::NotRecovered,
            "pending" => Self::Pending,
            _ => return None,
        })
    }
}

/// One incident as the window sees it (`IncidentView`). Every string is shown as text only.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct IncidentView {
    /// Store id, shape checked by [`is_incident_id`].
    pub id: String,
    /// Kind.
    pub kind: IncidentKind,
    /// Outcome.
    pub outcome: IncidentOutcome,
    /// Epoch ms.
    pub created_at: f64,
    /// Issue title.
    pub issue_title: String,
    /// The summary-only issue body (the Submit dialog's preview).
    pub issue_body: String,
    /// The prefilled new-issue URL the engine built.
    pub issue_url: String,
    /// Where the redacted `.md` report is.
    pub report_path: String,
    /// Already offered once.
    pub seen: bool,
}

impl IncidentView {
    /// Fail-closed shape gate (`isIncidentView`): `None` unless every field has its type.
    pub fn from_json(v: &Json) -> Option<Self> {
        let s = |k: &str| v.get(k).and_then(Json::as_str).map(str::to_owned);
        let id = s("id").filter(|i| is_incident_id(i))?;
        Some(Self {
            id,
            kind: IncidentKind::parse(v.get("kind")?.as_str()?)?,
            outcome: IncidentOutcome::parse(v.get("outcome")?.as_str()?)?,
            created_at: v.get("createdAt")?.as_f64()?,
            issue_title: s("issueTitle")?,
            issue_body: s("issueBody")?,
            issue_url: s("issueUrl")?,
            report_path: s("reportPath")?,
            seen: v.get("seen")?.as_bool()?,
        })
    }
}

/// `incident_store.ts` ID shape: time digits plus 4 base36 chars, at most 40 long.
pub fn is_incident_id(v: &str) -> bool {
    let Some((head, tail)) = v.rsplit_once('-') else {
        return false;
    };
    v.len() <= 40
        && !head.is_empty()
        && head
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'T' || b == b'Z')
        && tail.len() == 4
        && tail
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// Keep only well-formed incidents; a malformed list is an empty one (`incidentList`).
pub fn incident_list(v: &Json) -> Vec<IncidentView> {
    v.as_array()
        .map(|a| a.iter().filter_map(IncidentView::from_json).collect())
        .unwrap_or_default()
}

/// Only a prefilled new issue on the upstream repository may be opened from a recovery notice
/// (`isIncidentIssueUrl`). Follows the WHATWG `URL` parse the TS relies on for the parts it
/// checks: outer C0/space trimmed, tab and newline dropped, `\` read as `/`, host lowercased,
/// default port 443 dropped, `.` and `..` path segments resolved.
pub fn is_incident_issue_url(url: &str) -> bool {
    let cleaned: String = url
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .map(|c| if c == '\\' { '/' } else { c })
        .collect();
    let Some((scheme, rest)) = cleaned.split_once(':') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let rest = rest.trim_start_matches('/');
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (userinfo, hostport) = authority.rsplit_once('@').unwrap_or(("", authority));
    if !userinfo.is_empty() && userinfo != ":" {
        return false;
    }
    let (host, port) = hostport.split_once(':').unwrap_or((hostport, ""));
    if !(port.is_empty() || port.trim_start_matches('0') == "443")
        || !host.eq_ignore_ascii_case("github.com")
    {
        return false;
    }
    let path = &tail[..tail.find(['?', '#']).unwrap_or(tail.len())];
    let mut segs: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    for (i, seg) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match *seg {
            "." | "%2e" | "%2E" => {
                if last {
                    segs.push("");
                }
            }
            ".." | ".%2e" | ".%2E" | "%2e." | "%2E." | "%2e%2e" | "%2E%2E" => {
                segs.pop();
                if last {
                    segs.push("");
                }
            }
            s => segs.push(s),
        }
    }
    format!("/{}", segs.join("/")) == format!("/{INCIDENT_REPO}/issues/new")
}

/// One sentence naming what happened, for the notice (`incidentHeadline`).
pub fn incident_headline(kind: IncidentKind, outcome: IncidentOutcome) -> &'static str {
    let failed = outcome == IncidentOutcome::NotRecovered;
    match kind {
        IncidentKind::UncleanShutdown => "LUCID did not close cleanly last time.",
        IncidentKind::LeftoverProcesses => "LUCID stopped processes left over from the last run.",
        IncidentKind::SessionUnrecoverable => "A previous chat session could not be restored.",
        IncidentKind::EngineUnreachable if failed => {
            "The engine stopped answering and could not be restarted."
        }
        IncidentKind::EngineUnreachable => "The engine stopped answering and was restarted.",
        IncidentKind::AgentChildFailed if failed => {
            "The agent process failed and could not be restarted."
        }
        IncidentKind::AgentChildFailed => "The agent process failed and was restarted.",
        IncidentKind::RecoveryExhausted => "Automatic recovery ran out of attempts.",
    }
}

/// What starts a run (`RecoveryTrigger`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Trigger {
    /// The chat stream said `reconnecting`.
    Reconnecting,
    /// The chat stream said `failed`.
    ConnectionFailed,
    /// A send did not start a turn: the engine was unreachable.
    SendUnreachable,
    /// A send was refused with "A chat turn is already running".
    SendAlreadyRunning,
}

/// One look at the engine (`EngineProbe`). `turn_running` is `None` when unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineProbe {
    /// Either read answered at all.
    pub engine_reachable: bool,
    /// The chat status, when it could be read.
    pub turn_running: Option<bool>,
    /// The master agent child is dead.
    pub master_dead: bool,
    /// The master agent child gave up.
    pub exhausted: bool,
}

/// How [`Run::start`] begins a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartOpts {
    /// A turn view is held open for output.
    pub waiting: bool,
    /// The once-per-page engine restart was used already.
    pub engine_restart_used: bool,
}

/// One probe read: `None` when the engine was not reached, else the envelope's `data`.
pub type ProbeRead<'a> = Option<&'a Json>;

/// Maps `/api/session-health` and `/api/chat/status` onto an [`EngineProbe`] (`probeFrom`).
pub fn probe_from(health: ProbeRead<'_>, status: ProbeRead<'_>) -> EngineProbe {
    let master = health.and_then(|h| h.get("master"));
    let flag = |k: &str| master.and_then(|m| m.get(k)) == Some(&Json::Bool(true));
    let turn_running = status.and_then(|d| match d {
        Json::Null => Some(false),
        d => d.get("running").and_then(Json::as_bool),
    });
    EngineProbe {
        engine_reachable: health.is_some() || status.is_some(),
        turn_running,
        master_dead: flag("dead"),
        exhausted: flag("exhausted"),
    }
}

/// Why a run gave up (`GiveUpReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GiveUpReason {
    /// Restart used already, or not possible here.
    EngineUnreachable,
    /// The restart was refused or failed.
    EngineNotRestarted,
    /// The agent recovery did not help.
    AgentNotRecovered,
    /// Reattach budget spent.
    TurnUnreachable,
    /// Resync failed.
    ResyncFailed,
    /// Probe or step budget spent.
    OutOfTime,
}

/// How a run ended well (`DoneHow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DoneHow {
    /// Following the running turn again.
    Reattached,
    /// Thread reloaded from the session.
    Resynced,
    /// Agent child restarted.
    AgentRecovered,
    /// Engine restarted; the window reloads.
    EngineRestarted,
    /// The engine answers again.
    EngineReady,
}

/// What the run asks for next (`RecoveryAction`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Probe after `delay_ms`.
    Probe {
        /// Milliseconds to wait first.
        delay_ms: i64,
    },
    /// Follow the running turn again.
    Reattach,
    /// `POST /api/recovery/recover`.
    RecoverAgent,
    /// Ask the shell to restart the engine.
    RestartEngine,
    /// Reload the thread from the session.
    Resync,
    /// Terminal: give up.
    GiveUp {
        /// Why.
        reason: GiveUpReason,
        /// Main's reason for a refused restart.
        detail: Option<String>,
    },
    /// Terminal: done.
    Done(DoneHow),
}

impl Action {
    /// Whether the run has ended.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::GiveUp { .. } | Self::Done(_))
    }
}

/// The result of the remedy the run last asked for (`RemedyResult`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Remedy {
    /// Reattach result.
    Reattach(bool),
    /// Agent recovery result.
    RecoverAgent(bool),
    /// Resync result.
    Resync(bool),
    /// Engine restart result with main's reason (`engine-healthy` keeps probing).
    RestartEngine {
        /// Restarted.
        ok: bool,
        /// Main's reason.
        reason: Option<String>,
    },
}

/// The run's counters (`RecoveryRun`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors RecoveryRun field for field"
)]
pub struct Run {
    /// What started it.
    pub trigger: Trigger,
    /// A turn view is held open for output.
    pub waiting: bool,
    /// Steps taken.
    pub steps: u32,
    /// Probes taken.
    pub probes: u32,
    /// Consecutive unreachable probes.
    pub unreachable_streak: u32,
    /// Reattaches tried.
    pub reattaches: u32,
    /// Agent recovery tried.
    pub agent_recover_tried: bool,
    /// Agent recovery worked.
    pub agent_recovered: bool,
    /// Engine restart used (this run or earlier in the page).
    pub engine_restart_tried: bool,
    /// The last action asked for.
    pub last: Action,
}

impl Run {
    fn step(mut self, action: Action) -> (Self, Action) {
        self.steps += 1;
        let action = if !action.is_terminal() && self.steps > MAX_STEPS {
            Action::GiveUp {
                reason: GiveUpReason::OutOfTime,
                detail: None,
            }
        } else {
            action
        };
        self.last = action.clone();
        (self, action)
    }

    /// Begins a run (`startRecovery`). `engine_restart_used` carries the once-per-page budget.
    pub fn start(trigger: Trigger, opts: StartOpts) -> (Self, Action) {
        Self {
            trigger,
            waiting: opts.waiting,
            steps: 0,
            probes: 0,
            unreachable_streak: 0,
            reattaches: 0,
            agent_recover_tried: false,
            agent_recovered: false,
            engine_restart_tried: opts.engine_restart_used,
            last: Action::Probe { delay_ms: 0 },
        }
        .step(Action::Probe { delay_ms: 0 })
    }

    fn recover_or_give_up(mut self) -> (Self, Action) {
        if self.agent_recover_tried {
            return self.step(give_up(GiveUpReason::AgentNotRecovered));
        }
        self.agent_recover_tried = true;
        self.step(Action::RecoverAgent)
    }

    /// Decides from one probe (`afterProbe`).
    pub fn after_probe(mut self, p: EngineProbe) -> (Self, Action) {
        if self.last.is_terminal() {
            let last = self.last.clone();
            return (self, last);
        }
        self.probes += 1;
        if !p.engine_reachable {
            self.unreachable_streak += 1;
            if self.unreachable_streak >= UNREACHABLE_BEFORE_RESTART {
                if !self.engine_restart_tried {
                    self.engine_restart_tried = true;
                    return self.step(Action::RestartEngine);
                }
                return self.step(give_up(GiveUpReason::EngineUnreachable));
            }
            if self.probes >= MAX_PROBES {
                return self.step(give_up(GiveUpReason::OutOfTime));
            }
            return self.step(Action::Probe {
                delay_ms: PROBE_INTERVAL_MS,
            });
        }
        self.unreachable_streak = 0;
        if p.master_dead || p.exhausted {
            return self.recover_or_give_up();
        }
        if p.turn_running == Some(true) {
            if self.reattaches < MAX_REATTACHES {
                self.reattaches += 1;
                return self.step(Action::Reattach);
            }
            return self.step(give_up(GiveUpReason::TurnUnreachable));
        }
        if self.waiting {
            return self.step(Action::Resync);
        }
        if self.trigger == Trigger::SendAlreadyRunning {
            return self.recover_or_give_up();
        }
        let how = if self.agent_recovered {
            DoneHow::AgentRecovered
        } else {
            DoneHow::EngineReady
        };
        self.step(Action::Done(how))
    }

    /// Decides from the result of the last remedy (`afterRemedy`).
    pub fn after_remedy(mut self, r: Remedy) -> (Self, Action) {
        if self.last.is_terminal() {
            let last = self.last.clone();
            return (self, last);
        }
        let again = Action::Probe {
            delay_ms: PROBE_INTERVAL_MS,
        };
        match r {
            Remedy::Reattach(true) => self.step(Action::Done(DoneHow::Reattached)),
            Remedy::Reattach(false) | Remedy::RecoverAgent(false) => self.step(again),
            Remedy::RecoverAgent(true) => {
                self.agent_recovered = true;
                if self.waiting {
                    self.step(Action::Resync)
                } else {
                    self.step(Action::Done(DoneHow::AgentRecovered))
                }
            }
            Remedy::RestartEngine { ok: true, .. } => {
                self.step(Action::Done(DoneHow::EngineRestarted))
            }
            Remedy::RestartEngine { reason, .. } if reason.as_deref() == Some("engine-healthy") => {
                self.unreachable_streak = 0;
                self.step(Action::Probe { delay_ms: 0 })
            }
            Remedy::RestartEngine { reason, .. } => self.step(Action::GiveUp {
                reason: GiveUpReason::EngineNotRestarted,
                detail: reason.filter(|r| !r.is_empty()),
            }),
            Remedy::Resync(true) => {
                let how = if self.agent_recovered {
                    DoneHow::AgentRecovered
                } else {
                    DoneHow::Resynced
                };
                self.step(Action::Done(how))
            }
            Remedy::Resync(false) => self.step(give_up(GiveUpReason::ResyncFailed)),
        }
    }
}

fn give_up(reason: GiveUpReason) -> Action {
    Action::GiveUp {
        reason,
        detail: None,
    }
}

/// Whether another automatic run may start at `now` given earlier start times (`mayStartRun`).
pub fn may_start_run(starts: &[i64], now: i64) -> bool {
    starts.iter().filter(|&&t| now - t < RUN_WINDOW_MS).count() < MAX_RUNS_PER_WINDOW
}

/// The progress line for an in-flight action (`progressText`).
pub fn progress_text(a: &Action) -> &'static str {
    match a {
        Action::Probe { .. } => "Checking the engine\u{2026}",
        Action::Reattach => "Reconnecting to the running turn\u{2026}",
        Action::RecoverAgent => "Restarting the agent process\u{2026}",
        Action::RestartEngine => "Restarting the engine\u{2026}",
        Action::Resync => "Reloading the conversation from the session\u{2026}",
        Action::GiveUp { .. } | Action::Done(_) => "",
    }
}

/// The success line (`doneText`).
pub fn done_text(how: DoneHow) -> &'static str {
    match how {
        DoneHow::Reattached => "Reconnected to the running turn.",
        DoneHow::Resynced => {
            "The turn is no longer running. The conversation was reloaded from the session."
        }
        DoneHow::AgentRecovered => "The agent process was restarted and your session was reloaded.",
        DoneHow::EngineRestarted => "The engine was restarted. Reloading the window.",
        DoneHow::EngineReady => "The engine is answering again.",
    }
}

/// The give-up line (`giveUpText`).
pub fn give_up_text(reason: GiveUpReason, detail: Option<&str>) -> &'static str {
    match reason {
        GiveUpReason::EngineUnreachable => {
            "The engine is not answering and could not be restarted automatically. Restart LUCID if this continues."
        }
        GiveUpReason::EngineNotRestarted if detail == Some("rate-limited") => {
            "The engine is not answering. It was already restarted less than a minute ago, so LUCID did not try again. Restart LUCID if this continues."
        }
        GiveUpReason::EngineNotRestarted => {
            "The engine is not answering and the restart did not succeed. Restart LUCID if this continues."
        }
        GiveUpReason::AgentNotRecovered => {
            "The agent process could not be restarted. Start a new session, or restart LUCID if this continues."
        }
        GiveUpReason::TurnUnreachable => {
            "The running turn could not be reconnected. Stop it, or wait and reconnect again."
        }
        GiveUpReason::ResyncFailed => {
            "The conversation could not be reloaded from the session. Open it again from the sessions list."
        }
        GiveUpReason::OutOfTime => {
            "The engine did not recover in time. Restart LUCID if this continues."
        }
    }
}
