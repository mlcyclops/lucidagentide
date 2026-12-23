// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `agent_turn` against a scripted omp (`harness/mcp/testing/fake_acp_steps.ts`, through `bun`).
//!
//! The table `diff/agent_turn_cases.json` ran on the original too (`diff/agent_turn.ts`);
//! `tests/fixtures/agent_turn.json` is what it reported, sent and counted. The other tests are about
//! what must hold whatever the original does.
#![cfg(unix)]

use std::collections::HashSet;
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use lucid_models::acp::{AcpClient, AcpError, AcpSpawn, RequestOpts};
use lucid_session::agent_turn::*;
use serde_json::{Value, json};

fn until(what: &str, pred: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !pred() {
        assert!(Instant::now() < end, "not reached: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn text(path: &Path) -> String {
    path.to_str().expect("UTF-8 path").to_owned()
}

/// What the classifier would say, from a table. An unknown command asks.
#[derive(Clone, Default)]
struct Rule {
    judged: Value,
    ask_mode: bool,
    kept: Arc<Mutex<HashSet<String>>>,
    log: Arc<Mutex<Vec<Decision>>>,
}

impl Judge for Rule {
    fn judge(&self, request: Request<'_>) -> Verdict {
        let Request::Tool(call) = request else {
            return Verdict::Ask;
        };
        let Some(line) = call["rawInput"]["command"].as_str() else {
            return if self.ask_mode {
                Verdict::Ask
            } else {
                Verdict::Allow
            };
        };
        let known = &self.judged[line];
        let program = known["key"].as_str().map(str::to_owned);
        let kept = program
            .as_ref()
            .is_some_and(|p| self.kept.lock().expect("kept").contains(p));
        if known["allowed"] == true || kept {
            return Verdict::Allow;
        }
        Verdict::AskCommand(Command {
            line: line.into(),
            program,
            reason: known["reason"].as_str().unwrap_or("test").into(),
            always_ask: known["always_ask"] == true,
        })
    }
    fn remember(&self, command: &Command, meaning: Meaning) {
        assert_eq!(meaning, Meaning::Program, "nothing else is kept here");
        let program = command.program.clone().expect("a program");
        self.kept.lock().expect("kept").insert(program);
    }
    fn record(&self, decision: &Decision) {
        self.log.lock().expect("log").push(decision.clone());
    }
}

/// A scripted omp with one open session, and the turns on it.
struct Bench {
    root: PathBuf,
    client: AcpClient,
    turns: Turns,
    session: String,
    rule: Rule,
}

impl Bench {
    fn new(prompts: &Value, limits: Limits, rule: Rule) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lucid-turn-rs-{}-{n}", std::process::id()));
        for dir in ["ws", "signals"] {
            fs::create_dir_all(root.join(dir)).expect("bench folder");
        }
        let root = fs::canonicalize(root).expect("bench folder");
        let steps = json!({ "chat": true, "prompts": prompts });
        fs::write(root.join("steps.json"), steps.to_string()).expect("steps");
        let agent = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../harness/mcp/testing/fake_acp_agent.ts");
        let agent = fs::canonicalize(agent).expect("scripted omp");
        // The chat's process is known by its last argument.
        let args = [&text(&agent), "acp", "--append-system-prompt"].map(str::to_owned);
        let mut spawn = AcpSpawn::new("bun", args.into(), root.join("ws"));
        spawn.env = [
            ("FAKE_ACP_MODE", "steps".to_owned()),
            ("FAKE_ACP_STEPS", text(&root.join("steps.json"))),
            ("FAKE_ACP_TRACE", text(&root.join("trace"))),
            ("FAKE_ACP_DIR", text(&root.join("signals"))),
        ]
        .map(|(k, v)| (k.to_owned(), v))
        .into();
        let turns = Turns::new(Box::new(rule.clone()), limits);
        let client = AcpClient::new(spawn, turns.handlers(), None);
        client.start();
        let call = |method: &str| {
            let opts = RequestOpts {
                timeout: Some(Duration::from_secs(30)),
                signal: None,
            };
            let reply = client.request(method, Some(json!({})), opts).wait();
            reply.expect("an answer to the start")
        };
        call("initialize");
        let session = call("session/new")["sessionId"]
            .as_str()
            .expect("id")
            .into();
        Self {
            root,
            client,
            turns,
            session,
            rule,
        }
    }

    fn plain(prompts: &Value) -> Self {
        Self::new(prompts, Limits::default(), Rule::default())
    }

    fn prompt(&self, say: &str) -> Prompt {
        Prompt {
            session: self.session.clone(),
            blocks: vec![json!({ "type": "text", "text": say })],
            model: "p/chat".into(),
            workspace: text(&self.root.join("ws")),
        }
    }

    fn run(&self, say: &str, mut each: impl FnMut(&TurnEvent)) -> TurnEnd {
        let observer = |e: &TurnEvent| {
            each(e);
            ControlFlow::Continue(())
        };
        self.turns
            .run(&self.client, self.prompt(say), observer)
            .expect("no other turn")
    }

    fn trace(&self) -> Vec<Value> {
        fs::read_to_string(self.root.join("trace"))
            .unwrap_or_default()
            .split_inclusive('\n')
            // A line may be in the middle of being written.
            .filter(|l| l.ends_with('\n'))
            .map(|l| serde_json::from_str(l).expect("trace line"))
            .collect()
    }

    /// Prompts by their text, Stop, and the replies to questions.
    fn sent(&self) -> Vec<Value> {
        let one = |line: &Value| match line["method"].as_str() {
            Some("session/prompt") => {
                Some(json!({ "prompt": line["params"]["prompt"][0]["text"] }))
            }
            Some("session/cancel") => Some(json!("cancel")),
            Some(_) => None,
            None => line.get("reply").cloned(),
        };
        self.trace().iter().filter_map(one).collect()
    }

    fn replies(&self) -> Vec<Value> {
        let sent = self.sent();
        let reply = |v: &Value| v.get("result").or(v.get("error")).cloned();
        sent.iter().filter_map(reply).collect()
    }

    fn how(&self) -> Vec<(bool, Decided)> {
        let log = self.rule.log.lock().expect("log");
        log.iter().map(|d| (d.allowed, d.how.clone())).collect()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let ended = self.client.stop();
        let _ = fs::remove_dir_all(&self.root);
        assert!(ended || thread::panicking(), "omp is still there");
    }
}

fn selected(option: &str) -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": option } })
}

fn cancelled() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

fn command(id: &str, line: &str) -> Value {
    json!({ "permission": { "toolCallId": id, "title": line, "kind": "execute", "rawInput": { "command": line } } })
}

fn asked(event: &TurnEvent) -> Option<&Question> {
    match event {
        TurnEvent::Question(question) => Some(question),
        _ => None,
    }
}

/// As `tidy` in `diff/agent_turn.ts`.
fn tidy(events: &[TurnEvent], ws: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for event in events {
        let event = event.to_json().to_string().replace(ws, "<ws>");
        let mut event: Value = serde_json::from_str(&event).expect("event");
        let fields = event.as_object_mut().expect("an object");
        fields.remove("elapsedMs");
        fields.remove("waitedMs");
        if event["type"] != "slow" || out.last() != Some(&event) {
            out.push(event);
        }
    }
    out
}

struct Said {
    events: Vec<TurnEvent>,
    taken: Vec<bool>,
    end: TurnEnd,
}

/// Runs one turn of a case the way the TS driver does.
fn say(bench: &Bench, turn: &Value) -> Said {
    let (mut events, mut taken, mut later) = (Vec::new(), Vec::new(), Vec::new());
    let mut count = 0;
    let stop_on = turn["stop_on"].as_str();
    let answers = turn["answers"].as_array().cloned().unwrap_or_default();
    let mut stopped = false;
    let mut stop = || {
        if !std::mem::replace(&mut stopped, true) {
            assert!(bench.turns.stop(), "a turn runs");
        }
    };
    let observer = |event: &TurnEvent| {
        events.push(event.clone());
        if matches!(event, TurnEvent::Slow { .. }) {
            fs::write(bench.root.join("signals/slow"), "").expect("signal");
        }
        let Some(question) = asked(event) else {
            if event.to_json()["type"].as_str() == stop_on {
                stop();
            }
            return ControlFlow::Continue(());
        };
        let answer = &answers[count];
        count += 1;
        let mut give = |id: &str, choice: &Value| {
            taken.push(bench.turns.answer(id, choice.as_str()));
        };
        if let Some(wrong) = answer["wrong_id"].as_str() {
            give(wrong, &json!("exec:allow-once"));
        }
        if answer["later"] == true {
            later.push((question.id.clone(), answer["option"].clone()));
        } else if answer["option"].is_string() {
            give(&question.id, &answer["option"]);
            for (id, choice) in later.drain(..) {
                give(&id, &choice);
            }
        }
        if answer["then"].is_string() {
            give(&question.id, &answer["then"]);
        }
        if stop_on == Some("permission")
            || (turn["stop_after_answers"] == true && count == answers.len())
        {
            stop();
        }
        if answer["leave"] == true {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let prompt = bench.prompt(turn["say"].as_str().expect("say"));
    let end = bench
        .turns
        .run(&bench.client, prompt, observer)
        .expect("no other turn");
    Said { events, taken, end }
}

fn check(name: &str, case: &Value, ts: &Value) {
    let default = Limits::default();
    let limit = |key: &str, or| {
        case["limits"][key]
            .as_u64()
            .map_or(or, Duration::from_millis)
    };
    let limits = Limits {
        answer: limit("answer", default.answer),
        slow: limit("slow", default.slow),
        ..default
    };
    let rule = Rule {
        judged: ts["judged"].clone(),
        ask_mode: case["mode"] == "ask",
        ..Rule::default()
    };
    let bench = Bench::new(&case["prompts"], limits, rule);
    let ws = text(&bench.root.join("ws"));
    let mut counts = Vec::new();
    for (i, turn) in case["run"].as_array().expect("run").iter().enumerate() {
        let said = say(&bench, turn);
        let want = &ts["turns"][i];
        assert_eq!(
            json!(tidy(&said.events, &ws)),
            want["events"],
            "{name}: events {i}"
        );
        assert_eq!(
            json!(said.taken),
            want["taken"],
            "{name}: answers taken {i}"
        );
        let usage = said.end.usage;
        counts.push(json!({
            "ok": said.end.ok,
            "used": usage.as_ref().map(|u| &u.used),
            "cost": usage.as_ref().map(|u| &u.cost),
        }));
    }
    assert_eq!(json!(counts), ts["counts"], "{name}: counts");
    let sent = ts["sent"].as_array().expect("sent").len();
    // The last reply may still be on its way.
    until(name, || {
        bench.sent().len() >= sent || bench.client.is_dead()
    });
    assert_eq!(json!(bench.sent()), ts["sent"], "{name}: sent");
}

#[test]
fn every_case_reports_sends_and_counts_what_the_original_did() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../diff/agent_turn_cases.json")).expect("cases");
    let recorded: Value =
        serde_json::from_str(include_str!("fixtures/agent_turn.json")).expect("fixture");
    assert_eq!(recorded.as_object().expect("object").len(), cases.len());
    let mut failed = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().expect("name");
        assert_eq!(
            &recorded[name]["case"], case,
            "{name}: changed since it ran on the original, run diff/agent_turn.ts"
        );
        let run = std::panic::AssertUnwindSafe(|| check(name, case, &recorded[name]["ts"]));
        if std::panic::catch_unwind(run).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "failed: {failed:#?}");
}

fn form(options: &[&str]) -> Value {
    json!({ "form": "Allow tool: eval", "options": options })
}

fn accepted(label: &str) -> Value {
    json!({ "action": "accept", "content": { "value": label } })
}

#[test]
fn a_question_by_form_waits_for_a_person_like_any_other() {
    use Meaning::{OmpKeeps, Once, Refuse};
    let full = [
        "Approve Directory: /x",
        "Always Approve File",
        "Approve Once",
        "Approve eval for this session",
        "Deny",
    ];
    let steps: Vec<Value> = std::iter::repeat_n(form(&full), 6).collect();
    let bench = Bench::plain(&json!({ "Q": steps }));
    let answers = [
        Some("Approve Once"),
        Some("Approve eval for this session"),
        Some("Always Approve File"),
        Some("Deny"),
        None,
        Some("Approve"),
    ];
    let mut n = 0;
    bench.run("Q", |event| {
        let Some(question) = asked(event) else { return };
        assert_eq!(question.detail, "Allow tool: eval");
        let meanings: Vec<Meaning> = question.choices.iter().map(|c| c.meaning).collect();
        assert_eq!(meanings, [OmpKeeps, OmpKeeps, Once, OmpKeeps, Refuse]);
        let taken = bench.turns.answer(&question.id, answers[n]);
        // The last one was not offered.
        assert_eq!(taken, n < 5, "answer {n}");
        if !taken {
            assert!(bench.turns.answer(&question.id, None));
        }
        n += 1;
    });
    let declined = json!({ "action": "decline" });
    let [first, second, third] = [
        "Approve Once",
        "Approve eval for this session",
        "Always Approve File",
    ]
    .map(accepted);
    assert_eq!(
        bench.replies(),
        [
            first,
            second,
            third,
            declined.clone(),
            declined.clone(),
            declined
        ]
    );
}

#[test]
fn a_form_that_is_no_approval_is_declined_without_a_question() {
    let bench = Bench::plain(&json!({ "Q": [
        form(&["red", "blue"]), form(&["Deny"]), form(&["Do not allow", "Never approve"]), form(&[]),
    ] }));
    bench.run("Q", |event| assert_eq!(asked(event), None));
    assert_eq!(bench.replies(), vec![json!({ "action": "decline" }); 4]);
    assert_eq!(bench.how(), vec![(false, Decided::NotUnderstood); 4]);
}

#[test]
fn an_option_that_was_not_offered_or_comes_too_late_never_allows() {
    let bench = Bench::new(
        &json!({ "Q": [command("c1", "make"), { "chunk": "end" }] }),
        Limits {
            answer: Duration::from_millis(600),
            ..Limits::default()
        },
        Rule::default(),
    );
    let mut id = String::new();
    bench.run("Q", |event| {
        if let Some(question) = asked(event) {
            id.clone_from(&question.id);
            for wrong in ["exec:everything", "allow_once", "exec:allow-program", " "] {
                // A command without a program cannot be allowed by name.
                assert!(!bench.turns.answer(&id, Some(wrong)), "{wrong}");
            }
            // This thread is the one that ends the wait, so the time is over and nobody said so.
            thread::sleep(Duration::from_millis(700));
            assert!(!bench.turns.answer(&id, Some("exec:allow-once")), "late");
        } else {
            assert!(!bench.turns.answer(&id, Some("exec:allow-once")), "gone");
        }
    });
    assert!(!bench.turns.answer(&id, Some("exec:allow-once")), "no turn");
    assert_eq!(bench.replies(), [selected("reject_once")]);
    assert_eq!(bench.how(), [(false, Decided::NoAnswer)]);
}

#[test]
fn after_stop_no_answer_and_no_question_allows() {
    let harmless = command("c3", "ls");
    let bench = Bench::new(
        &json!({ "Q": [
            { "deaf": true },
            { "permission": command("c1", "make")["permission"], "together": true },
            { "until": "session/cancel" },
            command("c2", "make"), harmless, form(&["Approve", "Deny"]),
        ] }),
        Limits::default(),
        Rule {
            judged: json!({ "ls": { "allowed": true } }),
            ..Rule::default()
        },
    );
    let mut questions = 0;
    let end = bench.run("Q", |event| {
        if let Some(question) = asked(event) {
            questions += 1;
            assert!(bench.turns.stop());
            assert!(!bench.turns.answer(&question.id, Some("exec:allow-once")));
        }
    });
    assert_eq!((questions, end.error), (1, None));
    let sent = bench.sent();
    assert_eq!(sent[1], "cancel");
    let decline = json!({ "action": "decline" });
    assert_eq!(
        bench.replies(),
        [selected("reject_once"), cancelled(), cancelled(), decline]
    );
    assert_eq!(bench.how(), vec![(false, Decided::Stopped); 4]);
    assert!(!bench.turns.stop(), "nothing runs");
}

#[test]
fn an_omp_that_does_not_stop_is_ended() {
    let bench = Bench::new(
        &json!({ "Q": [{ "chunk": "a" }, { "deaf": true }, { "hang": true }] }),
        Limits {
            stop: Duration::from_millis(300),
            ..Limits::default()
        },
        Rule::default(),
    );
    let end = bench.run("Q", |event| {
        if matches!(event, TurnEvent::Token(t) if t == "a") {
            bench.turns.stop();
        }
    });
    assert!(matches!(end.error, Some(AcpError::Dead(_))), "{end:?}");
    assert_eq!(end.text, "a");
    assert!(bench.client.is_dead(), "so the caller starts another");
}

#[test]
fn what_belongs_to_another_session_is_neither_shown_nor_allowed() {
    let piece = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": "other",
        "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "OTHER" } } } });
    let mut allowed = command("c1", "ls");
    allowed["session"] = json!("other");
    let mut by_form = form(&["Approve", "Deny"]);
    by_form["session"] = json!("other");
    let bench = Bench::new(
        &json!({ "Q": [{ "line": piece.to_string() }, allowed, by_form, { "chunk": "mine" }] }),
        Limits::default(),
        Rule {
            judged: json!({ "ls": { "allowed": true } }),
            ..Rule::default()
        },
    );
    let end = bench.run("Q", |event| assert_eq!(asked(event), None));
    assert_eq!(end.text, "mine");
    assert_eq!(
        bench.replies(),
        [cancelled(), json!({ "action": "decline" })]
    );
    assert_eq!(bench.how(), vec![(false, Decided::NoTurn); 2]);
}

#[test]
fn an_approval_names_this_call_only() {
    let offer = |options: Value| {
        let mut step = command("c1", "make");
        step["offer"] = options;
        step
    };
    let always = json!({ "optionId": "always", "name": "Always", "kind": "allow_always" });
    let once = json!({ "optionId": "once", "name": "Once", "kind": "allow_once" });
    let no = json!({ "optionId": "no", "name": "No", "kind": "reject_once" });
    let bench = Bench::plain(&json!({ "Q": [
        offer(json!([always, once, no])), offer(json!([always, no])), offer(json!([no])), offer(json!([])),
    ] }));
    bench.run("Q", |event| {
        if let Some(question) = asked(event) {
            assert!(bench.turns.answer(&question.id, Some("exec:allow-once")));
        }
    });
    let none = cancelled();
    assert_eq!(
        bench.replies(),
        [selected("once"), none.clone(), none.clone(), none]
    );
}

#[test]
fn allowing_the_turn_for_a_compound_command_allows_no_program() {
    let steps = [
        command("c1", "a | b"),
        command("c2", "c && d"),
        command("c3", "make"),
        command("c4", "blank"),
        command("c5", "blank"),
    ];
    let judged = json!({
        "make": { "key": "make" }, "blank": { "key": " " },
    });
    let rule = Rule {
        judged,
        ..Rule::default()
    };
    let bench = Bench::new(&json!({ "Q": steps }), Limits::default(), rule);
    let mut lines = Vec::new();
    bench.run("Q", |event| {
        if let Some(question) = asked(event) {
            lines.push(question.detail.clone());
            assert!(bench.turns.answer(&question.id, Some("exec:allow-turn")));
        }
    });
    // A program without a name is asked about every time.
    assert_eq!(lines, ["a | b", "make", "blank", "blank"]);
}

#[test]
fn a_question_omp_takes_back_is_gone() {
    let back = json!({ "jsonrpc": "2.0", "method": "$/cancel_request", "params": { "requestId": "ask-1" } });
    let bench = Bench::plain(&json!({ "Q": [
        { "permission": command("c1", "make")["permission"], "together": true },
        { "file": "asked" }, { "line": back.to_string() }, { "chunk": "on" },
    ] }));
    let mut events = Vec::new();
    bench.run("Q", |event| {
        if asked(event).is_some() {
            fs::write(bench.root.join("signals/asked"), "").expect("signal");
        }
        if let TurnEvent::QuestionGone(id) = event {
            assert!(!bench.turns.answer(id, Some("exec:allow-once")));
        }
        events.push(event.to_json()["type"].clone());
    });
    assert_eq!(events, ["permission", "permission-gone", "token", "done"]);
    assert_eq!(bench.how(), [(false, Decided::TakenBack)]);
}

#[test]
fn a_panic_of_the_window_stops_the_turn_and_the_next_one_runs() {
    let bench = Bench::plain(&json!({
        "Q": [command("c1", "make"), { "chunk": "never" }], "R": [{ "chunk": "fine" }],
    }));
    let run = || bench.run("Q", |event| assert_eq!(asked(event), None, "on purpose"));
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).expect_err("panics");
    until("the refusal", || bench.replies().len() == 1);
    assert_eq!(bench.replies(), [selected("reject_once")]);
    assert_eq!(bench.sent()[1], "cancel");
    assert_eq!(bench.run("R", |_| {}).text, "fine");
}

#[test]
fn an_omp_that_dies_ends_the_turn_and_its_questions() {
    let bench = Bench::plain(&json!({ "Q": [
        { "permission": command("c1", "make")["permission"], "together": true }, { "file": "asked" }, { "exit": 1 },
    ] }));
    let mut id = String::new();
    let end = bench.run("Q", |event| {
        if let Some(question) = asked(event) {
            id.clone_from(&question.id);
            fs::write(bench.root.join("signals/asked"), "").expect("signal");
        }
    });
    assert!(matches!(end.error, Some(AcpError::Dead(_))), "{end:?}");
    assert!(!bench.turns.answer(&id, Some("exec:allow-once")));
    assert_eq!(bench.how(), [(false, Decided::NoTurn)]);
}

#[test]
fn one_turn_at_a_time() {
    let bench = Bench::plain(&json!({ "Q": [{ "chunk": "a" }, { "hang": true }] }));
    let mut second = None;
    bench.run("Q", |event| {
        if matches!(event, TurnEvent::Token(_)) && second.is_none() {
            let other = bench.prompt("Q");
            let run = bench
                .turns
                .run(&bench.client, other, |_| ControlFlow::Continue(()));
            second = Some(run);
            bench.turns.stop();
        }
    });
    assert!(matches!(second, Some(Err(_))), "{second:?}");
    assert_eq!(bench.sent(), [json!({ "prompt": "Q" }), json!("cancel")]);
}

#[test]
fn a_stop_right_at_the_start_is_never_lost() {
    let bench = Bench::plain(&json!({ "Q": [{ "hang": true }] }));
    for _ in 0..20 {
        thread::scope(|scope| {
            let run = scope.spawn(|| bench.run("Q", |_| {}));
            until("a turn", || bench.turns.stop());
            assert_eq!(
                run.join().expect("ran").stop_reason.as_deref(),
                Some("cancelled")
            );
        });
    }
}

#[test]
fn an_emoji_cut_between_two_pieces_stays_whole() {
    let piece = |kind: &str, text: &str| {
        let line = r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"KIND","content":{"type":"text","text":"TEXT"}}}}"#;
        json!({ "line": line.replace("KIND", kind).replace("TEXT", text) })
    };
    let (say, think) = ("agent_message_chunk", "agent_thought_chunk");
    let bench = Bench::plain(&json!({ "Q": [
        piece(think, r"t \ud83e"), piece(say, r"crab \ud83e"), piece(think, r"\udd80"), piece(say, r"\udd80!"),
        piece(say, r" end \ud83e"),
    ] }));
    let mut thought = String::new();
    let end = bench.run("Q", |event| {
        if let TurnEvent::Thinking(t) = event {
            thought.push_str(t);
        }
    });
    assert_eq!(end.text, "crab 🦀! end \u{fffd}");
    assert_eq!(thought, "t 🦀");
}

#[test]
fn a_question_always_says_what_it_is_about() {
    let call =
        |id: &str| json!({ "toolCallId": id, "rawInput": { "language": "js", "code": "1 + 1" } });
    let announced = json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Adding", "kind": "execute" });
    let rule = Rule {
        ask_mode: true,
        ..Rule::default()
    };
    let bench = Bench::new(
        &json!({ "Q": [
            { "update": announced }, { "permission": call("c1") }, { "permission": call("c2") }, { "permission": {} },
        ] }),
        Limits::default(),
        rule,
    );
    let mut seen = Vec::new();
    bench.run("Q", |event| {
        if let Some(question) = asked(event) {
            seen.push([question.tool.clone(), question.detail.clone()]);
            assert!(bench.turns.answer(&question.id, None));
        }
    });
    assert_eq!(seen[0], ["execute", "Adding"]);
    assert!(seen[1][1].contains("1 + 1"), "{seen:?}");
    assert_eq!(seen[2][1], "a tool call omp does not describe");
}
