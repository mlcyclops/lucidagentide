// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a start of omp consists of, and what it refuses. `tests/short_answers.rs` has the folder
//! and the sandbox, `tests/omp_real.rs` the real omp.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use lucid_models::acp::{Handlers, RequestOpts};
use lucid_models::omp_start::*;
use serde_json::{Value, json};

use omp::{OVERLAYS, bun, package, repo, text};

#[path = "support/omp.rs"]
mod omp;

struct Bench(PathBuf);

impl Bench {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("lucid-start-rs-{}-{n}", std::process::id()));
        fs::create_dir_all(&root).expect("bench folder");
        let bench = Self(fs::canonicalize(root).expect("bench folder"));
        omp::stand_in(&bench.0, &json!({ "prompts": {} }));
        bench
    }

    fn chat(&self) -> Launch {
        omp::launch(&self.0, chat(&[]))
    }

    fn write(&self, file: &str, content: &str) -> PathBuf {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        fs::write(&path, content).expect("file");
        path
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn chat(secrets: &[(&str, &str)]) -> Session {
    Session::Chat {
        instructions: "--help is no option here".into(),
        code_graph: false,
        secrets: map(secrets),
    }
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    pairs.iter().map(owned).collect()
}

fn no_sandbox() -> Sandbox {
    Sandbox::Unavailable {
        reason: "no sandbox backend exists for this test".into(),
        isolation: Isolation::NotRequired,
    }
}

/// The variables, when they are all omp gets.
fn variables(launch: &Launch) -> Result<BTreeMap<String, String>, LaunchError> {
    let start = launch.check()?;
    let all = start.spawn().env.iter().cloned();
    Ok(all.filter(|_| !start.spawn().inherit_env).collect())
}

/// The parts, the settings files by their names, and the last argument.
fn asked(launch: &Launch) -> (String, Vec<String>, String) {
    let args = launch.check().expect("complete").spawn().args.clone();
    let after = |flag: &str| -> Vec<&String> {
        let pairs = args.windows(2).filter(|pair| pair[0] == flag);
        pairs.map(|pair| &pair[1]).collect()
    };
    let loader = text(&repo().join("harness/omp/native_session.ts"));
    assert_eq!(after("--trusted-extension"), [&loader], "one, by its path");
    let other = args.iter().any(|a| a == "-e" || a == "--extension");
    assert!(!other, "{args:?}");
    let config = after("--config").into_iter().map(|path| {
        let name = Path::new(path).file_name().expect("a file");
        name.to_str().expect("UTF-8").to_owned()
    });
    let parts = args.iter().find_map(|a| a.strip_prefix("--lucid-parts="));
    (
        parts.expect("the parts").to_owned(),
        config.collect(),
        args.last().expect("arguments").clone(),
    )
}

#[test]
fn each_kind_of_session_names_its_parts_and_settings() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    let (parts, config, last) = asked(&launch);
    assert_eq!(
        parts,
        "security_extension!,mcp_result_gate!,asksage_extension,azure_entra_extension,\
         preview_extension,knowledge_extension,artifact_tools_extension,agent_builder_extension,\
         slash_command_extension,fleet_extension,sandbox_grant_extension,interject_extension,\
         checkin_extension!,commit_gate_extension!,browser_extension,secret_intake_extension,\
         design_extension,drift_extension,openfilm_extension,img2threejs_extension,\
         tool_meta_extension,judgment_extension,stream_beat_extension,usage_capture_extension,\
         vault_redact_extension!"
    );
    let with = |more: &[&str]| -> Vec<String> {
        let names = ["acp_config.yml"].iter().chain(&OVERLAYS).chain(more);
        names.map(ToString::to_string).collect()
    };
    assert_eq!(config, with(&["bash-rules.json", "native_session.yml"]));
    assert_eq!(last, "--append-system-prompt=--help is no option here");

    launch.models = Models::Managed;
    let last_three = [
        "native_managed_models.yml",
        "bash-rules.json",
        "native_session.yml",
    ];
    assert_eq!(asked(&launch).1, with(&last_three));
    if let Session::Chat { code_graph, .. } = &mut launch.session {
        *code_graph = true;
    }
    assert!(asked(&launch).0.contains(",codegraph_extension,"));

    launch.session = Session::ShortAnswer;
    let (parts, config, last) = asked(&launch);
    assert_eq!(
        parts,
        "security_extension!,refuse_tools_extension!,asksage_extension!,azure_entra_extension!,\
         vault_redact_extension!"
    );
    let last_three = [
        "native_managed_models.yml",
        "native_short_answer.yml",
        "native_session.yml",
    ];
    assert_eq!(config, with(&last_three));
    assert_eq!(last, "--tools=");
}

#[test]
fn a_chat_starts_only_with_every_part_it_needs() {
    let bench = Bench::new();
    let root = bench.0.join("install");
    let mut launch = bench.chat();
    launch.models = Models::Managed;
    launch.base.repo.root = text(&root);
    let needed = [
        "mcp_result_gate.ts",
        "checkin_extension.ts",
        "commit_gate_extension.ts",
        "vault_redact_extension.ts",
        "native_session.ts",
        "native_session.yml",
        "native_managed_models.yml",
        "acp_config.yml",
        "start_preload.ts",
        "dotenv_read.ts",
        "omp_bun",
        "empty_bunfig.toml",
        "empty_tsconfig.json",
    ]
    .map(|name| root.join("harness/omp").join(name));
    bench.write("install/harness/omp/security_extension.ts", "");
    bench.write("install/scanner-sidecar/server.py", "");
    let source = |file: &Path| {
        repo()
            .join("harness/omp")
            .join(file.file_name().expect("name"))
    };
    for file in &needed {
        fs::copy(source(file), file).expect("copy");
    }
    // Every other part may be absent.
    assert_eq!(
        asked_parts(&launch),
        "security_extension!,mcp_result_gate!,checkin_extension!,commit_gate_extension!,\
         vault_redact_extension!"
    );
    for file in &needed {
        fs::remove_file(file).expect("remove");
        let refused = launch.check().expect_err("refused");
        assert_eq!(refused, LaunchError::Missing(file.clone()));
        fs::copy(source(file), file).expect("copy");
    }
    let program = root.join("harness/omp/omp_bun");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o644);
    fs::set_permissions(program, mode).expect("chmod");
    let refused = launch.check().expect_err("refused").to_string();
    assert!(refused.contains("omp_bun may not be executed"), "{refused}");
}

fn asked_parts(launch: &Launch) -> String {
    let start = launch.check().expect("complete");
    let mut args = start.spawn().args.iter();
    let parts = args.find_map(|a| a.strip_prefix("--lucid-parts="));
    parts.expect("the parts").to_owned()
}

#[test]
fn omp_gets_the_variables_on_the_list_and_no_others() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    let home = launch.base.environment.user["HOME"].clone();
    launch.base.environment.user.extend(map(&[
        ("LC_ALL", "C"),
        ("TZ", "Europe/Berlin"),
        ("ANTHROPIC_API_KEY", "of-the-shell"),
        ("AZURE_OPENAI_BASE_URL", "https://a.example"),
        ("BUN_OPTIONS", "--preload x"),
        ("NODE_OPTIONS", "--require x"),
        ("LD_PRELOAD", "x"),
        ("PI_CONFIG_FILES", "x"),
        ("LUCID_MAIN_TOKEN", "x"),
        ("LUCID_MODEL", "x"),
        ("SOMETHING_ELSE", "x"),
    ]));
    launch.base.environment.keys = map(&[("ANTHROPIC_API_KEY", "of-the-vault")]);
    launch.base.environment.lucid = map(&[("LUCID_DEV_URL", "http://127.0.0.1:1")]);
    launch.session = chat(&[("MY_TOKEN", "s")]);
    launch.redact = Redact::Names(vec!["OTHER".into()]);
    let mut env = variables(&launch).expect("complete");
    let scanner = (
        env.remove("LUCID_SCANNER_DIR"),
        env.remove("SCANNER_PYTHON"),
    );
    assert_eq!(scanner.0, Some(text(&repo().join("scanner-sidecar"))));
    let python = scanner.1.expect("a Python");
    assert!(Path::new(&python).is_absolute() && Path::new(&python).is_file());
    let wanted = map(&[
        ("ANTHROPIC_API_KEY", "of-the-vault"),
        ("AZURE_OPENAI_BASE_URL", "https://a.example"),
        ("HOME", &home),
        ("LC_ALL", "C"),
        ("LUCID_DEV_URL", "http://127.0.0.1:1"),
        ("LUCID_IDENTITY", "<host>"),
        ("LUCID_IDENTITY_SOURCE", "workstation"),
        ("LUCID_JUDGE_BANS", ""),
        ("LUCID_JUDGE_LOCAL_PROVIDERS", ""),
        ("LUCID_MODEL", "p/chat"),
        ("LUCID_REPO", &launch.workspace),
        (
            "LUCID_VAULT_REDACT_NAMES",
            "ANTHROPIC_API_KEY,MY_TOKEN,OTHER",
        ),
        ("MY_TOKEN", "s"),
        ("OMP_PROFILE", "default"),
        ("PATH", &launch.base.environment.user["PATH"]),
        ("PI_CODING_AGENT_DIR", &format!("{home}/.omp/agent")),
        ("PI_CONFIG_DIR", ".omp"),
        ("TZ", "Europe/Berlin"),
    ]);
    assert_eq!(env, wanted);
    // Names, never values.
    let shown = format!("{launch:?}");
    assert!(
        !shown.contains("of-the-vault") && !shown.contains("of-the-shell"),
        "{shown}"
    );
}

#[test]
fn a_running_omp_has_nothing_of_the_engines_own_environment() {
    let bench = Bench::new();
    let start = bench.chat().check().expect("complete");
    let folder = start.spawn().cwd.clone();
    let mut given: Vec<_> = start
        .spawn()
        .env
        .iter()
        .map(|(name, _)| name.clone())
        .collect();
    let ready = start.contain(no_sandbox()).expect("may run");
    let omp = ready.connect(Handlers::default(), None);
    assert!(folder.is_dir());
    omp.client().start();
    let limit = RequestOpts {
        timeout: Some(Duration::from_secs(30)),
        signal: None,
    };
    let asked = omp.client().request("initialize", Some(json!({})), limit);
    asked.wait().expect("an answer");
    let seen = fs::read_to_string(bench.0.join("variables")).expect("seen");
    let seen: BTreeMap<String, String> = serde_json::from_str(&seen).expect("variables");
    given.extend(["LUCID_OMP_BUN", "LUCID_OMP_SCRIPT"].map(String::from)); // start_preload.ts
    let other: Vec<_> = seen.keys().filter(|name| !given.contains(*name)).collect();
    assert!(other.is_empty(), "{other:?}");
    assert!(seen.contains_key("PI_CONFIG_DIR"));
    assert!(omp.client().stop());
    drop(omp);
    assert!(!folder.exists(), "the folder goes with its omp");
}

#[test]
fn a_name_the_vault_reserves_or_the_engine_keeps_refuses_the_start() {
    let bench = Bench::new();
    let refused = |change: &dyn Fn(&mut Launch), name: &str| {
        let mut launch = bench.chat();
        launch.redact = Redact::Names(vec!["OTHER".into()]);
        change(&mut launch);
        let error = launch.check().expect_err(name);
        assert!(
            matches!(&error, LaunchError::Environment(why) if why.contains(name)),
            "{error}"
        );
    };
    for name in [
        "NODE_OPTIONS",
        "PATH",
        "HTTPS_PROXY",
        "LUCID_MODEL",
        "no name",
    ] {
        let one = map(&[(name, "x")]);
        refused(&|l| l.base.environment.keys = one.clone(), name);
        refused(&|l| l.session = chat(&[(name, "x")]), name);
    }
    // A provider's address belongs to Settings, not to a workspace.
    refused(
        &|l| l.session = chat(&[("AZURE_OPENAI_BASE_URL", "x")]),
        "AZURE_OPENAI_BASE_URL",
    );
    for name in [
        "LUCID_MAIN_TOKEN",
        "LUCID_VAULT_MAIN_TOKEN",
        "LUCID_ENGINE_HANDOFF",
        "LUCID_SCANNER_DIR",
        "LUCID_VAULT_REDACT_NAMES",
        "PATH",
    ] {
        refused(&|l| l.base.environment.lucid = map(&[(name, "x")]), name);
    }
    refused(&|l| drop(l.base.environment.user.remove("HOME")), "HOME");
    refused(
        &|l| l.base.environment.user.extend(map(&[("HOME", "home")])),
        "HOME",
    );
}

#[test]
fn a_secret_that_is_handed_over_is_always_hidden() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    let nothing = launch.redact.clone();
    let hidden =
        |launch: &Launch| variables(launch).map(|env| env["LUCID_VAULT_REDACT_NAMES"].clone());
    assert_eq!(hidden(&launch).as_deref(), Ok(""));
    launch.session = chat(&[("MY_TOKEN", "s")]);
    assert_eq!(hidden(&launch), Err(LaunchError::RedactNotStated));
    launch.session = chat(&[]);
    launch.base.environment.keys = map(&[("GROQ_API_KEY", "k")]);
    assert_eq!(hidden(&launch), Err(LaunchError::RedactNotStated));
    launch.redact = Redact::Names(vec!["A".into()]);
    assert_eq!(hidden(&launch).as_deref(), Ok("A,GROQ_API_KEY"));
    // A setting of a provider is no secret.
    launch.base.environment.keys = map(&[("AZURE_OPENAI_AUTH_MODE", "entra")]);
    launch.redact = nothing;
    assert_eq!(hidden(&launch).as_deref(), Ok(""));
}

#[test]
fn a_proxy_never_stands_between_omp_and_this_machine() {
    let bench = Bench::new();
    let direct = |user: &[(&str, &str)]| {
        let mut launch = bench.chat();
        launch.base.environment.user.extend(map(user));
        let env = variables(&launch).expect("complete");
        (env.get("NO_PROXY").cloned(), env.get("no_proxy").cloned())
    };
    assert_eq!(direct(&[]), (None, None));
    assert_eq!(direct(&[("HTTP_PROXY", "")]), (None, None));
    let local = "127.0.0.1,localhost,::1".to_owned();
    for name in ["HTTP_PROXY", "https_proxy", "ALL_PROXY"] {
        let both = (Some(local.clone()), Some(local.clone()));
        assert_eq!(direct(&[(name, "http://p")]), both, "{name}");
    }
    let own = [
        ("all_proxy", "p"),
        ("NO_PROXY", "a.example, localhost"),
        ("no_proxy", "b.example"),
    ];
    let both = Some("a.example,localhost,b.example,127.0.0.1,::1".to_owned());
    assert_eq!(direct(&own), (both.clone(), both));
}

#[test]
fn the_folders_of_omp_are_the_ones_the_user_set() {
    let bench = Bench::new();
    let home = text(&bench.0.join("home"));
    let folders = |user: &[(&str, &str)]| {
        let mut launch = bench.chat();
        launch.base.environment.user.extend(map(user));
        let env = variables(&launch).expect("complete");
        ["PI_CONFIG_DIR", "PI_CODING_AGENT_DIR", "OMP_PROFILE"].map(|name| env[name].clone())
    };
    let default = folders(&[]);
    assert_eq!(
        default,
        [
            ".omp".into(),
            format!("{home}/.omp/agent"),
            "default".into()
        ]
    );
    // An empty value would leave it to a file.
    let empty = [
        ("PI_CONFIG_DIR", ""),
        ("PI_CODING_AGENT_DIR", ""),
        ("OMP_PROFILE", " "),
    ];
    assert_eq!(folders(&empty), default);
    bench.write(
        "home/.env",
        "export OMP_PROFILE=home\nPI_CONFIG_DIR='.mine'\nBASE=/b\n",
    );
    assert_eq!(
        folders(&[]),
        [".mine".into(), format!("{home}/.mine/agent"), "home".into()]
    );
    bench.write(
        "home/.omp/agent/.env",
        "OMP_PROFILE=agent\nPI_CODING_AGENT_DIR=\"${HOME}/x$NONE\"\n",
    );
    assert_eq!(
        folders(&[]),
        [".mine".into(), format!("{home}/x"), "agent".into()]
    );
    let set = [
        ("PI_CONFIG_DIR", ".shell"),
        ("PI_CODING_AGENT_DIR", "/shell"),
        ("PI_PROFILE", "shell"),
    ];
    assert_eq!(
        folders(&set),
        [".shell", "/shell", "shell"].map(String::from)
    );
}

#[test]
fn nothing_a_start_relies_on_lies_in_omps_folder() {
    let bench = Bench::new();
    let omp_folder = bench.0.join("home/.omp");
    let refused = |change: &dyn Fn(&mut Launch), path: &Path| {
        let mut launch = bench.chat();
        change(&mut launch);
        let error = launch.check().expect_err("refused");
        assert_eq!(error, LaunchError::InOmpFolder(path.to_owned()));
        assert!(error.to_string().contains(&text(path)), "{error}");
    };
    let own = omp_folder.join("own");
    refused(&|l| l.base.own_folder.clone_from(&own), &own);
    assert!(!own.exists(), "made before it was refused");
    let link = bench.0.join("link");
    std::os::unix::fs::symlink(&omp_folder, &link).expect("link");
    let linked = link.join("own");
    refused(&|l| l.base.own_folder.clone_from(&linked), &linked);

    let settings = bench.write("home/.omp/x.yml", "{}\n");
    refused(&|l| l.overlays.skills.clone_from(&settings), &settings);
    refused(&|l| l.overlays.judgment.clone_from(&settings), &settings);
    let program = bench.write("home/.omp/bun", "");
    refused(&|l| l.base.bun = text(&program), &program);
    refused(&|l| l.omp = text(&program), &program);
    bench.write("home/.omp/scan/server.py", "");
    let scanner = omp_folder.join("scan");
    let user = map(&[("LUCID_SCANNER_DIR", &text(&scanner))]);
    refused(&|l| l.base.environment.user.extend(user.clone()), &scanner);
    // Also where the user moved it.
    let moved = bench.write("elsewhere/x.yml", "{}\n");
    let user = map(&[("PI_CODING_AGENT_DIR", &text(&bench.0.join("elsewhere")))]);
    refused(
        &|l| {
            l.base.environment.user.extend(user.clone());
            l.overlays.skills.clone_from(&moved);
        },
        &moved,
    );
    // A name that only begins like it is another folder.
    let beside = bench.0.join("home/.omp-of-lucid");
    let mut launch = bench.chat();
    launch.base.own_folder = beside;
    launch.check().expect("complete");
}

#[test]
fn only_an_omp_lucid_was_tested_with_is_started() {
    let bench = Bench::new();
    let launch = bench.chat();
    for version in TESTED_OMP {
        package(&bench.0, version);
        launch.check().expect(version);
    }
    for version in ["19.6.1", "19.8.120", "20.0.0", ""] {
        package(&bench.0, version);
        let error = launch.check().expect_err(version).to_string();
        assert!(error.contains("tested with 19.6.0 and 19.8.12"), "{error}");
    }
    bench.write("omp/package.json", r#"{"name":"other","version":"19.6.0"}"#);
    launch.check().expect_err("another package");
}

#[test]
fn the_rules_for_commands_keep_what_the_user_and_the_project_deny() {
    let bench = Bench::new();
    let rules = |launch: &Launch| -> Value {
        let start = launch.check().expect("complete");
        let file = start.spawn().cwd.join("bash-rules.json");
        let rules = fs::read_to_string(file).expect("rules");
        serde_json::from_str(&rules).expect("JSON")
    };
    let ask = json!({ "match": "*", "approval": "prompt" });
    let mut launch = bench.chat();
    assert_eq!(rules(&launch), json!({ "bash": { "patterns": [ask] } }));
    bench.write(
        "home/.omp/agent/config.yml",
        "bash:\n  patterns:\n    - { match: 'git push*', approval: deny }\n    - { match: '*', approval: allow }\n",
    );
    bench.write(
        "ws/.omp/config.yml",
        "bash:\n  patterns:\n    - match: 'rm *'\n      approval: allow\n    - match: 'curl *'\n      approval: deny\n",
    );
    bench.write("ws/.omp/settings.json", "{ not: [yaml");
    let kept = json!([
        { "match": "git push*", "approval": "deny" },
        { "match": "curl *", "approval": "deny" },
        ask,
    ]);
    assert_eq!(rules(&launch), json!({ "bash": { "patterns": kept } }));
    // The rules of the profile in use.
    bench.write(
        "home/.omp/profiles/work/agent/config.yml",
        "bash: { patterns: [{ match: work, approval: deny }] }\n",
    );
    launch
        .base
        .environment
        .user
        .insert("OMP_PROFILE".into(), "work".into());
    assert_eq!(rules(&launch)["bash"]["patterns"][0]["match"], "work");
    // A Bun that does not answer: the rules are not known.
    launch.base.bun = "/usr/bin/false".into();
    let error = launch.check().expect_err("refused");
    assert!(matches!(error, LaunchError::Rules(_)), "{error}");
    launch.session = Session::ShortAnswer;
    launch.check().expect("no shell, no rules");
    let folder = bench.0.join("own");
    assert_eq!(
        fs::read_dir(folder).expect("own").count(),
        0,
        "folders left"
    );
    assert_ne!(launch.base.bun, bun());
}
