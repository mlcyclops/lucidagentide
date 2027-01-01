// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rule of the chat over the organization's policy and the user's own files, as the app has it.
//! Both belong to a process, so each test runs in one of its own with a home folder of its own.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command as Process;
use std::{env, fs};

use lucid_policy::network_whitelist::WhitelistContext;
use lucid_session::agent_turn::{
    Decision, Judge, Meaning, Policy, Question, Request, Rules, Site, Verdict,
};
use serde_json::{Value, json};

/// The app: a person is there, and nothing is special about the session.
struct App;

impl Policy for App {
    fn confined(&self, _: &str) -> Option<BTreeSet<String>> {
        None
    }
    fn person(&self, _: &str) -> bool {
        true
    }
    fn asks_all(&self, _: &str) -> bool {
        false
    }
    fn context(&self, _: &str) -> WhitelistContext {
        WhitelistContext::default()
    }
    fn record(&self, _: &Decision) {}
}

fn says(tool: &str, arguments: &Value) -> Verdict {
    let mut request = Request::new("s1");
    (request.tool, request.arguments) = (Some(tool), Some(arguments));
    Rules(App).judge(request)
}

fn bash(line: &str) -> Verdict {
    says("bash", &json!({ "command": line }))
}

fn page(host: &str) -> Verdict {
    says("fetch", &json!({ "url": format!("https://{host}/a") }))
}

fn runs(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Allow { .. })
}

/// Whether a command asks, and asks every time.
fn asks(verdict: Verdict) -> Option<bool> {
    match verdict {
        Verdict::AskCommand(command) => Some(command.always_ask),
        _ => None,
    }
}

fn home() -> PathBuf {
    env::var_os("HOME").expect("HOME").into()
}

fn kept() -> Value {
    let text = fs::read_to_string(home().join(".omp/lucid-exec.json")).expect("lucid-exec.json");
    serde_json::from_str(&text).expect("JSON")
}

fn remember(line: &str, meaning: Meaning) {
    let asked = Question::about(&bash(line));
    let saved = Rules(App).remember(&asked, meaning);
    assert_eq!(saved, Ok(()), "{line}");
}

/// The hosts that the network rules ask about.
fn asked(verdict: Verdict) -> Option<Site> {
    match verdict {
        Verdict::AskSite { site, .. } => Some(site),
        _ => None,
    }
}

const SITES: &str =
    r#"{"version":1,"entries":[],"posture":{"allowAll":false,"allowWebSearch":true}}"#;

/// Whether this is the process with the files of `test`. Else run `test` in one that has them.
fn in_its_process(test: &str, programs: &[&str], policy: Option<&str>, sites: &str) -> bool {
    if env::var_os("RULES_IN_FORCE").is_some() {
        return true;
    }
    let home = env::temp_dir().join(format!("{test}-{}", std::process::id()));
    fs::create_dir_all(home.join(".omp")).expect("a home");
    let write = |file: &str, text: &str| {
        fs::write(home.join(".omp").join(file), text).expect(file);
    };
    let programs = json!({ "allowPrograms": programs });
    write("lucid-exec.json", &programs.to_string());
    let hosts = json!({ "allowHosts": ["docs.example.com", "blocked.example.com"] });
    write("lucid-egress.json", &hosts.to_string());
    write("lucid-whitelist.json", sites);
    let mut child = Process::new(env::current_exe().expect("this test"));
    child
        .args(["--exact", test])
        .env("RULES_IN_FORCE", "1")
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env_remove("LUCID_MANAGED_CONFIG");
    if let Some(policy) = policy {
        write("policy.json", policy);
        child.env("LUCID_MANAGED_CONFIG", home.join(".omp/policy.json"));
    }
    let out = child.output().expect("a process");
    fs::remove_dir_all(&home).expect("the home of the test");
    let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "in its process:\n{said}"
    );
    false
}

#[test]
fn the_users_files_count_and_keep_what_a_person_allows() {
    let test = "the_users_files_count_and_keep_what_a_person_allows";
    if !in_its_process(test, &["npm"], None, SITES) {
        return;
    }
    assert!(runs(&bash("npm install a")), "the user's own answer");
    assert_eq!(asks(bash("make all")), Some(false));
    assert!(runs(&page("docs.example.com")));
    let other = page("other.example.com");
    assert!(asked(other.clone()).is_some());
    assert!(runs(&says("web_search", &json!({ "query": "x" }))));
    // What a person keeps counts from the next question on.
    remember("make all", Meaning::Program);
    assert!(runs(&bash("make all")));
    assert_eq!(kept()["allowPrograms"], json!(["npm", "make"]));
    assert_eq!(asks(bash("touch a")), Some(false));
    remember("touch a", Meaning::Everything);
    assert!(runs(&bash("touch a")));
    let other = Question::about(&other);
    assert_eq!(Rules(App).remember(&other, Meaning::Site), Ok(()));
    assert!(runs(&page("other.example.com")));
    assert!(!runs(&page("third.example.com")));
    // An answer nothing can be kept for is not taken as kept.
    assert!(Rules(App).remember(&other, Meaning::Program).is_err());
    assert!(Rules(App).remember(&other, Meaning::Folder).is_err());
    // Neither is one that finds no place: what stands where the folder should be is a file.
    fs::remove_dir_all(home().join(".omp")).expect("the folder");
    fs::write(home().join(".omp"), "").expect("a file");
    for meaning in [Meaning::Site, Meaning::EverySite] {
        assert!(Rules(App).remember(&other, meaning).is_err());
    }
    let command = Question::about(&bash("make all"));
    for meaning in [Meaning::Program, Meaning::Everything] {
        assert!(Rules(App).remember(&command, meaning).is_err());
    }
}

#[test]
fn the_policy_of_the_organization_stands_above_the_users_files() {
    let policy = json!({ "security": {
        "exec": { "denylist": ["git"], "disableDangerMode": true },
        "egress": { "deniedHosts": ["blocked.example.com"] },
    } });
    let test = "the_policy_of_the_organization_stands_above_the_users_files";
    if !in_its_process(test, &["npm", "git"], Some(&policy.to_string()), SITES) {
        return;
    }
    // Read only, and allowed by the user.
    assert_eq!(asks(bash("git status")), Some(true));
    assert!(runs(&bash("npm install a")));
    assert!(runs(&page("docs.example.com")));
    assert!(asked(page("blocked.example.com")).is_some());
    remember("touch a", Meaning::Everything);
    assert_eq!(asks(bash("touch a")), Some(false));
    let kept = kept();
    assert_eq!(kept["allowPrograms"], json!(["npm", "git"]));
    assert_eq!(kept.get("denyPrograms"), None, "it is not the user's");
}

#[test]
fn a_policy_that_cannot_be_read_asks_about_everything() {
    let test = "a_policy_that_cannot_be_read_asks_about_everything";
    if !in_its_process(test, &["npm"], Some("{"), SITES) {
        return;
    }
    assert_eq!(asks(bash("ls")), Some(true));
    assert_eq!(asks(bash("npm install a")), Some(true));
    assert!(asked(page("docs.example.com")).is_some());
}

#[test]
fn a_file_about_sites_that_cannot_be_read_asks_about_every_site() {
    let test = "a_file_about_sites_that_cannot_be_read_asks_about_every_site";
    if !in_its_process(test, &["npm"], None, "{") {
        return;
    }
    assert!(runs(&bash("npm install a")));
    assert!(asked(page("docs.example.com")).is_some());
    assert_eq!(says("web_search", &json!({ "query": "x" })), Verdict::Ask);
}
