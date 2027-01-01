// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A controller lane of a remote pairing (`#remoteAsk` of `desktop/fleet_lanes.ts`, P-CTRL-REMOTE.1,
//! ADR-0531): its pairing's tier policy decides what omp asks. What the policy does not allow on its own
//! waits for a remote decision, which the caller verifies and hands to [`LaneManager::answer_ask`]. A line
//! that cannot be recorded refuses the call.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use lucid_policy::managed_config::RiskTier;
use lucid_session::agent_turn::{Meaning, Question, Request, Verdict, Words};
use serde_json::{Value, json};

use super::{Inner, Lane, LaneManager, head16, locked, shown_part};
use crate::lanes::holder::RemotePolicy;
use crate::lanes::remote_policy::{
    AskAction, AskClass, MAX_REMOTE_INPUT, OffTask, RemoteAsk, ask_digest, canonical, classify_ask,
};
use crate::lanes::view::{LaneEvent, LaneStatus, PendingApproval};

/// Without a host that records and verifies, nothing of a remote lane runs that asks.
pub(super) const NOT_CONNECTED: &str =
    "a remote agent's questions are decided by its pairing, which is not connected here";

/// What the policy made of one request, until its question is parked.
pub(super) struct Judged {
    class: AskClass,
    kind: String,
    title: String,
    /// Canonical JSON of what would run.
    input: String,
}

/// The ask of a lane that waits for a remote decision, and the question omp waits with.
pub(super) struct Parked {
    pub(super) question: String,
    pub(super) ask: RemoteAsk,
}

impl Parked {
    /// As the card of the lane shows it.
    pub(super) fn approval(&self) -> PendingApproval {
        PendingApproval {
            id: self.ask.id.clone(),
            summary: self.ask.title.clone(),
            kind: self.ask.kind.clone(),
        }
    }
}

/// The verdict on a request of the remote lane `lane`, and what is kept for its question when it has to wait.
pub(super) fn judge(
    inner: &Inner,
    lane: &Lane,
    policy: &RemotePolicy,
    request: &Request<'_>,
) -> (Verdict, Option<Judged>) {
    let judged = if request.worded.is_some() {
        worded(lane, request)
    } else {
        let said = request.description.or(request.agents_title);
        let said = said.or(request.kind).or(request.tool);
        let title = shown_part(said.unwrap_or("a privileged action"), 300);
        let arguments = request.arguments.unwrap_or(&Value::Null);
        // The request as it came: its `locations` name paths its arguments may not, and a kind it does not say
        // is not taken from the announcement.
        let call = request.call.unwrap_or(&Value::Null);
        let kind = call["kind"].as_str().unwrap_or("action");
        Judged {
            kind: head16(kind, 80).to_owned(),
            input: canonical(arguments),
            title,
            class: classify_ask(call, &lane.cwd),
        }
    };
    let refused = |reason: &str| Verdict::Refuse {
        reason: reason.to_owned(),
    };
    // A person sees the whole action or it does not run.
    if request.worded == Some(Words::Cut) {
        let reason = "too large to show for a remote decision";
        inner.blocked(lane, &judged, reason);
        return (refused(reason), None);
    }
    match judged.class.action {
        AskAction::Block => {
            inner.blocked(lane, &judged, &judged.class.reason);
            (refused(&judged.class.reason), None)
        }
        AskAction::Auto if !policy.off_task => match inner.allowed(lane, &judged) {
            Ok(()) => {
                let reason = judged.class.reason.clone();
                (Verdict::Allow { reason }, None)
            }
            Err(why) => (refused(&why), None),
        },
        AskAction::Auto | AskAction::Remote => (Verdict::Ask, Some(judged)),
    }
}

/// An approval omp tells in its own words. Neither a kind nor a path is safe to take from those (a file name can
/// hold a line break), so no tier covers it and a person decides, with the words and what is known of the arguments.
fn worded(lane: &Lane, request: &Request<'_>) -> Judged {
    let first = request.names.first().map(String::as_str);
    let tool = request.tool.or(first).unwrap_or("execute");
    let words = request.description.unwrap_or_default();
    let below = words
        .split_once('\n')
        .filter(|(head, _)| head.starts_with("Allow tool: "));
    let title = below.map_or(words, |(_, rest)| rest);
    let title = if title.is_empty() { tool } else { title };
    let kind = format!("tool:{tool}");
    let seen = json!({ "tool": tool, "details": words, "arguments": request.arguments });
    let class = classify_ask(&json!({ "kind": kind }), &lane.cwd);
    Judged {
        kind: head16(&kind, 80).to_owned(),
        input: canonical(&seen),
        title: shown_part(title, 300),
        class,
    }
}

impl Inner {
    fn verdict_line(
        &self,
        lane: &Lane,
        ruling: &str,
        tier: RiskTier,
        reason: &str,
    ) -> Result<(), String> {
        self.host.remote_verdict(&lane.id, ruling, tier, reason)
    }

    fn policy_line(&self, lane: &Lane, verdict: &'static str, judged: &Judged, reason: &str) {
        let told = LaneEvent::Policy {
            verdict,
            summary: judged.title.clone(),
            tier: judged.class.tier.as_str(),
            reason: reason.to_owned(),
        };
        self.emit(lane, &told);
    }

    /// Refused by the policy. It is told also when it cannot be recorded: nothing runs then.
    fn blocked(&self, lane: &Lane, judged: &Judged, reason: &str) {
        let _ = self.verdict_line(lane, "tier_blocked", judged.class.tier, reason);
        self.policy_line(lane, "blocked", judged, reason);
    }

    /// Records and tells a call the policy allows on its own.
    fn allowed(&self, lane: &Lane, judged: &Judged) -> Result<(), String> {
        let Judged { class, .. } = judged;
        self.verdict_line(lane, "tier_auto", class.tier, &class.reason)?;
        self.policy_line(lane, "allowed", judged, &class.reason);
        Ok(())
    }

    /// The question `id` of a remote lane is there: the off-task check for what the policy would allow, else it is
    /// parked for a remote decision.
    pub(super) fn remote_question(&self, lane: &Lane, id: &str) {
        let Some(judged) = locked(&lane.flags.judged).remove(id) else {
            self.answer_turn(lane, id, None);
            return;
        };
        if judged.class.action != AskAction::Auto {
            let reason = judged.class.reason.clone();
            self.park(lane, id, &judged, &reason);
            return;
        }
        // The check asks a model, so not on the thread that tells the turn's events.
        let (Some(inner), Some(told)) = Self::flags_of(lane) else {
            return;
        };
        let asked = id.to_owned();
        let started = thread::Builder::new()
            .name("off-task check".into())
            .spawn(move || inner.check_off_task(&told, &asked, &judged));
        if let Err(e) = started {
            // Unchecked, and not for a person either: it does not run.
            self.host.log(&format!("fleet: no off-task check: {e}"));
            self.answer_turn(lane, id, None);
        }
    }

    fn flags_of(lane: &Lane) -> (Option<Arc<Self>>, Option<Arc<Lane>>) {
        let told = lane.flags.told.get();
        let inner = told.and_then(|(inner, _)| inner.upgrade());
        (inner, told.and_then(|(_, lane)| lane.upgrade()))
    }

    fn check_off_task(&self, lane: &Lane, id: &str, judged: &Judged) {
        let (model, assignment) = {
            let state = lane.state();
            let assignment = state.last_prompt.clone().unwrap_or_default();
            (state.model.clone(), assignment)
        };
        let action = format!("{}\n{}", judged.title, judged.input);
        let verdict = self.host.off_task(&model, &assignment, &action);
        if verdict != OffTask::On {
            let reason = format!(
                "{}; the off-task check answered \"{}\"",
                judged.class.reason,
                verdict.as_str()
            );
            let tier = judged.class.tier;
            if self.verdict_line(lane, "off_task", tier, &reason).is_err() {
                self.answer_turn(lane, id, None);
                return;
            }
            self.park(lane, id, judged, &reason);
            return;
        }
        let once = lane.turns.waiting().into_iter().find(|q| q.id == id);
        let Some(once) = once.as_ref().and_then(once_of) else {
            return;
        };
        let answer = self.allowed(lane, judged).is_ok().then_some(once);
        self.answer_turn(lane, id, answer.as_deref());
    }

    /// Lets the question wait for a remote decision. A lane has one such ask: an older one is refused.
    fn park(&self, lane: &Lane, id: &str, judged: &Judged, reason: &str) {
        if !lane.turns.waiting().iter().any(|q| q.id == id) {
            return;
        }
        let tier = judged.class.tier;
        if judged.input.encode_utf16().count() > MAX_REMOTE_INPUT {
            let reason = format!("{reason}; too large to show for a remote decision");
            let _ = self.verdict_line(lane, "tier_blocked", tier, &reason);
            self.policy_line(
                lane,
                "blocked",
                judged,
                "too large to show for a remote decision",
            );
            self.answer_turn(lane, id, None);
            return;
        }
        if self.verdict_line(lane, "parked", tier, reason).is_err() {
            self.answer_turn(lane, id, None);
            return;
        }
        let wait = lane.state().remote.map_or(0.0, |policy| policy.approval_ms);
        let now = u64::try_from(self.host.now()).unwrap_or(0);
        let wait = Duration::try_from_secs_f64(wait / 1000.0).unwrap_or_default();
        let ask = RemoteAsk {
            id: uuid::Uuid::new_v4().simple().to_string(),
            digest: ask_digest(&judged.kind, &judged.title, &judged.input),
            kind: judged.kind.clone(),
            title: judged.title.clone(),
            input: judged.input.clone(),
            tier,
            reason: reason.to_owned(),
            opened_at: now,
            expires_at: now.saturating_add(u64::try_from(wait.as_millis()).unwrap_or(u64::MAX)),
        };
        let told = LaneEvent::Permission {
            id: ask.id.clone(),
            summary: ask.title.clone(),
            kind: ask.kind.clone(),
        };
        let parked = Parked {
            question: id.to_owned(),
            ask,
        };
        let older = lane.state().remote_ask.replace(parked);
        if let Some(older) = older {
            self.answer_turn(lane, &older.question, None);
        }
        self.set_status(lane, LaneStatus::NeedsApproval);
        self.emit(lane, &told);
    }

    /// The question `id` is gone: its ask waits no longer.
    pub(super) fn ask_gone(lane: &Lane, id: &str) {
        lane.state()
            .remote_ask
            .take_if(|parked| parked.question == id);
        locked(&lane.flags.judged).remove(id);
    }
}

/// The choice that allows this one call.
fn once_of(question: &Question) -> Option<String> {
    let pick = |meaning| question.choices.iter().find(|c| c.meaning == meaning);
    let choice = pick(Meaning::Once).or_else(|| pick(Meaning::Turn));
    choice.map(|c| c.id.clone())
}

impl LaneManager {
    /// The ask of a remote lane that waits for a decision.
    pub fn pending_ask(&self, lane_id: &str) -> Option<RemoteAsk> {
        let lane = self.inner.lane(lane_id)?;
        let waiting = lane.turns.waiting();
        let state = lane.state();
        let parked = state.remote_ask.as_ref()?;
        let open = waiting.iter().any(|q| q.id == parked.question);
        open.then(|| parked.ask.clone())
    }

    /// Answers the remote ask `ask_id`. False, and nothing changes, when that ask does not wait (any more), so a
    /// late or repeated decision never lands on another call.
    pub fn answer_ask(&self, lane_id: &str, ask_id: &str, allow: bool) -> bool {
        let Some(lane) = self.inner.lane(lane_id) else {
            return false;
        };
        let parked = lane.state().remote_ask.take_if(|p| p.ask.id == ask_id);
        let Some(parked) = parked else {
            return false;
        };
        let waiting = lane.turns.waiting();
        let Some(question) = waiting.iter().find(|q| q.id == parked.question) else {
            return false;
        };
        let once = if allow { once_of(question) } else { None };
        // An allow without a choice for one call is a refusal, and is not said to be taken.
        let refused_instead = allow && once.is_none();
        // False too when the ask ran out between the look above and here: nothing ran then.
        let sent = self
            .inner
            .answer_turn(&lane, &parked.question, once.as_deref());
        sent && !refused_instead
    }

    /// Whether the lane is supervised, and the policy of its remote pairing.
    pub fn lane_policy(&self, lane_id: &str) -> Option<(bool, Option<RemotePolicy>)> {
        let lane = self.inner.lane(lane_id)?;
        let state = lane.state();
        Some((state.supervised, state.remote))
    }

    /// The id omp's question has for the id a window answers: a remote lane shows its ask's.
    pub(super) fn question_of(lane: &Lane, id: &str) -> String {
        let state = lane.state();
        let parked = state.remote_ask.as_ref().filter(|p| p.ask.id == id);
        let remote = lane.flags.remote.load(Ordering::SeqCst);
        match parked.filter(|_| remote) {
            Some(parked) => parked.question.clone(),
            None => id.to_owned(),
        }
    }
}
