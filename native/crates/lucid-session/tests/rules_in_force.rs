// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rule of the chat over the organization's policy and the user's own files, as the app has it.
//! Both belong to a process, so each case runs in one of its own with a home folder of its own.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::{env, fs};

use lucid_policy::network_whitelist::WhitelistContext;
use lucid_session::agent_turn::{Decision, Judge, Meaning, Policy, Request, Rules, Verdict};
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

fn kept(home: &Path) -> Value {
    let text = fs::read_to_string(home.join(".omp/lucid-exec.json")).expect("lucid-exec.json");
    serde_json::from_str(&text).expect("JSON")
}

fn remember(line: &str, meaning: Meaning) {
    let Verdict::AskCommand(command) = bash(line) else {
        panic!("{line} does not ask");
    };
    Rules(App).remember(&command, meaning);
}

/// One case, in the process that has its files.
fn case(name: &str, home: &Path) {
    match name {
        "no policy" => {
            assert!(runs(&bash("npm install a")), "the user's own answer");
            assert_eq!(asks(bash("make all")), Some(false));
            assert!(runs(&page("docs.example.com")));
            assert_eq!(page("other.example.com"), Verdict::Ask);
            assert!(runs(&says("web_search", &json!({ "query": "x" }))));
            // What a person keeps counts from the next question on.
            remember("make all", Meaning::Program);
            assert!(runs(&bash("make all")));
            assert_eq!(kept(home)["allowPrograms"], json!(["npm", "make"]));
            assert_eq!(asks(bash("touch a")), Some(false));
            remember("touch a", Meaning::Everything);
            assert!(runs(&bash("touch a")));
        }
        "policy" => {
            // Read only, and allowed by the user: the organization's list stands above both.
            assert_eq!(asks(bash("git status")), Some(true));
            assert!(runs(&bash("npm install a")));
            assert!(runs(&page("docs.example.com")));
            assert_eq!(page("blocked.example.com"), Verdict::Ask);
            remember("touch a", Meaning::Everything);
            assert_eq!(asks(bash("touch a")), Some(false));
            let kept = kept(home);
            assert_eq!(kept["allowPrograms"], json!(["npm", "git"]));
            assert_eq!(kept.get("denyPrograms"), None, "it is not the user's");
        }
        "policy that cannot be read" => {
            assert_eq!(asks(bash("ls")), Some(true));
            assert_eq!(asks(bash("npm install a")), Some(true));
            assert_eq!(page("docs.example.com"), Verdict::Ask);
        }
        "site files that cannot be read" => {
            assert!(runs(&bash("npm install a")));
            assert_eq!(page("docs.example.com"), Verdict::Ask);
            assert_eq!(says("web_search", &json!({ "query": "x" })), Verdict::Ask);
        }
        other => panic!("no case {other}"),
    }
}

#[test]
fn the_rules_are_the_policy_in_force_and_the_users_files() {
    if let Some(name) = env::var_os("RULES_CASE") {
        let home = PathBuf::from(env::var_os("HOME").expect("HOME"));
        case(name.to_str().expect("a name"), &home);
        return;
    }
    let policy = json!({ "security": {
        "exec": { "denylist": ["git"], "disableDangerMode": true },
        "egress": { "deniedHosts": ["blocked.example.com"] },
    } })
    .to_string();
    let sites = r#"{"version":1,"entries":[],"posture":{"allowAll":false,"allowWebSearch":true}}"#;
    for (name, programs, policy, sites) in [
        ("no policy", json!(["npm"]), None, sites),
        (
            "policy",
            json!(["npm", "git"]),
            Some(policy.as_str()),
            sites,
        ),
        (
            "policy that cannot be read",
            json!(["npm"]),
            Some("{"),
            sites,
        ),
        ("site files that cannot be read", json!(["npm"]), None, "{"),
    ] {
        let home = env::temp_dir().join(format!(
            "rules-{}-{}",
            std::process::id(),
            name.replace(' ', "-")
        ));
        fs::create_dir_all(home.join(".omp")).expect("a home");
        let write = |file: &str, text: &str| {
            fs::write(home.join(".omp").join(file), text).expect(file);
        };
        write(
            "lucid-exec.json",
            &json!({ "allowPrograms": programs }).to_string(),
        );
        write(
            "lucid-egress.json",
            r#"{"allowHosts":["docs.example.com","blocked.example.com"]}"#,
        );
        write("lucid-whitelist.json", sites);
        let mut child = Process::new(env::current_exe().expect("this test"));
        child
            .args([
                "--exact",
                "the_rules_are_the_policy_in_force_and_the_users_files",
            ])
            .env("RULES_CASE", name)
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env_remove("LUCID_MANAGED_CONFIG");
        if let Some(policy) = policy {
            write("policy.json", policy);
            child.env("LUCID_MANAGED_CONFIG", home.join(".omp/policy.json"));
        }
        let out = child.output().expect("a process");
        fs::remove_dir_all(&home).expect("the home of the case");
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{name}:\n{said}"
        );
    }
}
