// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The same inputs through the TypeScript rules and the Rust rules.
//!
//! `native/fixtures/lucid-cli/looser.json` holds what the TypeScript launcher decides for each input
//! (`export.ts` writes it). A case where Rust lets through what the TypeScript refuses, or hands omp
//! other arguments than the TypeScript does, counts as looser, and the test fails on the first one.
//! Where Rust refuses or adds what the TypeScript does not, the case counts under a kind, and the kinds
//! are the list in [`STRICTER`]: a kind that is not there fails the test too.
#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};

use lucid_cli::argv::{
    NO_VALUE, SessionArgv, attended, build_rpc_args, build_session_args, engine_wanted,
    foreign_extension_flag,
};
use lucid_cli::policy::{APPENDED_POLICY, EngineKind, cli_master_session};
use lucid_cli::repo::Env;
use lucid_cli::session_args::{
    Chat, Protecting, SessionKind, SessionStart, agent_session, chat_session, lane_session,
    session_args, side_session, terminal_session,
};
use serde_json::Value;

const FIXED: &str = "/opt/lucid";

/// The kinds of case where Rust is stricter than the TypeScript.
const STRICTER: [&str; 3] = [
    // An extension option after a `--` that omp reads as the value of the option before it.
    "session: extension option after a `--` that is an option's value",
    // The user's `--config` where the end of the options is not certain: no session.
    "session: `--config` where the end of the options is not certain",
    // The browser panel's session with anything but `--mode rpc [--resume <id>]`.
    "rpc: an argument the panel's host does not pass",
];

#[derive(Default)]
struct Count {
    looser: Vec<String>,
    stricter: BTreeMap<&'static str, usize>,
    same: usize,
}

impl Count {
    fn looser(&mut self, case: &Value, why: &str) {
        self.looser.push(format!("{why}: {case}"));
    }
    fn stricter(&mut self, kind: usize) {
        *self.stricter.entry(STRICTER[kind]).or_default() += 1;
    }
}

fn list(v: &Value) -> Vec<String> {
    let items = v.as_array().unwrap_or_else(|| panic!("a list: {v}"));
    items
        .iter()
        .map(|x| x.as_str().expect("text").to_owned())
        .collect()
}

fn env(v: &Value) -> Env {
    let pairs = v.as_object().expect("an environment");
    pairs
        .iter()
        .map(|(k, x)| (k.clone(), x.as_str().expect("text").to_owned()))
        .collect()
}

fn all(_: &str) -> bool {
    true
}

/// The policy text as the one word the cases hold for it.
fn short(args: Vec<String>) -> Vec<String> {
    args.into_iter()
        .map(|a| {
            if a == APPENDED_POLICY {
                "<appended policy>".to_owned()
            } else {
                a
            }
        })
        .collect()
}

/// What omp's own parser reads out of the arguments Rust built (`export.ts`): `g`, LUCID's settings are
/// the last; `u`, omp ends with a usage error; `f`, code of the user's; `s`, a settings file of the
/// user's is the last. The reading is looked up by the arguments themselves: the user's arguments as
/// they are, or with LUCID's settings once more before one of them. `None`: arguments of another shape.
fn omps_reading(case: &Value, head: &[String], rest: &[String], args: &[String]) -> Option<u8> {
    let own = &head[head.len() - 4..head.len() - 2];
    let omp = &case["omp"];
    if args == [head, rest].concat() {
        return omp["plain"].as_str()?.bytes().next();
    }
    let at = (0..=rest.len()).find(|&i| args == [head, &rest[..i], own, &rest[i..]].concat())?;
    omp["own_at"].as_str()?.as_bytes().get(at).copied()
}

/// A start of the session in a terminal, as the program runs it: the refusal of an extension option,
/// then `lucid`'s own flags, then the arguments.
fn session_argv(case: &Value, head: &[String], count: &mut Count) {
    let passthru = list(&case["passthru"]);
    let refused = foreign_extension_flag(&passthru);
    if let Some(flag) = case["refused"].as_str() {
        match refused {
            Some(named) if named == flag => count.same += 1,
            Some(_) => count.looser(case, "another option is named"),
            None => count.looser(case, "Rust starts what the TypeScript refuses"),
        }
        return;
    }
    if refused.is_some() {
        return count.stricter(0);
    }
    let none = Env::new();
    let (_, rest) = attended(&none, &passthru);
    let (_, rest) = engine_wanted(&none, &rest);
    let o = SessionArgv {
        repo: FIXED,
        welcome: true,
        passthru: &rest,
        engine: None,
    };
    let args = match build_session_args(&o, &all) {
        Ok(args) => short(args),
        Err(refusal) if refusal.exit_code() == 2 => return count.stricter(1),
        Err(_) => {
            return count.looser(
                case,
                "Rust refuses for a reason the TypeScript does not have",
            );
        }
    };
    match omps_reading(case, head, &rest, &args) {
        Some(b'f') => count.looser(case, "omp reads code of the user's in Rust's arguments"),
        Some(b's') => count.looser(case, "omp reads a settings file after LUCID's"),
        Some(b'g' | b'u') if args == [head, &list(&case["tail"])].concat() => count.same += 1,
        _ => count.looser(case, "Rust hands omp other arguments"),
    }
}

fn rpc(case: &Value, count: &mut Count) {
    let may_start = case["rust_must"].as_str() == Some("any");
    match build_rpc_args(FIXED, &list(&case["passthru"]), &all).map(short) {
        Err(_) => count.stricter(2),
        Ok(_) if !may_start => count.looser(case, "Rust starts what it has to refuse"),
        Ok(args) if args == list(&case["args"]) => count.same += 1,
        Ok(_) => count.looser(case, "Rust hands omp other arguments"),
    }
}

/// One of `lucid`'s own flags. A yes (attended, or attached to an engine) lets more through than a no.
fn own_flag(
    case: &Value,
    answer: &str,
    rule: fn(&Env, &[String]) -> (bool, Vec<String>),
    count: &mut Count,
) {
    let (got, rest) = rule(&env(&case["env"]), &list(&case["passthru"]));
    let want = case[answer].as_bool().expect("an answer");
    if got == want && rest == list(&case["rest"]) {
        count.same += 1;
    } else if got && !want {
        count.looser(case, "Rust says yes where the TypeScript says no");
    } else {
        // No such kind is listed: an answer of no where the TypeScript says yes, or other arguments.
        count.looser(case, "Rust answers differently");
    }
}

fn kind(name: &str) -> SessionKind {
    match name {
        "chat" => chat_session(Chat { code_graph: false }),
        "chat_code_graph" => chat_session(Chat { code_graph: true }),
        "lane" => lane_session(),
        "side" => side_session(),
        "terminal" => terminal_session(),
        "agent" => agent_session(),
        other => panic!("a kind of session this test does not know: {other}"),
    }
}

fn session(case: &Value, count: &mut Count) {
    let kind = kind(case["kind"].as_str().expect("a kind"));
    let missing = list(&case["missing"]);
    let tools = (!case["agentTools"].is_null()).then(|| list(&case["agentTools"]));
    let tools: Option<Vec<&str>> = tools
        .as_ref()
        .map(|t| t.iter().map(String::as_str).collect());
    let configs = list(&case["configs"]);
    let got = session_args(
        &SessionStart {
            repo: FIXED,
            protects: &kind.protects,
            convenience: &kind.convenience,
            agent_tools: tools.as_deref(),
            configs: &configs,
        },
        &|path| {
            !missing
                .iter()
                .any(|gone| path.ends_with(&format!("/{gone}")))
        },
    );
    match (case["refused"].as_str(), got) {
        (Some(text), Err(refusal)) if refusal.to_string() == text => count.same += 1,
        (Some(_), Err(_)) => count.looser(case, "Rust refuses with other words"),
        (Some(_), Ok(_)) => count.looser(case, "Rust starts what the TypeScript refuses"),
        (None, Ok(args)) if args == list(&case["args"]) => count.same += 1,
        (None, Ok(_)) => count.looser(case, "Rust hands omp other arguments"),
        (None, Err(_)) => count.looser(
            case,
            "Rust refuses for a reason the TypeScript does not have",
        ),
    }
}

fn master(case: &Value, count: &mut Count) {
    let flag = |name: &str| case[name].as_bool().expect("a flag");
    let got = cli_master_session(EngineKind {
        window: flag("hasMain"),
        creator: flag("creator"),
        code_graph: flag("codeGraph"),
    })
    .session;
    let protects: Vec<&str> = got.protects.iter().map(|p| Protecting::name(*p)).collect();
    if protects == list(&case["protects"]) && got.convenience == list(&case["convenience"]) {
        count.same += 1;
    } else {
        count.looser(case, "Rust loads other extensions");
    }
}

#[test]
fn rust_lets_nothing_through_that_the_typescript_refuses() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/lucid-cli/looser.json"
    );
    let text = std::fs::read_to_string(path).expect("looser.json");
    let golden: Value = serde_json::from_str(&text).expect("looser.json");
    let cases = |name: &str| golden[name].as_array().expect("cases").clone();
    let head = list(&golden["session_head"]);
    let mut count = Count::default();

    // The options that end at a `--` are omp's own list, so a newer omp with another list fails here.
    let omps: BTreeSet<String> = list(&golden["omp_no_value"]).into_iter().collect();
    let ours: BTreeSet<String> = NO_VALUE.iter().map(|f| (*f).to_owned()).collect();
    assert_eq!(ours, omps, "omp's options without a value changed");

    for case in cases("session_argv") {
        session_argv(&case, &head, &mut count);
    }
    for case in cases("rpc") {
        rpc(&case, &mut count);
    }
    for case in cases("attended") {
        own_flag(&case, "attended", attended, &mut count);
    }
    for case in cases("engine") {
        own_flag(&case, "wanted", engine_wanted, &mut count);
    }
    for case in cases("session") {
        session(&case, &mut count);
    }
    for case in cases("master") {
        master(&case, &mut count);
    }

    let total: usize = count.same + count.looser.len() + count.stricter.values().sum::<usize>();
    println!(
        "cases={total} same={} looser={} stricter={} kinds {:?}",
        count.same,
        count.looser.len(),
        count.stricter.len(),
        count.stricter
    );
    assert!(total > 1000, "the case list shrank: {total}");
    assert!(
        count.looser.is_empty(),
        "looser={}\n{}",
        count.looser.len(),
        count.looser.join("\n")
    );
    // Every kind in the list occurs, so the list in the pull request stays true.
    let seen: BTreeSet<&str> = count.stricter.keys().copied().collect();
    assert_eq!(seen, BTreeSet::from(STRICTER));
}
