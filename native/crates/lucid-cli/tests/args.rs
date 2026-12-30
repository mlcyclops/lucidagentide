// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The arguments, policy texts and refusal words of `lucid` against the TypeScript they are ported from:
//! the files `native/fixtures/lucid-cli/export.ts` wrote from the TypeScript's own builders, and the
//! TypeScript sources of this checkout, read as text.

use std::collections::BTreeSet;

use lucid_cli::policy::{
    APPENDED_POLICY, MASTER_APPENDED_POLICY, MASTER_ENGINE_ENV, NEEDS_CREATOR, NEEDS_WINDOW,
    NEVER_IN_A_TERMINAL,
};
use lucid_cli::refusal::{LABELS, UNPRINTED, Why, part_label, protection_refusal};
use serde_json::Value;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

fn source(path: &str) -> String {
    std::fs::read_to_string(format!("{REPO}/{path}")).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn fixture(name: &str) -> Value {
    let text = source(&format!("native/fixtures/lucid-cli/{name}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn text_list(v: &Value) -> Vec<String> {
    let items = v.as_array().expect("a list");
    items
        .iter()
        .map(|x| x.as_str().expect("text").to_owned())
        .collect()
}

/// The value of the template literal that `export const <name> = ` starts in a TypeScript source.
/// `${OTHER}` is looked up with `named`.
fn template(source: &str, name: &str, named: &dyn Fn(&str) -> String) -> String {
    let head = format!("export const {name} = `");
    let from = source
        .find(&head)
        .unwrap_or_else(|| panic!("{name} is not a template literal any more"));
    let mut chars = source[from + head.len()..].chars();
    let mut out = String::new();
    loop {
        match chars
            .next()
            .unwrap_or_else(|| panic!("{name} does not end"))
        {
            '`' => return out,
            '\\' => match chars.next() {
                Some(c @ ('`' | '\\' | '$')) => out.push(c),
                Some('n') => out.push('\n'),
                other => panic!("{name}: an escape this test does not know: {other:?}"),
            },
            '$' if chars.as_str().starts_with('{') => {
                let inner: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                out.push_str(&named(&inner));
            }
            c => out.push(c),
        }
    }
}

/// The text between `from` and the next `to` in a source.
fn between<'a>(source: &'a str, from: &str, to: &str) -> &'a str {
    let rest = source
        .split_once(from)
        .unwrap_or_else(|| panic!("{from} is gone"))
        .1;
    rest.split_once(to).expect("its end").0
}

/// The double-quoted words of a list in a source.
fn quoted(list: &str) -> Vec<&str> {
    list.split('"').skip(1).step_by(2).collect()
}

fn policy_of(name: &str) -> String {
    template(&source("harness/prompt/assembler.ts"), name, &|inner| {
        panic!("{name} holds ${{{inner}}}: it is not a constant text any more")
    })
}

#[test]
fn the_appended_policy_is_the_text_the_typescript_launcher_passes() {
    let launcher = source("harness/launcher/lucid_acp.ts");
    assert_eq!(
        APPENDED_POLICY,
        template(&launcher, "APPENDED_POLICY", &policy_of),
        "native/crates/lucid-cli/policy/appended.txt differs from harness/prompt/assembler.ts: run native/fixtures/lucid-cli/export.ts"
    );
}

#[test]
fn the_master_policy_is_the_text_the_desktop_chat_passes() {
    let master = source("desktop/master_extensions.ts");
    assert_eq!(
        MASTER_APPENDED_POLICY,
        template(&master, "MASTER_APPENDED_POLICY", &policy_of),
        "native/crates/lucid-cli/policy/master.txt differs from harness/prompt/assembler.ts: run native/fixtures/lucid-cli/export.ts"
    );
}

#[test]
fn the_lists_of_the_attached_session_are_those_of_master_extensions() {
    let master = source("desktop/master_extensions.ts");
    assert_eq!(
        quoted(between(
            &master,
            "MASTER_ENGINE_ENV: readonly string[] = [",
            "]"
        )),
        MASTER_ENGINE_ENV
    );
    assert_eq!(
        quoted(between(&master, "const NEEDS_MAIN = [", "]")),
        NEEDS_WINDOW
    );
    assert_eq!(
        quoted(between(&master, "const NEEDS_CREATOR = [", "]")),
        NEEDS_CREATOR
    );
    let excluded: Vec<&str> = between(
        &master,
        "TUI_EXCLUDED: Readonly<Record<string, string>> = {",
        "};",
    )
    .lines()
    .filter_map(|l| Some(l.split_once(':')?.0.trim()))
    .collect();
    assert_eq!(excluded, NEVER_IN_A_TERMINAL);
}

// `desktop/master_extensions.test.ts`: "MASTER_ENGINE_ENV is exactly the LUCID_* variables dev.ts sets for
// the master child".
#[test]
fn the_engine_variables_are_the_ones_the_engine_sets_for_its_chat() {
    let dev = source("desktop/dev.ts");
    let mut set = BTreeSet::new();
    for rest in dev.split("process.env.").skip(1) {
        let end = rest
            .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
            .unwrap_or(rest.len());
        if rest.starts_with("LUCID_") && rest[end..].starts_with(" = ") {
            set.insert(&rest[..end]);
        }
    }
    // The engine's own handshake nonce, not a child's.
    set.remove("LUCID_ENGINE_NONCE");
    assert_eq!(set, BTreeSet::from(MASTER_ENGINE_ENV));
}

#[test]
fn the_refusal_words_are_the_typescripts() {
    let golden = fixture("refusal.json");
    let ranges: Vec<(u32, u32)> = text_list(&golden["unprinted"])
        .iter()
        .map(|r| {
            let (from, to) = r.split_once('-').expect("a range");
            let hex = |s: &str| u32::from_str_radix(s, 16).expect("hex");
            (hex(from), hex(to))
        })
        .collect();
    assert_eq!(ranges, UNPRINTED);

    let labels = golden["labels"].as_array().expect("labels");
    assert_eq!(labels.len(), LABELS.len());
    for (pair, (name, _)) in labels.iter().zip(LABELS) {
        let pair = text_list(pair);
        assert_eq!(pair[0], name);
        assert_eq!(part_label(name), pair[1]);
    }

    let refusals = golden["refusals"].as_array().expect("refusals");
    assert_eq!(refusals.len(), 7);
    for case in refusals {
        let parts = text_list(&case["parts"]);
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let why = match case["why"].as_str() {
            Some("absent") => Why::Absent,
            Some("foreign") => Why::Foreign,
            Some("one of") => Why::OneOf,
            Some("silent") => Why::Silent,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            protection_refusal(&parts, why),
            case["text"].as_str().expect("text"),
            "{parts:?} {why:?}"
        );
    }
}

/// The arguments for omp. The repo is a fixed path that is not on disk, so these read no folder; paths
/// are joined with the platform's separator, so they are compared where it is `/`.
#[cfg(unix)]
mod argv {
    use lucid_cli::argv::{
        AcpArgv, SessionArgv, build_acp_args, build_rpc_args, build_session_args,
    };
    use lucid_cli::policy::{EngineKind, cli_master_session};
    use lucid_cli::session_args::{SessionKind, on_disk};

    use super::{REPO, fixture, source, text_list};

    const FIXED: &str = "/opt/lucid";

    fn all(_: &str) -> bool {
        true
    }
    fn list(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }
    const WELCOME: SessionArgv<'static> = SessionArgv {
        repo: FIXED,
        welcome: true,
        passthru: &[],
        engine: None,
    };
    fn session(
        o: &SessionArgv<'_>,
        passthru: &[&str],
        exists: &dyn Fn(&str) -> bool,
    ) -> Vec<String> {
        let passthru = list(passthru);
        build_session_args(
            &SessionArgv {
                passthru: &passthru,
                ..*o
            },
            exists,
        )
        .expect("starts")
    }
    fn engine(window: u8, creator: u8, code_graph: u8) -> SessionKind {
        cli_master_session(EngineKind {
            window: window == 1,
            creator: creator == 1,
            code_graph: code_graph == 1,
        })
        .session
    }

    #[test]
    fn every_mode_hands_omp_the_arguments_the_typescript_launcher_builds() {
        let golden = fixture("argv.json");
        let prompt = ["--model", "haiku", "-p", "hi"];
        let headless = engine(0, 0, 0);
        let window = engine(1, 1, 1);
        let own_config = ["--config", "/mine.yml", "--", "--config is a word here"];
        let rpc = list(&["--mode", "rpc", "--resume", "s1"]);
        let acp = AcpArgv {
            repo: FIXED,
            isolate: false,
        };
        let with = |engine| SessionArgv {
            engine: Some(engine),
            ..WELCOME
        };
        let plain = SessionArgv {
            welcome: false,
            ..WELCOME
        };
        let built = [
            ("session", session(&WELCOME, &prompt, &all)),
            (
                "session_attached_headless",
                session(&with(&headless), &prompt, &all),
            ),
            (
                "session_attached_window",
                session(&with(&window), &prompt, &all),
            ),
            ("session_own_config", session(&plain, &own_config, &all)),
            ("acp", build_acp_args(&acp, &all).expect("starts")),
            (
                "acp_isolate",
                build_acp_args(
                    &AcpArgv {
                        isolate: true,
                        ..acp
                    },
                    &all,
                )
                .expect("starts"),
            ),
            ("rpc", build_rpc_args(FIXED, &rpc, &all).expect("starts")),
        ];
        assert_eq!(golden.as_object().expect("modes").len(), built.len());
        for (mode, args) in built {
            assert_eq!(args, text_list(&golden[mode]), "{mode}");
        }
    }

    /// The settings files of a session in this checkout, with what is on disk.
    fn configs(engine: Option<&SessionKind>) -> Vec<String> {
        let o = SessionArgv {
            repo: REPO,
            engine,
            ..WELCOME
        };
        let args = session(&o, &[], &on_disk);
        args.windows(2)
            .filter(|w| w[0] == "--config")
            .map(|w| w[1].clone())
            .collect()
    }

    /// The keys of a settings file with their depth, without comments and values.
    fn keys(path: &str) -> Vec<(usize, String)> {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        text.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| {
                let key = l.split_once(':')?.0;
                Some((key.len() - key.trim_start().len(), key.trim().to_owned()))
            })
            .collect()
    }

    // `tui_cache_bytes.test.ts` C1: "cache_config.yml is on the tui argv, acp_config.yml ... not, and the
    // merged cache keys are off", and "an unattached lucid tui gets no approval, tools.commands, edit.mode,
    // task.isolation or ask setting from any --config".
    #[test]
    fn a_session_without_an_engine_has_the_cache_settings_and_no_other() {
        let files = configs(None);
        let names: Vec<&str> = files.iter().filter_map(|f| f.rsplit('/').next()).collect();
        assert_eq!(
            names,
            [
                "cache_config.yml",
                "lucid_cli.config.yml",
                "session_config.yml"
            ]
        );
        let cache = source("harness/omp/cache_config.yml");
        for off in ["  idleEnabled: false", "    cacheKeepalive: false"] {
            assert!(cache.lines().any(|l| l == off), "{off}");
        }
        // No later file sets a key of the cache settings again.
        for later in &files[1..] {
            for (depth, key) in keys(later) {
                assert!(
                    depth > 0 || !["compaction", "providers"].contains(&key.as_str()),
                    "{later}: {key}"
                );
            }
        }
        // Every file but the session settings: no approval, command, edit, isolation or ask setting.
        for overlay in &files[..files.len() - 1] {
            for (depth, key) in keys(overlay) {
                let top = ["tools", "edit", "task", "ask"].contains(&key.as_str());
                assert!(depth > 0 || !top, "{overlay}: {key}");
                assert!(!key.to_lowercase().contains("approv"), "{overlay}: {key}");
            }
        }
    }

    // Ruling 4: "with browser_extension.ts on the argv, every browser approval the GUI has is prompt", and
    // "without browser_extension.ts the attached argv has no approval keys".
    #[test]
    fn an_attached_session_with_the_browser_asks_before_it_opens_one() {
        let with = configs(Some(&engine(1, 0, 0)));
        let approval = with
            .iter()
            .find(|f| f.ends_with("/browser_approval.yml"))
            .expect("the browser approval");
        assert_eq!(
            keys(approval),
            [
                (0, "tools".to_owned()),
                (2, "approval".to_owned()),
                (4, "browser_open".to_owned())
            ]
        );
        assert!(
            source("harness/omp/browser_approval.yml")
                .lines()
                .any(|l| l == "    browser_open: prompt")
        );
        let without = configs(Some(&engine(0, 0, 0)));
        assert!(!without.iter().any(|f| f.ends_with("/browser_approval.yml")));
        assert_eq!(without, configs(None));
    }

    // C3: the settings files a start names are files of the checkout, the same bytes at every start.
    #[test]
    fn every_settings_file_is_a_file_of_the_checkout() {
        for file in configs(Some(&engine(1, 1, 1))) {
            assert!(file.contains("/harness/omp/"), "{file}");
            assert!(on_disk(&file), "{file}");
        }
    }
}

/// The words of a list in `omp_start.ts`: strings, `...NAME` of another list, and `graph` for the code
/// graph tools.
fn session_list(source: &str, expression: &str, graph: &[&str]) -> Vec<String> {
    let Some(inner) = expression.trim().strip_prefix('[') else {
        let name = expression.trim();
        let (_, rest) = source
            .split_once(&format!("\nconst {name}"))
            .unwrap_or_else(|| panic!("{name} is gone"));
        let value = rest.split_once('=').expect("a value").1;
        let list = value.split_once(';').expect("its end").0;
        return session_list(source, list.trim_end_matches(" as const"), graph);
    };
    let inner = inner.strip_suffix(']').expect("the end of a list");
    let mut out = Vec::new();
    for item in inner.split(',').map(str::trim).filter(|i| !i.is_empty()) {
        if item == r#"...(o.codeGraph ? ["codegraph_extension"] : [])"# {
            out.extend(graph.iter().map(|w| (*w).to_owned()));
        } else if let Some(name) = item.strip_prefix("...") {
            out.extend(session_list(source, name, graph));
        } else {
            let word = item.strip_prefix('"').and_then(|w| w.strip_suffix('"'));
            out.push(
                word.unwrap_or_else(|| panic!("not a word: {item}"))
                    .to_owned(),
            );
        }
    }
    out
}

#[test]
fn the_session_kinds_are_those_of_omp_start() {
    use lucid_cli::session_args::{
        Chat, Protecting, SessionKind, SessionStart, agent_session, chat_session, lane_session,
        session_args, side_session, terminal_session,
    };
    let start = source("harness/launcher/omp_start.ts");
    let chat = between(&start, "export function chatSession(", "\n  };");
    let block = |name: &str| between(&start, &format!("const {name}: Kind = {{"), "};").to_owned();
    let none: &[&str] = &[];
    let with: &[&str] = &["codegraph_extension"];
    let kinds: [(String, &[&str], SessionKind); 6] = [
        (
            chat.to_owned(),
            none,
            chat_session(Chat { code_graph: false }),
        ),
        (
            chat.to_owned(),
            with,
            chat_session(Chat { code_graph: true }),
        ),
        (block("LANE_SESSION"), none, lane_session()),
        (block("SIDE_SESSION"), none, side_session()),
        (block("TERMINAL_SESSION"), none, terminal_session()),
        (block("AGENT_SESSION"), none, agent_session()),
    ];
    assert_eq!(
        start.matches(": Kind = {").count(),
        4,
        "another kind of session"
    );
    assert_eq!(
        start.matches("): Kind {").count(),
        1,
        "another kind of session"
    );
    for (text, graph, kind) in kinds {
        let (protects, convenience) = text
            .split_once("protects:")
            .and_then(|(_, rest)| rest.split_once("convenience:"))
            .expect("protects and convenience");
        let protects = session_list(&start, protects.trim().trim_end_matches(','), graph);
        let convenience = convenience.trim().trim_end_matches('}').trim();
        let convenience = session_list(&start, convenience.trim_end_matches(','), graph);
        let ours: Vec<&str> = kind.protects.iter().map(|p| Protecting::name(*p)).collect();
        assert_eq!(protects, ours);
        assert_eq!(convenience, kind.convenience);
    }

    // The order the files register in: `BEFORE`, the loader, the redaction, the guard.
    let mut order = session_list(&start, "BEFORE", none);
    order.extend(
        [
            "convenience_extensions",
            "vault_redact_extension",
            "session_guard_extension",
        ]
        .map(str::to_owned),
    );
    let trusted = between(&start, "const trusted = [", "\n  ];");
    assert_eq!(
        quoted(trusted),
        [
            "security_extension",
            "convenience_extensions",
            "vault_redact_extension",
            "vault_redact_extension",
            "session_guard_extension",
        ]
    );
    let every = [
        Protecting::McpResultGate,
        Protecting::Checkin,
        Protecting::CommitGate,
        Protecting::AgentTools,
        Protecting::VaultRedact,
    ];
    let args = session_args(
        &SessionStart {
            repo: "/r",
            protects: &every,
            convenience: &[],
            agent_tools: Some(&["read"]),
            configs: &[],
        },
        &|_| true,
    )
    .expect("starts");
    // Joined with this platform's separator, as Node's `join` does in `omp_start.ts`.
    let omp = lucid_base::repo_root::join_path(&["/r", "harness", "omp"]);
    let files: Vec<&str> = args
        .iter()
        .filter_map(|a| {
            let file = a.strip_prefix(&omp)?;
            file.strip_prefix(std::path::MAIN_SEPARATOR)?
                .strip_suffix(".ts")
        })
        .collect();
    assert_eq!(files, order);
}
