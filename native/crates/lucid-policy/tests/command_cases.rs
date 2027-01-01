// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The command ratings of ADR-0841, written as data in the case files the TypeScript tests read
//! (`native/fixtures/policy_cases/README.md`). Port of `desktop/policy_cases.test.ts`,
//! `desktop/policy_cases_more.test.ts` and `desktop/quoted_line_breaks.test.ts`.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use lucid_policy::exec_policy::*;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedExecPolicy, PolicyList, RiskTier};

const FILES: [(&str, &str); 6] = [
    (
        "program_lists",
        include_str!("../../../fixtures/policy_cases/program_lists.json"),
    ),
    (
        "commands",
        include_str!("../../../fixtures/policy_cases/commands.json"),
    ),
    (
        "commands_more",
        include_str!("../../../fixtures/policy_cases/commands_more.json"),
    ),
    (
        "quoted_line_breaks",
        include_str!("../../../fixtures/policy_cases/quoted_line_breaks.json"),
    ),
    (
        "always_prompt_forms",
        include_str!("../../../fixtures/policy_cases/always_prompt_forms.json"),
    ),
    (
        "ordinary_commands",
        include_str!("../../../fixtures/policy_cases/ordinary_commands.json"),
    ),
];

fn file(name: &str) -> Value {
    let (_, text) = FILES.iter().find(|(n, _)| *n == name).expect("a file");
    Value::parse(text).expect("the case file parses")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn at<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).map_or(&[], list)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn strings(v: &Value, key: &str) -> Vec<String> {
    at(v, key)
        .iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect()
}

fn none_failed(failed: &[String], of: usize) {
    assert!(of > 0, "no cases");
    assert!(
        failed.is_empty(),
        "{} of {of} failed\n{}",
        failed.len(),
        failed.join("\n")
    );
}

fn classify(case: &Value) -> ExecClass {
    let command = text(case, "command");
    match text(case, "shell") {
        "windows" => classify_command_in(command, Shell::Windows),
        // `a_case_that_names_no_shell_is_rated_the_same_for_both_kinds` compares the two.
        _ => classify_command_in(command, Shell::Posix),
    }
}

/// Cases about writing a setting that can name a program. This engine rates every such call T3
/// (`a_git_setting_that_can_name_a_program_asks` in `command_rules.rs`).
const NAMES_A_PROGRAM: [&str; 3] = ["git-read-64", "git-value-01", "git-value-03"];

/// Cases about quoted text that every shell of Windows passes on as it is written. The real shells show it
/// (`src/exec_policy/windows/shells.rs`), so this engine rates the program.
const THE_SAME_IN_EVERY_SHELL: [&str; 1] = ["more-h-04-windows"];

/// T3 without a key, and `unknown` among its programs: the rating of a line that the shells of Windows may read in
/// different ways.
fn is_unread(r: &ExecClass) -> bool {
    r.tier == RiskTier::T3 && r.key.is_none() && r.programs.iter().any(|p| p == UNKNOWN_PROGRAM)
}

fn check_commands(cases: &[Value]) {
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|c| {
            let r = classify(c);
            if THE_SAME_IN_EVERY_SHELL.contains(&text(c, "id")) {
                return (r.tier != RiskTier::T0).then(|| text(c, "id").to_owned());
            }
            let tier = if NAMES_A_PROGRAM.contains(&text(c, "id")) {
                "T3"
            } else {
                text(c, "tier")
            };
            let same = r.risk.as_str() == text(c, "risk")
                && r.tier.as_str() == tier
                && Some(r.always_prompt) == c.get("alwaysPrompt").and_then(Value::as_bool)
                && c.get("key").is_none_or(|k| k.as_str() == r.key.as_deref());
            (!same).then(|| {
                format!(
                    "{}: {c:?}\n  got {r:?} {:?} {}",
                    text(c, "id"),
                    r.key,
                    r.reason
                )
            })
        })
        .collect();
    none_failed(&failed, cases.len());
}

fn check_asks(cases: &[Value]) {
    let eval_only = ExecStore {
        deny_programs: vec!["eval".into()],
        ..ExecStore::default()
    };
    let failed: Vec<String> = cases
        .iter()
        .filter_map(|a| {
            let call = a.get("toolCall").expect("a tool call");
            let tools: Vec<&Value> = at(a, "requestTools").iter().collect();
            let saved = a.get("store").expect("a store");
            let store = ExecStore {
                danger_mode: saved.get("dangerMode").and_then(Value::as_bool) == Some(true),
                allow_programs: strings(saved, "allowPrograms"),
                deny_programs: strings(saved, "denyPrograms"),
                ..ExecStore::default()
            };
            // The eval class is the only one whose program is "eval", so a policy that denies it names the class.
            let is_eval = exec_managed_deny(call, &eval_only, &tools)
                .is_some_and(|why| why.starts_with("eval is denied"));
            let floor = exec_floor(call, &store, &tools).is_some();
            let want = a.get("floor").and_then(Value::as_bool);
            (Some(floor) != want || is_eval != (text(a, "class") == "eval"))
                .then(|| format!("{}: floor {floor}, eval {is_eval}", text(a, "id")))
        })
        .collect();
    none_failed(&failed, cases.len());
}

#[test]
fn the_copies_equal_the_shared_case_files_where_both_exist() {
    let shared =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../desktop/fixtures/policy_cases");
    for (name, copy) in FILES {
        match std::fs::read_to_string(shared.join(format!("{name}.json"))) {
            Ok(text) => assert!(text == copy, "the copy of {name}.json differs"),
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}"),
        }
    }
}

#[test]
fn every_command_case() {
    check_commands(at(&file("commands"), "commands"));
}

#[test]
fn every_further_command_case() {
    check_commands(at(&file("commands_more"), "commands"));
}

#[test]
fn every_quoted_line_break_case() {
    check_commands(list(&file("quoted_line_breaks")));
}

#[test]
fn every_ask_case() {
    check_asks(at(&file("commands"), "asks"));
    check_asks(at(&file("commands_more"), "asks"));
}

#[test]
fn a_case_that_names_no_shell_is_rated_the_same_for_both_kinds_or_unread_on_windows() {
    let (a, b) = (file("commands"), file("commands_more"));
    let all: Vec<&Value> = at(&a, "commands")
        .iter()
        .chain(at(&b, "commands"))
        .collect();
    let failed: Vec<String> = all
        .iter()
        .filter(|c| c.get("shell").is_none())
        .filter(|c| {
            let command = text(c, "command");
            let posix = classify_command_in(command, Shell::Posix);
            let windows = classify_command_in(command, Shell::Windows);
            windows.tier != posix.tier && !(is_unread(&windows) && posix.tier < RiskTier::T3)
        })
        .map(|c| text(c, "id").to_owned())
        .collect();
    none_failed(&failed, all.len());
}

#[test]
fn commands_that_always_ask_do_so_wherever_they_stand() {
    let forms = file("always_prompt_forms");
    let (frames, commands) = (strings(&forms, "frames"), strings(&forms, "commands"));
    let failed: Vec<String> = frames
        .iter()
        .flat_map(|f| commands.iter().map(move |c| f.replacen("{}", c, 1)))
        .filter(|line| {
            [Shell::Posix, Shell::Windows].iter().any(|shell| {
                let r = classify_command_in(line, *shell);
                r.tier != RiskTier::T4 || !r.always_prompt
            })
        })
        .collect();
    none_failed(&failed, frames.len() * commands.len());
}

#[test]
fn everyday_commands_run_without_asking_unless_the_entry_gives_a_reason() {
    let all = file("ordinary_commands");
    let all = list(&all);
    let distinct: HashSet<&str> = all.iter().map(|o| text(o, "command")).collect();
    assert!(distinct.len() >= 200, "{}", distinct.len());
    let failed: Vec<String> = all
        .iter()
        .flat_map(|o| [(o, Shell::Posix), (o, Shell::Windows)])
        .filter(|(o, shell)| {
            let command = text(o, "command");
            // Forms that the shells of Windows read in different ways.
            let variable = command
                .split('$')
                .skip(1)
                .any(|t| t.starts_with(|c: char| c == '{' || c.is_ascii_alphabetic()));
            let posix_only = variable || ["'", "^:", "LANG="].iter().any(|t| command.contains(t));
            if *shell == Shell::Windows && posix_only {
                return !is_unread(&classify_command_in(command, *shell))
                    && o.get("reason").is_none();
            }
            let safe = classify_command_in(command, *shell).risk == ExecRisk::Safe;
            let was = o.get("before").is_some_and(|b| text(b, "risk") == "safe");
            if o.get("reason").is_some() {
                safe
            } else {
                was && !safe
            }
        })
        .map(|(o, shell)| format!("{shell:?} {}", text(o, "command")))
        .collect();
    none_failed(&failed, all.len());
}

#[test]
fn an_allow_on_the_bare_name_covers_only_that_and_the_system_folders() {
    let key = |c| classify_command_in(c, Shell::Posix).key;
    assert_eq!(key("/usr/bin/npm install x"), key("npm install x"));
    for path in ["./npm install x", "/tmp/make build", "./sort -o out a"] {
        assert_eq!(key(path), None, "{path}");
    }
}

/// An option of a reading program that starts another program is T3.
#[test]
fn a_reading_program_that_starts_another_one_asks() {
    for command in [
        "rg -z x a.gz",
        "rg -iz x a.gz",
        "rg --search-zip x a.gz",
        "git log --show-signature",
        "git show -s --format=%GS",
        "git log --pretty=format:%+GK",
        "git branch '--format=%(signature)'",
    ] {
        assert_eq!(classify_command(command).tier, RiskTier::T3, "{command}");
    }
    for command in [
        "rg -e z x",
        "rg -tzig x",
        "git log --format=%H",
        "git log --stat",
    ] {
        assert_eq!(classify_command(command).tier, RiskTier::T0, "{command}");
    }
}

const INTERACTIVE: ExecOpts = ExecOpts {
    unattended: false,
    turn_allowed: false,
};

fn command_ask(command: &str) -> Value {
    let quoted = serde_json::Value::from(command);
    Value::parse(&format!(
        r#"{{"kind":"execute","rawInput":{{"command":{quoted}}}}}"#
    ))
    .expect("JSON")
}

#[test]
fn a_denylist_entry_names_its_program_however_many_suffixes_it_has() {
    let cases = file("program_lists");
    let cases = at(&cases, "denylist");
    let failed: Vec<String> = cases
        .iter()
        .filter(|case| {
            let policy = ManagedExecPolicy {
                denylist: PolicyList::Strings(vec![text(case, "entry").to_owned()]),
                ..ManagedExecPolicy::default()
            };
            // Once as the user's own file holds it, and once as the organization's policy puts it there.
            let own = ExecStore {
                danger_mode: true,
                deny_programs: vec![text(case, "entry").to_owned()],
                ..ExecStore::default()
            };
            let danger = ExecStore {
                danger_mode: true,
                ..ExecStore::default()
            };
            let managed = clamp_exec(&danger, Some(&policy));
            let cls = classify_command(text(case, "command"));
            let want = case.get("denied").and_then(Value::as_bool) == Some(true);
            [own, managed].iter().any(|store| {
                (exec_verdict(store, &cls, INTERACTIVE) == ExecVerdict::Prompt) != want
            })
        })
        .map(|case| text(case, "id").to_owned())
        .collect();
    none_failed(&failed, cases.len());
}

#[test]
fn a_short_name_between_percent_signs_is_a_variable_in_a_line_with_a_quote() {
    let cases = file("program_lists");
    check_commands(at(&cases, "commands"));
}

#[test]
fn the_managed_denylist_sees_the_program_when_no_allow_can_be_stored() {
    let denied = ExecStore {
        danger_mode: true,
        deny_programs: vec!["npm".into()],
        ..ExecStore::default()
    };
    let long = format!("npm install {}", "a".repeat(70_000));
    for command in [
        "npm install x",
        "./npm install x",
        "FOO=1 npm install x",
        "env -i npm install x",
        "npm install $X",
        &long,
    ] {
        let cls = classify_command(command);
        assert_eq!(
            exec_verdict(&denied, &cls, INTERACTIVE),
            ExecVerdict::Prompt
        );
        let alone = ExecOpts {
            unattended: true,
            ..INTERACTIVE
        };
        assert_eq!(exec_verdict(&denied, &cls, alone), ExecVerdict::Block);
        let why = exec_managed_deny(&command_ask(command), &denied, &[]);
        assert!(why.is_some_and(|w| w.contains("npm is denied")));
    }
}

#[test]
fn code_is_covered_by_an_allow_on_eval_only_and_by_every_denylist() {
    let ask = |code: &str| {
        let call = Value::parse(&format!(r#"{{"rawInput":{{"code":{code}}}}}"#)).expect("JSON");
        classify_exec_ask(&call, "eval").expect("an exec ask")
    };
    let allow = |programs: &[&str]| ExecStore {
        allow_programs: programs.iter().map(|p| (*p).to_owned()).collect(),
        ..ExecStore::default()
    };
    let plain = ask(r#""1 + 1""#);
    assert_eq!(plain.shown, "1 + 1");
    let verdict = |store: &ExecStore, ask: &ExecAsk| exec_verdict(store, &ask.cls, INTERACTIVE);
    assert_eq!(
        verdict(&allow(&["npm", "bash"]), &plain),
        ExecVerdict::Prompt
    );
    assert_eq!(verdict(&allow(&["eval"]), &plain), ExecVerdict::Allow);
    let fatal = ask(r#""sh(\"rm -rf build\")""#);
    assert_eq!(verdict(&allow(&["eval"]), &fatal), ExecVerdict::Prompt);
    // Code may start any program, so it is also under a denylist that names another one.
    let denied = ExecStore {
        danger_mode: true,
        deny_programs: vec!["npm".into()],
        ..allow(&["eval"])
    };
    assert_eq!(verdict(&denied, &plain), ExecVerdict::Prompt);
    assert!(managed_denied(&denied, &plain.cls).is_some());
}

#[test]
fn the_size_is_counted_in_bytes_and_a_longer_command_always_asks() {
    let limit = 64 * 1024;
    let fits = format!("echo {}", "a".repeat(limit - 5));
    let r = classify_command(&fits);
    assert_eq!((r.risk, r.key.as_deref()), (ExecRisk::Safe, Some("echo")));
    for over in [
        format!("{fits}a"),
        format!("echo '{}'", "é".repeat(limit / 2)),
    ] {
        let r = classify_command(&over);
        assert_eq!((r.tier, r.key, r.always_prompt), (RiskTier::T4, None, true));
    }
}

/// Texts that would be slow for a reader that goes back. The limit is far above the time a debug build needs.
#[test]
fn long_texts_are_rated_in_bounded_time() {
    let commands = [
        "|sh",
        "x|env ",
        "|& ",
        "rm x ",
        "rm -",
        "a -r ",
        "git ",
        "git clean ",
        "sed s/a/b/ ",
        "\"",
        "'",
        "\\",
        "\\\"",
        "$(",
        "`",
        "(",
        "{ ",
        "<(",
        "bash -c ",
        "eval ",
        "env -u ",
        "X=1 ",
        "| bash -c '",
        "powershell /enc ",
        "rd/s",
        "\n",
        "\nls",
        ";",
        "> /dev/",
        "-",
        "a",
        "env -i bash -c '$(x)' ",
        "ssh bash -c a ",
        "|sh <<< xargs rm ",
        "$(curl  |sh sed  rm x ",
        "timeout 5 sh -c x ",
        "timeout 5 env -i git ",
        "timeout 5 rm --r ",
        "perl -e 'rm' ",
        "sed w/ ",
        "\\( ",
        "rg //a ",
        "git log -S ",
        "sed -e p ",
        "|bun -r ",
        "deno eval -c ",
        "python3 - <<E ",
        "python3 - <<E\n",
        "python3 - <<E\nE\n",
        "node --x v -e 'a' ",
    ];
    let codes = [
        "'",
        "\"",
        "\\'",
        "\"rm\" ",
        "'a' ",
        "`;",
        "\n'ls'",
        "'a',",
        "'env','-i',",
        "'rm','x',",
    ];
    let slow = |what: &str, start: Instant| {
        let took = start.elapsed();
        assert!(took < Duration::from_secs(20), "{what:?}: {took:?}");
    };
    for unit in commands {
        let command = format!("x {}x", unit.repeat(65_000 / unit.len()));
        let start = Instant::now();
        classify_command(&command);
        slow(unit, start);
    }
    for unit in codes {
        let code = unit.repeat(65_000 / unit.len());
        let start = Instant::now();
        classify_eval(&code);
        slow(unit, start);
    }
}

/// `diff/starts.ts` has the original's answers.
#[test]
fn a_tool_that_starts_a_program_is_rated_as_the_original_rates_it() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/starts.json")).expect("JSON");
    let cases = cases.as_array().expect("a list");
    assert!(cases.len() > 15, "all of them");
    for case in cases {
        let tool = case["tool"].as_str().expect("a name");
        let call = serde_json::json!({ "kind": tool, "rawInput": case["input"] });
        let call = Value::parse(&call.to_string()).expect("JSON");
        let ours = classify_exec_ask(&call, tool);
        let theirs = Some(&case["asks"]).filter(|asks| !asks.is_null());
        assert_eq!(ours.is_some(), theirs.is_some(), "{case}");
        let (Some(ours), Some(theirs)) = (ours, theirs) else {
            continue;
        };
        assert_eq!(ours.shown, theirs["shown"], "{case}");
        let cls = &theirs["cls"];
        assert_eq!(ours.cls.tier.as_str(), cls["tier"], "{case}");
        assert_eq!(ours.cls.key, None, "{case}");
        assert_eq!(ours.cls.always_prompt, cls["alwaysPrompt"], "{case}");
        assert_eq!(
            ours.cls.reason,
            cls["reason"].as_str().expect("why"),
            "{case}"
        );
        // This crate also reads the programs in the text of an `sh -c`.
        let mut programs = cls["programs"].as_array().expect("a list").iter();
        let ours = &ours.cls.programs;
        assert!(
            programs.all(|p| ours.iter().any(|o| p == o)),
            "{case}: {ours:?}"
        );
    }
}
