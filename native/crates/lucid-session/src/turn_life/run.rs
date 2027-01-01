// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! One turn from its prompt to its end, on its own thread, and the watch over it.

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::Duration;

use lucid_base::health_watch::{
    HEALTH_PROBE_NOTE, HealthAction, HealthInput, RESUME_MAX_PER_RUN, RecoverMark, ResumeInput,
    ResumeNoteInput, build_resume_note, health_verdict, on_probe, on_recover, resume_verdict,
};
use lucid_models::acp::AcpError;
use serde_json::{Value, json};

use super::open_turn::{Cut, Head, OpenTurn, calls_so_far};
use super::turns_log::Said;
use super::{
    Ask, ChatEvent, Ended, Gone, Inner, Live, MASTER, Note, Say, Trouble, Turn, epoch_ms, event,
    left_to_user, live, locked, notes, recovering, unavailable,
};
use crate::agent_turn::{Prompt, TurnEnd, TurnEvent};
use crate::session_steps::{begin_step_turn, end_step_turn, note_step_event};
use crate::turn_recovery::TurnEnd as LiveEnd;
use crate::util::{slice_utf16, tail_utf16};

const REASON_SHOWN: usize = 200;
/// UTF-16 units of the answer in the note that takes a turn up again.
const PROGRESS: usize = 300;

/// One prompt in omp, as the turn's thread sees it.
#[derive(Default)]
struct Round {
    /// Held back once LUCID interrupts: the last of them is about that, not about the turn.
    held: Vec<TurnEvent>,
    /// omp ended without output. Whether that is the end is known later.
    nothing: bool,
    /// What failed was not said in the window yet.
    unsaid: bool,
}

/// An omp with a session in it.
struct Opened {
    omp: Live,
    session: String,
    /// The chat's session could not be opened again; this is a new one.
    lost: bool,
}

/// How a turn came to its end.
#[derive(Default)]
struct Outcome {
    last: Option<TurnEnd>,
    error: Option<String>,
    /// The turn may not run: said in full, and no other model is offered.
    refused: bool,
    /// The last part in omp had no output.
    nothing: bool,
    unsaid: bool,
}

/// For the user, when omp no longer has the session.
const LOST: &str =
    "The previous chat session could not be loaded, so this message starts a new one.";

impl Inner {
    /// An event of omp for the windows.
    fn hand_on(&self, turn: &Turn, mut event: TurnEvent) {
        if let TurnEvent::Called(call) = &event {
            for more in self.app.beside(call) {
                turn.tell(ChatEvent::App(more));
            }
            return;
        }
        let (mut ended, mut wrote) = (None, None);
        {
            let mut pulse = locked(&self.pulse);
            let now = self.now();
            pulse.alive(now);
            if let TurnEvent::Tool {
                id: Some(id),
                code: Some(code),
                ..
            } = &event
                && !code.path.is_empty()
            {
                pulse.writes.insert(id.clone(), code.path.clone());
            }
            if let TurnEvent::ToolEnded {
                id,
                name,
                ok,
                elapsed,
                ..
            } = &mut event
            {
                pulse.steps_done += 1;
                wrote = pulse.writes.remove(id).filter(|_| *ok);
                if let Some(own) = pulse.names.get(id) {
                    name.clone_from(own);
                }
                ended = Some((name.clone(), *elapsed));
            }
            // On disk first: what a window shows survives this process.
            if let TurnEvent::Token(text) = &event {
                pulse.disk.text(text);
            }
        }
        if self.files.steps
            && let Some(step) = event::step(&event)
        {
            let session = locked(&turn.live).session_id.clone();
            note_step_event(session.as_deref(), &step);
        }
        turn.tell(ChatEvent::Turn(event));
        if let Some(path) = wrote {
            self.app.file_written(&path);
        }
        if let Some((name, took)) = ended.filter(|(_, took)| !took.is_zero()) {
            self.app.tool_ended(&name, took);
            self.tick(turn);
        }
    }

    fn observe(&self, turn: &Turn, omp: &Live, round: &mut Round, event: &TurnEvent) {
        match event {
            TurnEvent::Done { .. } => {}
            TurnEvent::NoResponse { .. } => round.nothing = true,
            TurnEvent::Slow { pending, .. } => self.look(turn, omp, pending),
            _ if locked(&self.mark).is_set() => round.held.push(event.clone()),
            _ => self.hand_on(turn, event.clone()),
        }
    }

    /// The turn is silent: tell the windows, ask the agent, or start omp again.
    fn look(&self, turn: &Turn, omp: &Live, pending: &[String]) {
        let now = self.now();
        let (silent, verdict, tell, gives_up) = {
            let mut pulse = locked(&self.pulse);
            let compacting = pulse.compaction.active();
            let silent = (now - pulse.active_at).max(0.0);
            let due = (silent / (self.clocks.slow.as_secs_f64() * 1000.0)).floor();
            let tell = !compacting && due > pulse.told;
            if tell {
                pulse.told = due;
            }
            let input = HealthInput {
                busy: true,
                // An omp that died ended the turn already.
                dead: false,
                last_activity_at: pulse.active_at,
                now,
                open_calls: f64::from(u32::try_from(pending.len()).unwrap_or(u32::MAX)),
                compacting,
                episode: pulse.episode,
            };
            let verdict = health_verdict(&input, &self.clocks.health);
            if matches!(verdict.action, HealthAction::Probe | HealthAction::Recover) {
                pulse.acted = Some((verdict.action, now));
                pulse.acted_why.clone_from(&verdict.reason);
            }
            let limits = &self.clocks.health;
            let gives_up = verdict.action == HealthAction::Quiet
                && pulse.episode.recovers >= limits.max_recovers
                && pending.is_empty()
                && !compacting
                && silent >= limits.recover_ms
                && pulse.gave_up != Some(pulse.episode.started_at);
            if gives_up {
                pulse.gave_up = Some(pulse.episode.started_at);
            }
            match verdict.action {
                HealthAction::Probe => pulse.episode = on_probe(&pulse.episode, now),
                HealthAction::Recover => pulse.episode = on_recover(&pulse.episode, now),
                HealthAction::Ok | HealthAction::Quiet => {}
            }
            (silent, verdict, tell, gives_up)
        };
        if gives_up {
            self.report(Trouble::GaveUp, Err(&verdict.reason));
        }
        if tell {
            let slow = TurnEvent::Slow {
                waited: Duration::try_from_secs_f64(silent / 1000.0).unwrap_or_default(),
                pending: pending.to_vec(),
            };
            turn.tell(ChatEvent::Turn(slow));
        }
        match verdict.action {
            HealthAction::Probe => {
                turn.tell(ChatEvent::Health {
                    action: "probe",
                    reason: verdict.reason,
                    needs_user: false,
                });
                // Full: eight notes of the person wait, and one of them does the same.
                let _ = self.notes.add(MASTER, HEALTH_PROBE_NOTE);
            }
            HealthAction::Recover => {
                self.interrupt(turn, omp, &verdict.reason);
            }
            HealthAction::Ok | HealthAction::Quiet => {}
        }
    }

    /// End omp under a running turn, so that the turn goes on in a new one. False: Stop came.
    pub(super) fn interrupt(&self, turn: &Turn, omp: &Live, reason: &str) -> bool {
        {
            let mut mark = locked(&self.mark);
            if turn.stopped() {
                return false;
            }
            let pulse = locked(&self.pulse);
            mark.set(RecoverMark {
                reason: reason.to_owned(),
                at: epoch_ms(),
                silent_ms: (self.now() - pulse.active_at).max(0.0),
                // Known once omp is gone.
                pending: Vec::new(),
            });
        }
        turn.tell(recovering(reason));
        // Its end is confirmed again before another starts.
        omp.client().stop();
        true
    }

    /// The whole life of a turn, on its own thread.
    pub(super) fn run(self: &Arc<Self>, turn: &Arc<Turn>, ask: &Ask) {
        let mut guard = Ending {
            chat: self,
            turn,
            done: false,
        };
        let mut model = String::new();
        let mut notes = Vec::new();
        let outcome = self.rounds(turn, ask, &mut model, &mut notes);
        self.end(turn, ask, &model, notes, &outcome);
        guard.done = true;
    }

    /// omp with the chat's session, unless Stop came.
    fn ready(self: &Arc<Self>, turn: &Turn) -> Result<Option<Opened>, String> {
        let _work = locked(&self.work);
        let mut again = true;
        loop {
            if turn.stopped() {
                return Ok(None);
            }
            let omp = self.omp()?;
            match self.session(&omp) {
                Ok(session) => {
                    let gone = &mut locked(&self.state).gone;
                    let lost = gone.take_if(|g| *g == Gone::Lost).is_some();
                    return Ok(Some(Opened { omp, session, lost }));
                }
                // It died before it had the prompt.
                Err(_) if again && omp.client().is_dead() => again = false,
                Err(error) => return Err(error),
            }
        }
    }

    /// omp gets these notes now, so whoever wrote them speaks in this turn.
    pub(super) fn spoken(&self, notes: &[Note]) {
        if notes.iter().any(|note| note.guest) {
            self.app.guest_spoke();
            let turn = locked(&self.state).turn.clone();
            if let Some(omp) = turn.and_then(|turn| locked(&turn.in_omp).clone()) {
                omp.turns.guest_spoke();
            }
        }
    }

    /// The model, the notes that go along, and the blocks of the prompt. From here on the turn is on
    /// disk.
    fn first_prompt(
        &self,
        turn: &Turn,
        omp: &Live,
        session: &str,
        ask: &Ask,
    ) -> Result<(String, Vec<Note>, Vec<Value>), String> {
        let prepared = self.app.prepare(omp.client(), session, ask)?;
        let cut = {
            let mut state = locked(&self.state);
            state.cut.take_if(|cut| cut.session != session);
            state.cut.clone()
        };
        let restarted = self.restarted(omp.number, session);
        let notes = self.notes.carry(MASTER);
        if ask.guest {
            self.app.guest_spoke();
        }
        self.spoken(&notes);
        let mut before: Vec<_> = cut.iter().map(Cut::note).collect();
        before.extend(notes.iter().map(|note| note.text.clone()));
        let mut carried = notes::carried(&before);
        if !carried.is_empty() {
            carried.push_str("\n\n");
        }
        if let Some(line) = &restarted {
            carried.insert_str(0, &format!("{line}\n\n"));
            let shown = line.trim_start_matches("[LUCID] ");
            turn.tell(ChatEvent::App(json!({ "type": "note", "text": shown })));
        }
        if self.left_behind() {
            turn.tell(ChatEvent::App(
                json!({ "type": "note", "text": live::LEFT }),
            ));
        }
        let text = format!("{}{carried}{}", prepared.preamble, ask.text);
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        blocks.extend(ask.blocks.iter().cloned());
        {
            let live = locked(&turn.live);
            let head = Head {
                turn: live.turn_id.clone(),
                request_id: live.request_id.clone(),
                session: session.to_owned(),
                prompt: live.prompt.clone(),
                model: prepared.model.clone(),
                started_at: live.started_at,
                before: cut,
            };
            let mut pulse = locked(&self.pulse);
            pulse.began = self.now();
            pulse.made.clear();
            pulse.names.clear();
            pulse.steps_done = 0;
            pulse.model.clone_from(&prepared.model);
            pulse.disk = OpenTurn::begin(&self.files.open_turn, &head);
        }
        if self.files.steps {
            begin_step_turn(Some(session));
        }
        Ok((prepared.model, notes, blocks))
    }

    /// What the user has to know before the agent answers.
    fn tell_news(&self, turn: &Turn, lost: Option<&str>) {
        let news = locked(&self.state).news.take();
        for text in lost.into_iter().chain(news) {
            turn.tell(left_to_user(text));
        }
    }

    fn rounds(
        self: &Arc<Self>,
        turn: &Arc<Turn>,
        ask: &Ask,
        model: &mut String,
        notes: &mut Vec<Note>,
    ) -> Outcome {
        let failed = |error: String| Outcome {
            error: Some(error),
            ..Outcome::default()
        };
        let Opened {
            mut omp,
            session,
            lost,
        } = match self.ready(turn) {
            Ok(Some(ready)) => ready,
            Ok(None) => return Outcome::default(),
            Err(error) => return failed(error),
        };
        self.tell_news(turn, lost.then_some(LOST));
        locked(&turn.live).session_id = Some(session.clone());
        self.app.began(&session, Say(Arc::downgrade(self)));
        self.app.changed();
        let mut blocks = match self.first_prompt(turn, &omp, &session, ask) {
            Ok((prepared, carried, blocks)) => {
                *model = prepared;
                *notes = carried;
                blocks
            }
            Err(error) => return Outcome::default().refused(error),
        };
        self.keep_ticking(turn, self.clocks.progress);
        let mut resumes = 0.0;
        loop {
            let prompt = Prompt {
                session: session.clone(),
                blocks: std::mem::take(&mut blocks),
                model: model.clone(),
                workspace: self.app.folder().to_string_lossy().into_owned(),
            };
            let Some((round, end)) = self.round(turn, &omp, prompt) else {
                if resumes == 0.0 {
                    // Stop came before the prompt went out: its notes wait for the next one.
                    self.notes.put_back(MASTER, std::mem::take(notes));
                }
                return Outcome::default();
            };
            let mark = locked(&self.mark).take();
            let error = end.error.as_ref().map(ToString::to_string);
            let cut_short = error.is_some() || end.stop_reason.as_deref() == Some("cancelled");
            let outcome = Outcome {
                last: Some(end),
                error,
                nothing: round.nothing,
                unsaid: round.unsaid,
                refused: false,
            };
            let Some(mark) = mark.filter(|_| cut_short) else {
                return outcome;
            };
            let ready = self.ready(turn);
            let same = matches!(&ready, Ok(Some(next)) if !next.lost);
            let verdict = resume_verdict(&ResumeInput {
                recovered: true,
                session_alive: same,
                resumes_so_far: resumes,
                max: None,
            });
            match ready {
                Ok(Some(next)) if verdict.resume => {
                    // The rule may have changed, and the new omp may be on another model.
                    match self.app.prepare(next.omp.client(), &session, ask) {
                        Ok(prepared) => {
                            locked(&self.pulse).model.clone_from(&prepared.model);
                            *model = prepared.model;
                        }
                        Err(error) => return outcome.refused(error),
                    }
                    omp = next.omp;
                }
                // Stop came meanwhile.
                Ok(None) => return outcome,
                _ => {
                    turn.tell(left_to_user(&verdict.reason));
                    return outcome;
                }
            }
            turn.tell(recovering(&verdict.reason));
            resumes += 1.0;
            let so_far = locked(&turn.live).text.clone();
            let made = locked(&self.pulse).made.clone();
            let open = made.iter().filter(|call| call.ok.is_none());
            let note = build_resume_note(&ResumeNoteInput {
                request: ask.text.clone(),
                progress: tail_utf16(&so_far, PROGRESS).to_owned(),
                pending: open.map(|call| call.line.clone()).collect(),
                stalled_ms: mark.silent_ms,
                attempt: resumes,
                max: RESUME_MAX_PER_RUN,
            });
            let line = self.restarted(omp.number, &session);
            let line = line.map(|line| format!("{line}\n\n")).unwrap_or_default();
            let note = format!("{line}{note}{}", calls_so_far(&made));
            blocks = vec![json!({ "type": "text", "text": note })];
        }
    }

    /// One prompt in omp. None: Stop came before it.
    fn round(&self, turn: &Turn, omp: &Live, prompt: Prompt) -> Option<(Round, TurnEnd)> {
        {
            let mut pulse = locked(&self.pulse);
            pulse.forget();
            pulse.of = Some((omp.number, prompt.session.clone()));
            pulse.disk.omp(omp.client().pid(), omp.started_at);
            pulse.alive(self.now());
        }
        *locked(&turn.in_omp) = Some(omp.clone());
        // Stop sets its flag first and then looks for `in_omp`, so one of both sees the other.
        if turn.stopped() {
            *locked(&turn.in_omp) = None;
            return None;
        }
        let prompted = self.prompting(omp.number, &prompt.session);
        let before = locked(&turn.live).text.clone();
        let mut round = Round::default();
        let mut apart = !before.is_empty() && !before.ends_with('\n');
        let end = omp.turns.run(&omp.omp, prompt, |event| {
            // What a new omp says is a new paragraph.
            if apart && matches!(event, TurnEvent::Token(_)) {
                apart = false;
                self.hand_on(turn, TurnEvent::Token("\n\n".into()));
            }
            self.observe(turn, omp, &mut round, event);
            ControlFlow::Continue(())
        });
        *locked(&turn.in_omp) = None;
        let end = end.unwrap_or_else(|_| unreachable!("one thread runs the turns of this omp"));
        if end.error.is_some() && end.first_output.is_none() && !locked(&self.mark).is_set() {
            // The prompt may not have got there, so the next one says it again.
            locked(&self.state).prompted = prompted;
        }
        if end.error.is_some() && !round.nothing && !round.held.is_empty() {
            // Says that omp is gone. LUCID ended it, so that is news only when the turn ends here.
            round.held.pop();
            round.unsaid = true;
        }
        for event in std::mem::take(&mut round.held) {
            self.hand_on(turn, event);
        }
        // The answer without what is only said in the window.
        let apart = if end.text.is_empty() || before.is_empty() || before.ends_with('\n') {
            ""
        } else {
            "\n\n"
        };
        locked(&turn.live).text = format!("{before}{apart}{}", end.text);
        Some((round, end))
    }

    fn end(&self, turn: &Turn, ask: &Ask, model: &str, notes: Vec<Note>, outcome: &Outcome) {
        let error = outcome.error.as_deref();
        let (id, session, answer, started_at) = {
            let live = locked(&turn.live);
            (
                live.turn_id.clone(),
                live.session_id.clone(),
                live.text.clone(),
                live.started_at,
            )
        };
        let ran = outcome.last.is_some();
        let some = !answer.is_empty() || (ran && !outcome.nothing);
        let not_started = error.and_then(|e| self.app.refusal(e));
        let provider = session.as_deref().filter(|_| some && ran);
        let provider = provider.and_then(|s| self.app.provider_refusal(s, started_at));
        let limit = error.is_some_and(|e| !outcome.refused && self.app.is_usage_limit(e));
        let limited = (limit && some)
            || provider
                .as_ref()
                .is_some_and(|(_, said)| self.app.is_usage_limit(said));
        if let Some(why) = not_started {
            turn.tell(ChatEvent::App(json!({ "type": "error", "message": why })));
        } else if let (true, Some(error)) = (outcome.refused, error) {
            let blocked = TurnEvent::Token(format!("\n[blocked: {error}]"));
            turn.tell(ChatEvent::Turn(blocked));
        } else if !some {
            let last = outcome.last.as_ref();
            let stop_reason = last.and_then(|end| end.stop_reason.clone());
            let nothing = ChatEvent::Nothing {
                model: model.to_owned(),
                stop_reason: stop_reason
                    .or_else(|| (!ran && turn.stopped()).then(|| "cancelled".to_owned())),
                reason: error.map(|e| slice_utf16(e, REASON_SHOWN).to_owned()),
                usage_limit: limit,
            };
            turn.tell(nothing);
        } else if let Some(error) = error
            // The turn in omp has said it where it had output and nobody interrupted.
            && (outcome.nothing || outcome.unsaid)
        {
            turn.tell(unavailable(error));
        }
        if ran && !some && error.is_some() {
            self.notes.put_back(MASTER, notes);
        }

        let died = matches!(
            outcome.last.as_ref().and_then(|end| end.error.as_ref()),
            Some(AcpError::Dead(_))
        );
        {
            let mut state = locked(&self.state);
            let mut pulse = locked(&self.pulse);
            if ran {
                let calls = std::mem::take(&mut pulse.made);
                // An older cut has calls to tell of, this turn has none.
                if died && (some || state.cut.is_none()) {
                    let session = session.as_deref().unwrap_or_default();
                    let text = &ask.shown.as_ref().unwrap_or(&ask.text);
                    state.cut = Some(Cut::new(session, text, &answer, calls));
                } else if !died {
                    state.cut = None;
                }
            }
            self.used();
            pulse.forget();
            if state.cut.is_none() {
                pulse.disk.over();
            }
            pulse.disk = OpenTurn::default();
        }
        if let (true, Some(session)) = (self.files.steps, &session) {
            end_step_turn(Some(session));
        }
        {
            let mut live = locked(&turn.live);
            live.text.clone_from(&answer);
            live.finish(Some(LiveEnd {
                model: Some(model.to_owned()).filter(|m| !m.is_empty()),
                usage_limit: limited.then_some(true),
                provider_status: provider.map(|(status, _)| status),
            }));
        }
        locked(&self.log).record(Said {
            turn: &id,
            session: session.as_deref().unwrap_or_default(),
            user: &ask.text,
            assistant: &answer,
        });
        if locked(&self.state).cut.is_none() {
            // Not there when the turn never got to omp.
            let _ = std::fs::remove_file(&self.files.open_turn);
        }
        self.app.ended(&Ended {
            turn: &id,
            session: session.as_deref(),
            ask,
            answer: &answer,
            model,
            last: outcome.last.as_ref(),
            error,
        });
    }
}

impl Outcome {
    /// The turn may not go on: `error` says why.
    fn refused(self, error: String) -> Self {
        Self {
            refused: true,
            error: Some(error),
            ..self
        }
    }
}

/// Lets go of a turn, also after a panic in it.
pub(super) struct Ending<'a> {
    pub chat: &'a Inner,
    pub turn: &'a Turn,
    /// It told its windows.
    pub done: bool,
}

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        if !self.done {
            locked(&self.chat.pulse).forget();
            *locked(&self.turn.in_omp) = None;
        }
        // Nothing to do when it was told already.
        locked(&self.turn.live).finish(None);
        self.chat.gate.end();
        *locked(&self.turn.over) = true;
        self.turn.ended.notify_all();
        self.chat.app.changed();
    }
}
