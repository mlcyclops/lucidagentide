// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a start of omp consists of, and what it refuses. `tests/short_answers.rs` has the folder
//! and the sandbox, `tests/omp_real.rs` the real omp.
#![cfg(unix)]

#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;

use std::collections::{BTreeMap, BTreeSet};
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

/// A managed list with these two models.
fn managed() -> Models {
    Models::Managed(Permitted {
        models: vec!["p/first".into(), "p/cheap".into()],
        addresses: map(&[("p", "https://p.example")]),
        roles: map(&[("smol", "p/cheap"), ("mine", "p/cheap")]),
    })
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
         open_work_extension,vault_redact_extension!"
    );
    // The rules of a chat stand over the user's own files and under LUCID's.
    let with = |first: &[&str], more: &[&str]| -> Vec<String> {
        let names = first
            .iter()
            .chain(&["acp_config.yml", "cache_config.yml", "browser_approval.yml"])
            .chain(&OVERLAYS)
            .chain(more);
        names.map(ToString::to_string).collect()
    };
    let rules = ["bash-rules.json"];
    assert_eq!(config, with(&rules, &["native_session.yml"]));
    assert_eq!(last, "--append-system-prompt=--help is no option here");
    let args = launch.check().expect("complete").spawn().args.clone();
    let asks = args
        .windows(2)
        .any(|a| a == ["--approval-mode", "always-ask"]);
    assert!(asks, "every tool that writes or runs asks: {args:?}");
    // Without a way to ask LUCID, a sub-agent's commands stay refused.
    let desktop = |args: &[String]| args.iter().any(|a| a.ends_with("acp_desktop.yml"));
    assert!(!desktop(&args), "{args:?}");

    launch.models = managed();
    let last_ones = [
        "native_managed_models.yml",
        "model-roles.json",
        "native_session.yml",
    ];
    assert_eq!(asked(&launch).1, with(&rules, &last_ones));
    if let Session::Chat { code_graph, .. } = &mut launch.session {
        *code_graph = true;
    }
    assert!(asked(&launch).0.contains(",codegraph_extension,"));

    // A lane has the chat's gates and rules, and the parts `LANE_SESSION` of the TypeScript launcher names.
    launch.models = Models::Free;
    launch.session = Session::Lane {
        instructions: "--help is no option here".into(),
        secrets: BTreeMap::new(),
    };
    let (parts, config, last) = asked(&launch);
    assert_eq!(config, with(&rules, &["native_session.yml"]));
    assert_eq!(last, "--append-system-prompt=--help is no option here");
    let mut named: Vec<&str> = parts.split(',').map(|p| p.trim_end_matches('!')).collect();
    named.sort_unstable();
    let script = "import { LANE_SESSION as k } from './harness/launcher/omp_start.ts'; \
                  console.log([...new Set(['security_extension', ...k.protects, ...k.convenience])].sort().join(','))";
    let theirs = std::process::Command::new(omp::bun())
        .args(["-e", script])
        .current_dir(repo())
        .output()
        .expect("bun runs");
    assert_eq!(
        named.join(","),
        String::from_utf8_lossy(&theirs.stdout).trim()
    );

    launch.models = managed();
    launch.session = Session::ShortAnswer;
    let (parts, config, last) = asked(&launch);
    assert_eq!(
        parts,
        "security_extension!,refuse_tools_extension!,asksage_extension!,azure_entra_extension!,\
         vault_redact_extension!"
    );
    let last_ones = [
        "native_managed_models.yml",
        "native_short_answer.yml",
        "model-roles.json",
        "native_session.yml",
    ];
    assert_eq!(config, with(&[], &last_ones));
    assert_eq!(last, "--tools=");
}

#[test]
fn a_chat_starts_only_with_every_part_it_needs() {
    let bench = Bench::new();
    let root = bench.0.join("install");
    let mut launch = bench.chat();
    launch.models = managed();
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
        "cache_config.yml",
        "browser_approval.yml",
        "start_preload.ts",
        "dotenv_read.ts",
        "env_names.json",
        "stderr_notice.ts",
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

/// What an engine started from a shell gives, with names of every kind.
fn from_a_shell(launch: &mut Launch) {
    launch.base.environment.user.extend(map(&[
        ("LC_ALL", "C"),
        ("EDITOR", "vi"),
        ("NODE_OPTIONS", "--max-old-space-size=8000"),
        ("ANTHROPIC_API_KEY", "of-the-shell"),
        ("AZURE_OPENAI_BASE_URL", "https://a.example"),
        ("PI_SMOL_MODEL", "x/y"),
        ("SOMETHING_ELSE", "x"),
        // From the shell they are the user's.
        ("NODE_TLS_REJECT_UNAUTHORIZED", "1"),
        ("LD_LIBRARY_PATH", "/opt/lib"),
        ("HTTPS_PROXY", "http://p.example"),
        ("SSL_CERT_FILE", "/opt/ca.pem"),
        ("CLAUDE_CODE_CLIENT_CERT", "/opt/me.pem"),
        // In a folder every machine has: only then is it a file's name and no key to hide.
        ("CLAUDE_CODE_CLIENT_KEY", "/usr/me.key"),
        ("SSLKEYLOGFILE", "/opt/keys"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://o.example"),
        ("", "x"),
        ("A=B", "x"),
        // What says which code runs, and what is LUCID's own.
        ("BUN_OPTIONS", "--preload x"),
        ("BUN_INSPECT", "x"),
        ("BUN_INSPECT_PRELOAD", "x"),
        ("BUN_INSPECT_CONNECT_TO", "x"),
        ("BUN_INSPECT_NOTIFY", "x"),
        ("PI_CONFIG_FILES", "x"),
        ("PI_SHELL_PREFIX", "x"),
        ("OMP_SHELL_PREFIX", "x"),
        ("CLAUDE_CODE_SHELL_PREFIX", "x"),
        ("NULL_PROMPT", "true"),
        ("PI_COMPILED", "x"),
        ("PI_TEST_RUNTIME", "x"),
        ("PI_NATIVES_DIR", "/x"),
        ("OMP_NATIVE_LIBRARY_PATH", "/x"),
        ("LUCID_MAIN_TOKEN", "x"),
        ("LUCID_MODEL", "x"),
        ("LUCID_ANY", "x"),
    ]));
}

#[test]
fn omp_gets_what_the_user_started_lucid_with_but_for_a_few_names() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    let home = launch.base.environment.user["HOME"].clone();
    from_a_shell(&mut launch);
    launch.base.environment.keys = map(&[
        ("ANTHROPIC_API_KEY", "of-the-vault"),
        ("ASKSAGE_BASE_URL", "https://s.example"),
    ]);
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
    let direct = "127.0.0.1,localhost,::1";
    let wanted = map(&[
        ("ANTHROPIC_API_KEY", "of-the-vault"),
        ("ASKSAGE_BASE_URL", "https://s.example"),
        ("AZURE_OPENAI_BASE_URL", "https://a.example"),
        ("CLAUDE_CODE_CLIENT_CERT", "/opt/me.pem"),
        ("CLAUDE_CODE_CLIENT_KEY", "/usr/me.key"),
        ("EDITOR", "vi"),
        ("HOME", &home),
        ("HTTPS_PROXY", "http://p.example"),
        ("LC_ALL", "C"),
        ("LD_LIBRARY_PATH", "/opt/lib"),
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
        ("NODE_OPTIONS", "--max-old-space-size=8000"),
        ("NODE_TLS_REJECT_UNAUTHORIZED", "1"),
        ("NO_PROXY", direct),
        ("OMP_PROFILE", "default"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://o.example"),
        ("PATH", &launch.base.environment.user["PATH"]),
        ("PI_CODING_AGENT_DIR", &format!("{home}/.omp/agent")),
        ("PI_CONFIG_DIR", ".omp"),
        ("PI_SMOL_MODEL", "x/y"),
        ("SOMETHING_ELSE", "x"),
        ("SSLKEYLOGFILE", "/opt/keys"),
        ("SSL_CERT_FILE", "/opt/ca.pem"),
        ("no_proxy", direct),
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
fn the_agent_can_be_given_only_the_variables_the_user_names() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    from_a_shell(&mut launch);
    launch.base.environment.only =
        Some(BTreeSet::from(["EDITOR", "BUN_OPTIONS"].map(String::from)));
    launch.base.environment.keys = map(&[("GROQ_API_KEY", "k")]);
    launch.redact = Redact::Names(vec!["GROQ_API_KEY".into()]);
    let env = variables(&launch).expect("complete");
    let user: Vec<_> = env.keys().filter(|n| !n.contains("LUCID_")).collect();
    let wanted = [
        "EDITOR",
        "GROQ_API_KEY",
        "HOME",
        "LC_ALL",
        "NO_PROXY",
        "OMP_PROFILE",
        "PATH",
        "PI_CODING_AGENT_DIR",
        "PI_CONFIG_DIR",
        "SCANNER_PYTHON",
        "no_proxy",
    ];
    assert_eq!(user, wanted);
    // For the user's own files.
    assert_eq!(env["LUCID_ENV_ONLY"], "BUN_OPTIONS,EDITOR");
}

#[test]
fn a_search_path_of_bun_leads_nowhere_in_the_workspace() {
    let bench = Bench::new();
    std::os::unix::fs::symlink(bench.0.join("ws"), bench.0.join("link")).expect("link");
    let at = |file: &str| text(&bench.0.join(file));
    let seen = |name: &str, value: &str| {
        let mut launch = bench.chat();
        launch
            .base
            .environment
            .user
            .insert(name.into(), value.into());
        variables(&launch).expect("complete").remove(name)
    };
    let (own, inside, linked) = (at("lib"), at("ws/lib"), at("link/lib"));
    let mixed = format!("lib:{inside}::{own}:.:{linked}");
    assert_eq!(seen("NODE_PATH", &mixed), Some(own.clone()));
    for name in ["NODE_PATH", "BUN_RUNTIME_TRANSPILER_CACHE_PATH"] {
        assert_eq!(seen(name, &own), Some(own.clone()));
        for no in ["cache", "", inside.as_str(), linked.as_str()] {
            assert_eq!(seen(name, no), None, "{name}={no}");
        }
    }
}

#[test]
fn the_names_to_hide_include_those_of_the_users_credentials() {
    let bench = Bench::new();
    let key = text(&bench.write("home/key.pem", ""));
    bench.write("home/.env", "FROM_FILE_TOKEN=12345678\nPLAIN=12345678\n");
    let mut launch = bench.chat();
    launch.base.environment.user.extend(map(&[
        ("GITHUB_TOKEN", "ghp_1234"),
        ("SHORT_TOKEN", "1234567"),
        ("SLASH_SECRET", "/9j/4AAQSkZJRg"),
        ("GOOGLE_APPLICATION_KEY", &key),
        ("NOT_YET_KEY", &format!("{key}.new")),
        ("KEYBOARD", "12345678"),
        ("DB-PASSWORD", "12345678"),
    ]));
    let env = variables(&launch).expect("complete");
    let hidden = "FROM_FILE_TOKEN,GITHUB_TOKEN,SLASH_SECRET";
    assert_eq!(env["LUCID_VAULT_REDACT_NAMES"], hidden);
}

#[test]
fn a_managed_session_names_its_models_for_every_role_and_no_address_but_lucids() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    launch.models = managed();
    launch.base.environment.keys = map(&[("AZURE_OPENAI_BASE_URL", "https://a.example")]);
    launch.base.environment.user.extend(map(&[
        ("OPENAI_BASE_URL", "x"),
        ("OLLAMA_HOST", "x"),
        ("OMP_AUTH_BROKER_URL", "x"),
        ("AZURE_OPENAI_RESOURCE_NAME", "x"),
        ("OTEL_EXPORTER_OTLP_ENDPOINT", "x"),
        ("OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT", "true"),
        ("DATABASE_URL", "x"),
        ("HTTPS_PROXY", "x"),
    ]));
    let roles = |launch: &Launch| -> Value {
        let start = launch.check().expect("complete");
        let file = start.spawn().cwd.join("model-roles.json");
        serde_json::from_str(&fs::read_to_string(file).expect("roles")).expect("JSON")
    };
    let env = variables(&launch).expect("complete");
    for no in [
        "OPENAI_BASE_URL",
        "OLLAMA_HOST",
        "OMP_AUTH_BROKER_URL",
        "AZURE_OPENAI_RESOURCE_NAME",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
        "OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT",
    ] {
        assert!(!env.contains_key(no), "{no}");
    }
    assert_eq!((&*env["DATABASE_URL"], &*env["HTTPS_PROXY"]), ("x", "x"));
    assert_eq!(env["AZURE_OPENAI_BASE_URL"], "https://a.example");
    let rule: Value = serde_json::from_str(&env["LUCID_PERMITTED_MODELS"]).expect("JSON");
    let wanted =
        json!({ "models": ["p/first", "p/cheap"], "addresses": { "p": "https://p.example" } });
    assert_eq!(rule, wanted);
    // The chat's model is not permitted, so the first one stands in.
    let seen = roles(&launch);
    for role in OMP_ROLES {
        let model = if role == "smol" { "p/cheap" } else { "p/first" };
        assert_eq!(seen["modelRoles"][role], model, "{role}");
    }
    assert_eq!(seen["modelRoles"]["mine"], "p/cheap");
    launch.model = "p/cheap".into();
    assert_eq!(roles(&launch)["modelRoles"]["default"], "p/cheap");

    let refused = |change: &dyn Fn(&mut Permitted), what: &str| {
        let mut launch = bench.chat();
        let Models::Managed(mut permitted) = managed() else {
            unreachable!()
        };
        change(&mut permitted);
        launch.models = Models::Managed(permitted);
        let error = launch.check().expect_err(what);
        assert!(
            matches!(&error, LaunchError::Models(why) if why.contains(what)),
            "{error}"
        );
    };
    refused(&|p| p.models.clear(), "are none");
    refused(&|p| p.models.push("m".into()), "not named by its provider");
    refused(
        &|p| drop(p.roles.insert("task".into(), "x/y".into())),
        "the role task has x/y",
    );
}

#[test]
fn the_own_folder_is_not_in_the_workspace() {
    let bench = Bench::new();
    std::os::unix::fs::symlink(bench.0.join("ws"), bench.0.join("link")).expect("link");
    for inside in ["ws/own", "link/own", "ws"] {
        let mut launch = bench.chat();
        launch.base.own_folder = bench.0.join(inside);
        let error = launch.check().expect_err("refused");
        assert_eq!(error, LaunchError::InWorkspace(bench.0.join(inside)));
    }
    assert!(
        !bench.0.join("ws/own").exists(),
        "made before it was refused"
    );
}

/// A program that says it is this version of Bun, notes its variables, and does nothing else.
fn fake_bun(bench: &Bench, version: &str) -> String {
    let seen = text(&bench.0.join("bun-saw"));
    let code = format!("#!/bin/sh\nenv >> '{seen}'\n[ \"$1\" = --version ] && echo {version}\n");
    let bun = bench.0.join(format!("bun-{version}"));
    exec_file::executable(&bun, &code);
    text(&bun)
}

#[test]
fn only_a_bun_lucid_was_tested_with_runs_omp() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    for version in ["1.5.0", "1.4.40", "1.4.4-canary.1"] {
        launch.base.bun = fake_bun(&bench, version);
        let error = launch.check().expect_err(version).to_string();
        assert!(
            error.contains(version) && error.contains("tested with 1.4.4"),
            "{error}"
        );
        let found = find_omp(Some(&launch.omp), &launch.base).expect("an answer");
        assert!(found.refused[0].contains(version), "{found:?}");
    }
    launch.base.bun = "/usr/bin/false".into();
    let error = launch.check().expect_err("no version").to_string();
    assert!(error.contains("does not say which version"), "{error}");
}

#[test]
fn no_helper_on_the_way_to_a_start_gets_a_key() {
    let bench = Bench::new();
    let mut launch = bench.chat();
    launch.base.bun = fake_bun(&bench, "1.4.4");
    launch
        .base
        .environment
        .user
        .insert("GITHUB_TOKEN".into(), "of-the-shell".into());
    launch.base.environment.keys = map(&[("GROQ_API_KEY", "of-the-vault")]);
    launch.redact = Redact::Names(vec!["GROQ_API_KEY".into()]);
    bench.write("ws/.omp/config.yml", "bash: {}\n");
    launch.check().expect_err("this Bun reads no rules");
    let seen = fs::read_to_string(bench.0.join("bun-saw")).expect("it ran");
    assert!(
        seen.contains("HOME=") && !seen.contains("of-the-"),
        "{seen}"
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
    let local = "127.0.0.1,localhost,::1".to_owned();
    // Also without a proxy: a file of the user's may name one.
    for user in [&[][..], &[("HTTP_PROXY", "http://p")], &[("NO_PROXY", "")]] {
        assert_eq!(direct(user), (Some(local.clone()), Some(local.clone())));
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
    for version in ["19.6.1", "19.8.70", "19.8.120", "20.0.0", ""] {
        package(&bench.0, version);
        let error = launch.check().expect_err(version).to_string();
        assert!(
            error.contains("tested with 19.6.0, 19.8.7, 19.8.12"),
            "{error}"
        );
    }
    bench.write("omp/package.json", r#"{"name":"other","version":"19.6.0"}"#);
    launch.check().expect_err("another package");
}

#[test]
fn no_rule_for_commands_and_no_allowed_tool_of_theirs_reaches_omp() {
    let bench = Bench::new();
    let rules = |launch: &Launch| -> Value {
        let start = launch.check().expect("complete");
        let file = start.spawn().cwd.join("bash-rules.json");
        let rules = fs::read_to_string(file).expect("rules");
        serde_json::from_str(&rules).expect("JSON")
    };
    let none = json!({ "patterns": [] });
    let mut launch = bench.chat();
    assert_eq!(rules(&launch), json!({ "bash": none }));
    // The list is empty whatever theirs says: the gate refuses what they deny. A tool they allow is LUCID's to ask
    // about.
    bench.write(
        "home/.omp/agent/config.yml",
        "bash:\n  patterns:\n    - { match: 'git push*', approval: deny }\n    - { match: '*', approval: allow }\n",
    );
    bench.write(
        "ws/.omp/config.yml",
        "tools:\n  approval:\n    write: allow\n    bash: deny\n",
    );
    bench.write("ws/.omp/settings.json", "{ not: [yaml");
    assert_eq!(
        rules(&launch),
        json!({ "bash": none, "tools": { "approval": { "write": "lucid" } } })
    );
    // As omp merges them: the project's `config.yml` over its `settings.json`, and of the user's two files one.
    bench.write(
        "ws/.omp/settings.json",
        r#"{"tools":{"approval":{"write":"prompt"}}}"#,
    );
    bench.write(
        "home/.omp/agent/config.yaml",
        "tools: { approval: { lsp: prompt } }\n",
    );
    bench.write(
        "home/.omp/agent/config.yml",
        "tools: { approval: { lsp: allow } }\n",
    );
    assert_eq!(
        rules(&launch)["tools"],
        json!({ "approval": { "write": "lucid", "lsp": "lucid" } })
    );
    // The rules of the profile in use.
    bench.write(
        "home/.omp/profiles/work/agent/config.yml",
        "tools: { approval: { work: allow } }\n",
    );
    launch
        .base
        .environment
        .user
        .insert("OMP_PROFILE".into(), "work".into());
    assert_eq!(rules(&launch)["tools"]["approval"]["work"], "lucid");
    // And of the user's own further files, which omp puts under LUCID's.
    bench.write("extra.yml", "tools: { approval: { eval: allow } }\n");
    let extra = bench.0.join("extra.yml").to_string_lossy().into_owned();
    launch
        .base
        .environment
        .user
        .insert("PI_CONFIG_FILES".into(), extra);
    assert_eq!(rules(&launch)["tools"]["approval"]["eval"], "lucid");
    // A Bun that does not answer: the rules are not known.
    launch.base.bun = fake_bun(&bench, "1.4.4");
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
