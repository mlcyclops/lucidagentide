// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The supervision of a sign-in program, with a shell script in the place of omp.

use std::sync::mpsc;
use std::time::Duration;

use super::*;

/// Longer than any script here takes on a busy machine.
const LONG: Duration = Duration::from_secs(60);

/// How a script that stands for the sign-in of `id` ended, and what it was answered.
struct Run {
    started: Started,
    running: Arc<Running>,
    ended: Receiver<(BrokerExit, String, String)>,
}

fn run(id: &str, script: &str, answer: Option<&str>, gate: Option<&str>, url: Duration) -> Run {
    let plan = Plan {
        oauth_id: id.to_owned(),
        argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
        cwd: "/".into(),
        answer: answer.map(str::to_owned),
        risk_gated: gate.is_some(),
        url_host: gate.map(str::to_owned),
        ..Plan::default()
    };
    let waits = Waits {
        url,
        code: Duration::from_millis(300),
    };
    let mut running = None;
    let (end, ended) = mpsc::channel();
    let answered = start(
        plan,
        waits,
        |r| running = Some(Arc::clone(r)),
        move |_, exit, out, err| {
            let _ = end.send((exit, out.to_owned(), err.to_owned()));
        },
    )
    .expect("started");
    Run {
        started: answered.recv_timeout(LONG).expect("answered"),
        running: running.expect("begun"),
        ended,
    }
}

#[test]
fn the_address_is_taken_once_it_is_complete_and_the_program_goes_on() {
    let script = "printf 'Open https://example.test/a'; sleep 0.2; printf '?s=1 now\\n'; \
                  read code; echo \"got $code\" >&2; exit 3";
    let run = run("anthropic", script, None, None, LONG);
    assert_eq!(run.started.url, "https://example.test/a?s=1");
    assert!(run.started.started);
    assert_eq!(run.started.code, None);
    assert!(run.ended.try_recv().is_err(), "it still waits for the code");
    assert!(run.running.write_line("  made-up  "));
    let (exit, _, err) = run.ended.recv_timeout(LONG).expect("ended");
    assert_eq!(exit, BrokerExit::Failed);
    assert_eq!(err, "got made-up\n");
}

#[test]
fn a_first_question_is_answered_at_once() {
    let script = "read domain; echo \"https://example.test/$domain \"";
    let run = run("github-copilot", script, Some("ghe"), None, LONG);
    assert_eq!(run.started.url, "https://example.test/ghe");
    assert_eq!(
        run.ended.recv_timeout(LONG).expect("ended").0,
        BrokerExit::Clean
    );
}

#[test]
fn a_gated_login_is_answered_when_it_asks_and_gives_only_an_address_of_its_host() {
    // Were "yes" written early, the first read would take it and the second would find nothing.
    let script = "echo 'See https://elsewhere.test/terms first'; \
                  if read -t 1 early 2>/dev/null; then echo early; fi; \
                  echo 'Type \"yes\" to go on'; read yes; \
                  echo \"https://accounts.example.test/$yes \"; read wait";
    let run = run(
        "antigravity-cli",
        script,
        Some("yes"),
        Some("accounts.example.test"),
        LONG,
    );
    assert_eq!(run.started.url, "https://accounts.example.test/yes");
    assert!(!run.started.output.contains("early\n"));
    run.running.kill();
    assert_eq!(
        run.ended.recv_timeout(LONG).expect("ended").0,
        BrokerExit::Failed
    );
}

#[test]
fn a_program_without_an_address_is_answered_with_what_it_said() {
    let run = run(
        "anthropic",
        "echo 'thinking' >&2; read wait",
        None,
        None,
        Duration::from_millis(500),
    );
    assert_eq!(
        (run.started.url.as_str(), run.started.output.as_str()),
        ("", "thinking\n")
    );
    run.running.kill();
    run.ended.recv_timeout(LONG).expect("ended");

    let run = self::run("anthropic", "echo 'gone'", None, None, LONG);
    assert_eq!(run.started.output, "gone\n");
    assert_eq!(
        run.ended.recv_timeout(LONG).expect("ended").0,
        BrokerExit::Clean
    );
}

#[test]
fn what_is_shown_is_the_first_600_units() {
    let script =
        "i=0; while [ $i -lt 100 ]; do printf '0123456789'; i=$((i+1)); done; echo; read wait";
    let run = run("anthropic", script, None, None, Duration::from_millis(500));
    assert_eq!(run.started.output, "0123456789".repeat(60));
    run.running.kill();
}

#[test]
fn a_code_is_waited_for_and_an_address_outside_the_list_is_not_given() {
    let script = "echo 'Enter it at https://nowhere.test/device '; read wait";
    let run = run("openai-codex-device", script, None, None, LONG);
    assert!(run.started.started);
    assert_eq!(run.started.url, "");
    run.running.kill();
}
