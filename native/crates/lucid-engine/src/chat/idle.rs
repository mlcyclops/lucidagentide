// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! omp runs while it is needed (`desktop/lean_start.ts`, docs/parity/lean-start.md), and what a silent tool call does
//! (`desktop/call_pulse_proc.ts`). One thread looks at both.
//!
//! omp is ended only when nothing speaks for it: no use for the idle time, no turn, no guest who may drive, no program
//! that a tool started, a last turn with an end, and omp's own word that it has nothing open. Whatever cannot be
//! learned keeps it.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use lucid_base::leftover_reaper::{ProcRow, ProcessOps as _, QUERY_LIMIT, SystemProcesses};
use lucid_cli::sandbox::host_platform;
use lucid_features::call_pulse::{PULSE_SAMPLE_MS, PulseLook, SubagentSignal};
use lucid_features::call_pulse_proc::{ages, look};
use lucid_features::turn_progress::QUIET_MS;
use lucid_session::subagent_activity::{RealIo, subagent_pulse};
use lucid_session::turn_life::{Chat, Resting};
use serde_json::Value;

use super::beside::{SESSION_TAIL, locked, session_file, tail};
use super::host::Host;
use crate::log::log;
use crate::proof::random_hex;

/// How often omp says what it has open, at most.
const REPORT: Duration = Duration::from_secs(2);
/// More than omp ever names. The body of a report has this length at most.
const OPEN_MAX: usize = 16;
pub(super) const REPORT_MAX: usize = 8_192;
const SESSIONS_MAX: usize = 64;
/// By how much the age of a process may be too large.
const AGE_ERROR: Duration = if cfg!(target_os = "macos") {
    Duration::from_secs(2)
} else {
    Duration::from_millis(50)
};

/// What the omp that runs says it has open.
#[derive(Debug)]
pub(super) struct OpenWork {
    every: Duration,
    said: Mutex<Said>,
    heard: Condvar,
}

#[derive(Debug, Default)]
struct Said {
    /// Names the omp that is asked. Empty: none is.
    spawn: String,
    sessions: HashMap<String, Report>,
}

#[derive(Debug)]
struct Report {
    at: Instant,
    /// What it named last, and when.
    open: Option<(Instant, String)>,
}

impl OpenWork {
    /// For an omp that is ended after `idle`.
    pub(super) fn new(idle: Duration) -> Self {
        Self {
            every: (idle / 2).clamp(Duration::from_millis(50), REPORT),
            said: Mutex::default(),
            heard: Condvar::new(),
        }
    }

    /// What a new omp gets, which reports to `url`.
    pub(super) fn starts(&self, url: String) -> io::Result<[(String, String); 3]> {
        let spawn = random_hex::<16>()?;
        *locked(&self.said) = Said {
            spawn: spawn.clone(),
            ..Said::default()
        };
        Ok([
            ("LUCID_OPEN_WORK_URL".into(), url),
            ("LUCID_OPEN_WORK_SPAWN".into(), spawn),
            (
                "LUCID_OPEN_WORK_MS".into(),
                self.every.as_millis().to_string(),
            ),
        ])
    }

    /// A report of the agent, while the chat is in `chat`. Never a sign of use. False: it does not count.
    pub(super) fn note(&self, report: &Value, chat: Option<&str>) -> bool {
        let field = |name: &str| report[name].as_str().filter(|text| !text.is_empty());
        let (Some(spawn), Some(session), Some(open)) =
            (field("spawn"), field("session"), report["open"].as_array())
        else {
            return false;
        };
        let mut open = open.iter().filter_map(Value::as_str);
        let first = open.next().map(|s| s.chars().take(200).collect::<String>());
        let mut said = locked(&self.said);
        if spawn != said.spawn || open.count() >= OPEN_MAX {
            return false;
        }
        let now = Instant::now();
        if !said.sessions.contains_key(session) {
            // Only the chat's own is taken up, and one that is silent for longer than any question looks back makes
            // room.
            if chat != Some(session) {
                return false;
            }
            if said.sessions.len() >= SESSIONS_MAX {
                let old = 6 * self.every;
                said.sessions
                    .retain(|_, report| now.duration_since(report.at) <= old);
            }
            if said.sessions.len() >= SESSIONS_MAX {
                return false;
            }
        }
        let report = said.sessions.entry(session.to_owned()).or_insert(Report {
            at: now,
            open: None,
        });
        report.at = now;
        if let Some(first) = first {
            report.open = Some((now, first));
        }
        self.heard.notify_all();
        true
    }

    /// Why omp stays. `None` only when `session` said after this question that it has nothing open, and no session of
    /// this omp named something in that time.
    fn keeps(&self, session: Option<&str>) -> Option<String> {
        let asked = Instant::now();
        let wait = 3 * self.every;
        let answered = |said: &Said| {
            let report = session.and_then(|session| said.sessions.get(session));
            report.is_some_and(|report| report.at >= asked)
        };
        let said = locked(&self.said);
        let waited = self
            .heard
            .wait_timeout_while(said, wait, |said| !answered(said));
        let Ok((said, _)) = waited else {
            return Some("omp's word was lost".into());
        };
        if !answered(&said) {
            return Some("omp did not say that nothing is open".into());
        }
        let open = said.sessions.values().filter_map(|r| r.open.as_ref());
        let mut open = open.filter(|(at, _)| *at + wait >= asked);
        open.next().map(|(_, what)| what.clone())
    }
}

/// What omp may still do outside a turn of ours, as far as it shows outside omp. What lives inside omp it says itself.
fn omp_work(
    omp: &Resting,
    rows: &[ProcRow],
    age: impl Fn(&ProcRow) -> Option<f64>,
    file: Option<&Path>,
    idle: Duration,
) -> Option<String> {
    let since = omp.first_prompt?;
    let Some(pid) = omp.pid.filter(|pid| rows.iter().any(|r| r.pid == *pid)) else {
        return Some("its processes could not be listed".into());
    };
    // What ran before the first prompt belongs to omp: the program itself behind a sandbox, MCP servers.
    let mut tree = vec![pid];
    let mut next = 0;
    while let Some(&parent) = tree.get(next) {
        let children = rows.iter().filter(|r| r.ppid == parent).map(|r| r.pid);
        let new: Vec<u32> = children.filter(|pid| !tree.contains(pid)).collect();
        tree.extend(new);
        next += 1;
    }
    let most = (since + AGE_ERROR).as_secs_f64() * 1000.0;
    let work = rows.iter().any(|r| {
        // omp's own helper, shared by every omp of this user, ends by itself.
        let daemon = (r.command.as_deref()).is_some_and(|c| c.contains("__omp_worker_daemon"));
        r.pid != pid && tree.contains(&r.pid) && !daemon && age(r).is_none_or(|age| age <= most)
    });
    if work {
        return Some("a program it started runs".into());
    }
    let Some(file) = file else {
        return Some("the session has no file to look at".into());
    };
    let written = fs::metadata(file).and_then(|m| m.modified());
    // A file from the future was written now.
    let quiet = written.map(|at| {
        SystemTime::now()
            .duration_since(at)
            .is_ok_and(|ago| ago >= idle)
    });
    match quiet {
        Ok(true) if turn_ended(file).unwrap_or(false) => None,
        Ok(true) => Some("the last turn has no end".into()),
        Ok(false) => Some("the session was written to".into()),
        Err(_) => Some("the session cannot be read".into()),
    }
}

/// Whether the last message of an omp session file ends a turn: an answer that calls no tool. A session without a
/// message has none open.
fn turn_ended(file: &Path) -> io::Result<bool> {
    let cut = fs::metadata(file)?.len() > SESSION_TAIL;
    let text = tail(file, SESSION_TAIL)?;
    let lines = text.split('\n').skip(usize::from(cut));
    let lines: Vec<&str> = lines.filter(|line| !line.trim().is_empty()).collect();
    for line in lines.into_iter().rev() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return Ok(false);
        };
        if entry["type"] != "message" {
            continue;
        }
        let message = &entry["message"];
        let calls = message["content"].as_array();
        let calls = calls.is_some_and(|parts| parts.iter().any(|p| p["type"] == "toolCall"));
        return Ok(message["role"] == "assistant" && !calls);
    }
    Ok(!cut)
}

fn now_ms() -> f64 {
    let now = SystemTime::UNIX_EPOCH.elapsed();
    now.unwrap_or_default().as_secs_f64() * 1000.0
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

impl Host {
    /// Looks at the agent of `chat` every now and then, until `over` is let go.
    pub(super) fn watch(&self, chat: &Chat, over: std::sync::mpsc::Receiver<()>) {
        let (host, chat) = (self.clone(), chat.clone());
        let idle = self.launcher.idle();
        let sample = Duration::from_secs_f64(PULSE_SAMPLE_MS / 1000.0);
        let every = (idle / 4).clamp(Duration::from_millis(10), sample);
        let looks = move || {
            // When something last spoke for omp.
            let mut needed = Instant::now();
            while over.recv_timeout(every) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                host.look_at_call(&chat);
                let Some(omp) = chat.resting().filter(|omp| !omp.busy) else {
                    needed = Instant::now();
                    continue;
                };
                if omp.idle.min(needed.elapsed()) < idle {
                    continue;
                }
                if let Some(why) = host.stays(&omp, idle) {
                    log(format_args!("chat: the agent stays: {why}"));
                    needed = Instant::now();
                } else if chat.rest(omp.uses) {
                    log(format_args!(
                        "chat: the agent was idle and is stopped until it is needed"
                    ));
                }
            }
        };
        if let Err(e) = thread::Builder::new()
            .name("chat watch".into())
            .spawn(looks)
        {
            log(format_args!("chat: the agent runs until the end: {e}"));
        }
    }

    /// Why `omp`, which nobody used for `idle`, must not be ended.
    fn stays(&self, omp: &Resting, idle: Duration) -> Option<String> {
        let calls = self.launcher.calls();
        // A guest may be about to send something.
        match self.launcher.runtime().block_on(calls.chat_needed()) {
            Ok(None) => {}
            Ok(why) => return why,
            Err(e) => {
                return Some(format!(
                    "the other engine did not say whether it is needed: {e}"
                ));
            }
        }
        if omp.first_prompt.is_some() {
            let rows = SystemProcesses::new().list(None, QUERY_LIMIT);
            let age = ages();
            let file = (omp.session.as_deref())
                .and_then(|session| session_file(self.launcher.home(), session));
            let work = omp_work(omp, &rows.unwrap_or_default(), age, file.as_deref(), idle);
            if work.is_some() {
                return work;
            }
        }
        self.launcher.open_work().keeps(omp.session.as_deref())
    }

    /// Whether the oldest open call does something, once the turn is silent. Otherwise the watch is forgotten: a turn
    /// that streams needs no evidence.
    fn look_at_call(&self, chat: &Chat) {
        let call = chat.open_call();
        let Some(call) = call.filter(|call| ms(call.silent) >= QUIET_MS) else {
            locked(&self.beside.pulse).reset();
            return;
        };
        let work = look(&mut SystemProcesses::new(), call.pid, host_platform());
        let at = now_ms();
        let file = session_file(self.launcher.home(), &call.session);
        let file = file.as_deref().and_then(Path::to_str);
        let subagent = subagent_pulse(file, at - ms(call.turn), &RealIo);
        locked(&self.beside.pulse).observe(&PulseLook {
            at,
            work: work.as_ref(),
            call_started_at: at - ms(call.elapsed),
            subagent: SubagentSignal {
                last_write_at: subagent.last_write_at,
                live: f64::from(u32::try_from(subagent.live).unwrap_or(u32::MAX)),
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn report(spawn: &str, session: &str, open: &[&str]) -> Value {
        json!({ "spawn": spawn, "session": session, "open": open })
    }

    #[test]
    fn omp_stays_until_it_says_that_nothing_is_open() {
        let work = OpenWork::new(Duration::from_millis(600));
        let [_, (_, spawn), (_, every)] = work.starts("http://x".into()).expect("random");
        assert_eq!(every, "300");
        assert!(work.keeps(Some("s")).is_some(), "silence keeps it");
        assert!(!work.note(&report("other", "s", &[]), Some("s")));
        assert!(
            !work.note(&report(&spawn, "t", &[]), Some("s")),
            "not the chat's"
        );
        let says = |open: &'static [&str]| {
            thread::scope(|threads| {
                let asked = threads.spawn(|| work.keeps(Some("s")));
                // Again and again, as omp does: a report from before the question is no answer to it.
                while !asked.is_finished() {
                    assert!(work.note(&report(&spawn, "s", open), Some("s")));
                    thread::sleep(Duration::from_millis(10));
                }
                asked.join().expect("asked")
            })
        };
        assert_eq!(
            says(&["1 background job runs (bash)"]).as_deref(),
            Some("1 background job runs (bash)")
        );
        // An empty answer right after does not take that back.
        assert!(says(&[]).is_some());
        thread::sleep(Duration::from_secs(1));
        assert_eq!(says(&[]), None);
        assert!(work.keeps(None).is_some(), "no session, no answer");
    }

    #[test]
    fn a_turn_without_an_end_is_seen_in_the_file() {
        let file = std::env::temp_dir().join(format!("lucid-idle-{}.jsonl", std::process::id()));
        let ended = |lines: &[&str]| {
            fs::write(&file, lines.join("\n")).expect("written");
            turn_ended(&file).expect("read")
        };
        let user = r#"{"type":"message","message":{"role":"user","content":"x"}}"#;
        let answer =
            r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text"}]}}"#;
        let call =
            r#"{"type":"message","message":{"role":"assistant","content":[{"type":"toolCall"}]}}"#;
        assert!(ended(&[r#"{"type":"session"}"#]));
        assert!(ended(&[user, answer, r#"{"type":"title"}"#, ""]));
        for open in [&[answer, user][..], &[user, call], &[answer, "{\"type"]] {
            assert!(!ended(open), "{open:?}");
        }
        fs::remove_file(&file).expect("removed");
    }
}
