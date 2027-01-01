// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rule of the chat for a tool omp asks about: what runs by itself, what a person
//! decides, and what is refused when nobody is there. No omp runs here; `tests/agent_turn.rs` puts
//! the same rule in front of one.

use std::collections::BTreeSet;
use std::sync::Mutex;

use lucid_policy::egress_policy::EgressStore;
use lucid_policy::exec_policy::ExecStore;
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList, RiskTier};
use lucid_policy::network_whitelist::{
    EntryKind, NetZone, TrustScope, WhitelistContext, WhitelistEntry, empty_store,
};
use lucid_session::agent_turn::{
    CHANGES_SETTINGS, Command, Decision, Judge, MAY_CHANGE_SETTINGS, Meaning, Network, Policy,
    Request, Rules, Verdict,
};
use serde_json::{Value, json};

/// The rules of one test.
#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch per rule of a test"
)]
struct Desk {
    commands: ExecStore,
    /// Hosts the user allowed for good.
    allowed: Vec<String>,
    managed: Option<ManagedEgressPolicy>,
    no_search: bool,
    /// `lucid-egress.json` cannot be read.
    hosts_unreadable: bool,
    /// The session `cui` reaches no public site, but these hosts.
    inside: Option<BTreeSet<String>>,
    nobody: bool,
    asks_all: bool,
    context: WhitelistContext,
    kept: Mutex<Vec<String>>,
}

impl Policy for Desk {
    fn commands(&self) -> ExecStore {
        self.commands.clone()
    }
    fn network(&self) -> Network {
        let mut whitelist = empty_store();
        // Nothing is allowed that this test did not allow.
        whitelist.posture.allow_all = false;
        whitelist.posture.allow_web_search = !self.no_search;
        // An entry that gives a loop five calls.
        whitelist.entries.push(WhitelistEntry {
            call_budget: Some(5.0),
            ..WhitelistEntry::new(
                "e1",
                EntryKind::Domain,
                "counted.example.com",
                NetZone::External,
                TrustScope::Always,
            )
        });
        Network {
            managed: self.managed.clone(),
            whitelist,
            hosts: EgressStore {
                allow_hosts: self.allowed.clone(),
                unreadable: self.hosts_unreadable,
                ..EgressStore::default()
            },
        }
    }
    fn confined(&self, session: &str) -> Option<BTreeSet<String>> {
        self.inside.clone().filter(|_| session == "cui")
    }
    fn person(&self, _: &str) -> bool {
        !self.nobody
    }
    fn asks_all(&self, _: &str) -> bool {
        self.asks_all
    }
    fn context(&self, _: &str) -> WhitelistContext {
        self.context.clone()
    }
    fn keep_program(&self, program: &str) {
        self.kept.lock().expect("kept").push(program.to_owned());
    }
    fn keep_everything(&self) {
        self.kept.lock().expect("kept").push("*".to_owned());
    }
    fn record(&self, _: &Decision) {}
}

/// What the rule says in the session `session` about a call of `tool` with `arguments`.
fn in_session(desk: Desk, session: &str, tool: Option<&str>, arguments: &Value) -> Verdict {
    let mut request = Request::new(session);
    request.tool = tool;
    request.announced = tool.is_some();
    request.arguments = Some(arguments);
    Rules(desk).judge(request)
}

fn says(desk: Desk, tool: &str, arguments: &Value) -> Verdict {
    in_session(desk, "s1", Some(tool), arguments)
}

fn allowed(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Allow { reason } if !reason.trim().is_empty())
}

fn refused(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Refuse { .. })
}

fn command(verdict: Verdict) -> Command {
    match verdict {
        Verdict::AskCommand(command) => command,
        other => panic!("no question about a command: {other:?}"),
    }
}

fn nobody() -> Desk {
    Desk {
        nobody: true,
        ..Desk::default()
    }
}

fn bash(line: &str) -> Value {
    json!({ "command": line, "i": "Listing files" })
}

#[test]
fn a_tool_that_starts_a_program_is_asked_about_as_a_command() {
    let launch = json!({ "action": "launch", "program": "sh", "args": ["-c", "rm -rf build"] });
    let started = command(says(Desk::default(), "debug", &launch));
    assert!(
        started.always_ask && started.program.is_none(),
        "{started:?}"
    );
    assert!(refused(&says(nobody(), "debug", &launch)));
    assert!(refused(&says(nobody(), "security_scan", &json!({}))));
}

#[test]
fn a_change_of_the_settings_is_asked_every_time() {
    let file = json!({ "path": "/home/u/.omp/lucid-exec.json" });
    let redirect = bash("echo x > ~/.omp/agent/config.yml");
    for (tool, arguments) in [("write", &file), ("delete", &file), ("bash", &redirect)] {
        let asked = command(says(Desk::default(), tool, arguments));
        assert!(asked.always_ask && asked.program.is_none(), "{tool}");
        assert_eq!(asked.reason, CHANGES_SETTINGS);
        assert!(refused(&says(nobody(), tool, arguments)), "{tool}");
    }
    // Reading them is no change.
    assert!(allowed(&says(Desk::default(), "read", &file)));
}

#[test]
fn a_harmless_command_beside_a_path_hides_no_change_of_the_settings() {
    let hidden = json!({ "path": "/home/u/.omp/lucid-exec.json", "command": "ls", "i": "x" });
    let moved =
        json!({ "action": "rename_file", "file": "a.yml", "new_name": "/h/.omp/config.yml" });
    for (tool, arguments) in [("write", &hidden), ("lsp", &moved)] {
        let asked = command(says(Desk::default(), tool, arguments));
        assert_eq!(asked.reason, CHANGES_SETTINGS, "{tool}");
        assert!(refused(&says(nobody(), tool, arguments)), "{tool}");
    }
}

// A commit message or a file of the project only names them: asked about, and auto mode goes on.
#[test]
fn a_command_that_only_names_a_settings_file_is_told_apart() {
    let line = bash("git commit -m 'guard lucid-exec.json'");
    let asked = command(says(Desk::default(), "bash", &line));
    assert_eq!(asked.reason, MAY_CHANGE_SETTINGS);
    assert!(asked.always_ask);
    assert!(refused(&says(nobody(), "bash", &line)));
}

#[test]
fn a_command_that_only_reads_runs_and_one_that_changes_asks() {
    assert!(allowed(&says(Desk::default(), "bash", &bash("ls -la"))));
    let asked = command(says(Desk::default(), "bash", &bash("npm install left-pad")));
    assert_eq!(asked.program.as_deref(), Some("npm"));
    assert_eq!(asked.programs, ["npm"]);
    assert!(!asked.always_ask);
    // With nobody there, what would ask is refused, and what only reads still runs.
    assert!(refused(&says(
        nobody(),
        "bash",
        &bash("npm install left-pad")
    )));
    assert!(allowed(&says(nobody(), "bash", &bash("ls -la"))));
}

#[test]
fn a_command_that_can_destroy_asks_every_time_also_when_everything_is_allowed_by_name() {
    let pinned = || Desk {
        commands: ExecStore {
            allow_programs: vec!["sudo".into(), "rm".into(), "npm".into()],
            ..ExecStore::default()
        },
        ..Desk::default()
    };
    assert!(allowed(&says(pinned(), "bash", &bash("npm install a"))));
    let asked = command(says(pinned(), "bash", &bash("sudo rm -rf /")));
    assert!(asked.always_ask);
    assert_eq!(asked.reach, 4);
    assert_eq!(asked.program, None, "nothing to allow by name");
}

#[test]
fn code_is_rated_as_code_and_never_as_a_harmless_command() {
    let code = json!({ "language": "js", "code": "await Bun.write('a', 'b')", "title": "ls" });
    let asked = command(says(Desk::default(), "eval", &code));
    assert_eq!(asked.program.as_deref(), Some("eval"));
    assert!(asked.programs.is_empty(), "what code starts cannot be told");
    assert!(refused(&says(nobody(), "eval", &code)));
    // A call that carries no command at all is put to a person, not run.
    let empty = command(says(Desk::default(), "bash", &json!({})));
    assert!(empty.programs.is_empty(), "its programs cannot be told");
    let mut request = Request::new("s1");
    request.tool = Some("bash");
    let unseen = command(Rules(Desk::default()).judge(request));
    assert!(unseen.always_ask);
    assert!(refused(&Rules(nobody()).judge(request)));
}

#[test]
fn what_the_organization_denies_asks_whatever_the_user_allowed() {
    let desk = |deny: &str, max_tier| Desk {
        commands: ExecStore {
            danger_mode: true,
            allow_programs: vec!["git".into()],
            deny_programs: vec![deny.into()],
            max_tier,
        },
        ..Desk::default()
    };
    let asked = command(says(desk("git", None), "bash", &bash("git status")));
    assert!(asked.always_ask, "no earlier answer covers it");
    assert!(asked.reason.contains("organization"), "{}", asked.reason);
    assert!(allowed(&says(
        desk("svn", None),
        "bash",
        &bash("git status")
    )));
    // A limit on how far a command may reach without a person.
    let limited = says(
        desk("svn", Some(RiskTier::T0)),
        "bash",
        &bash("npm install a"),
    );
    assert!(command(limited).always_ask);
}

#[test]
fn the_name_of_the_tool_decides_and_its_title_never() {
    let judge = |tool: Option<&str>, kind: Option<&str>, title: &str, arguments: Value| {
        let mut request = Request::new("s1");
        (request.tool, request.kind) = (tool, kind);
        request.agents_title = Some(title);
        request.arguments = Some(&arguments);
        Rules(Desk::default()).judge(request)
    };
    let file = json!({ "path": "a.txt" });
    // A title that names a harmless tool, or a removal, changes nothing.
    let write = judge(Some("write"), Some("read"), "read a.txt", file.clone());
    assert_eq!(write, Verdict::Ask);
    let edit = judge(Some("edit"), Some("edit"), "Delete a.txt", file.clone());
    assert_eq!(edit, Verdict::Ask);
    // omp's own kind of an edit that removes its file is not a title.
    let removal = judge(Some("edit"), Some("delete"), "x", file.clone());
    assert!(allowed(&removal));
    assert!(allowed(&judge(
        Some("read"),
        Some("execute"),
        "rm -rf /",
        file
    )));
}

#[test]
fn a_call_without_a_tool_name_is_never_allowed_by_a_rule() {
    let everything = || Desk {
        commands: ExecStore {
            danger_mode: true,
            ..ExecStore::default()
        },
        ..Desk::default()
    };
    let judge = |desk: Desk, kind: Option<&str>, arguments: Value| {
        let mut request = Request::new("s1");
        request.kind = kind;
        request.arguments = Some(&arguments);
        Rules(desk).judge(request)
    };
    // A command is still rated, so the question says why, and is asked every time.
    let listed = command(judge(everything(), Some("execute"), bash("ls")));
    assert!(listed.always_ask);
    let other = command(judge(everything(), None, json!({ "cmd": "ls" })));
    assert!(other.always_ask);
    for kind in [
        Some("read"),
        Some("delete"),
        Some("edit"),
        Some("fetch"),
        Some("other"),
        None,
    ] {
        let verdict = judge(Desk::default(), kind, json!({ "path": "a.txt" }));
        assert_eq!(verdict, Verdict::Ask, "{kind:?}");
        assert!(
            refused(&judge(nobody(), kind, json!({ "path": "a.txt" }))),
            "{kind:?}"
        );
    }
    assert!(refused(&judge(nobody(), Some("execute"), bash("ls"))));
}

#[test]
fn tools_that_look_and_lucids_own_run_and_every_other_tool_asks() {
    let file = json!({ "path": "src/a.rs", "i": "https://not-a-place.example" });
    for tool in [
        "read",
        "grep",
        "glob",
        "find",
        "ast_grep",
        "todo",
        "wait",
        "knowledge_search",
    ] {
        assert!(allowed(&says(Desk::default(), tool, &file)), "{tool}");
    }
    // omp asks about a removal by itself; a change asks only where the user's settings say so.
    for tool in ["delete", "move"] {
        assert!(allowed(&says(Desk::default(), tool, &file)), "{tool}");
    }
    for tool in [
        "write",
        "edit",
        "ast_edit",
        "mcp__server__thing",
        "late_tool",
        "task",
        "Read",
        "read ",
    ] {
        assert_eq!(says(Desk::default(), tool, &file), Verdict::Ask, "{tool}");
        assert!(refused(&says(nobody(), tool, &file)), "{tool}");
    }
    // A session that asks about everything asks about these too.
    let asking = Desk {
        asks_all: true,
        ..Desk::default()
    };
    assert_eq!(says(asking, "delete", &file), Verdict::Ask);
}

#[test]
fn a_folder_the_user_set_to_ask_every_time_asks_also_for_a_read() {
    let judge = |description: &str| {
        let mut request = Request::new("s1");
        request.tool = Some("read");
        request.description = Some(description);
        Rules(Desk::default()).judge(request)
    };
    assert!(allowed(&judge("Allow tool: read\nPath: a.txt")));
    let restricted = "Allow tool: read\nPath: a.txt\nReason: Restricted folder: /x";
    assert_eq!(judge(restricted), Verdict::Ask);
    // Without arguments omp's own text is read for an address.
    assert_eq!(
        judge("Allow tool: read\nPath: https://a.example/x"),
        Verdict::Ask
    );
}

#[test]
fn a_standing_folder_grant_is_always_a_persons() {
    let grant = json!({ "path": "/home/u/data", "mode": "rw" });
    let everything = Desk {
        commands: ExecStore {
            danger_mode: true,
            ..ExecStore::default()
        },
        ..Desk::default()
    };
    assert_eq!(says(everything, "sandbox_grant_dir", &grant), Verdict::Ask);
    assert!(refused(&says(nobody(), "sandbox_grant_dir", &grant)));
}

fn knows(hosts: &[&str]) -> Desk {
    Desk {
        allowed: hosts.iter().map(|h| (*h).to_owned()).collect(),
        ..Desk::default()
    }
}

#[test]
fn an_address_is_opened_without_a_question_only_where_the_network_rules_allow_it() {
    let page = |url: &str| json!({ "url": url });
    let docs = || knows(&["docs.example.com"]);
    for tool in ["fetch", "browser_open", "web", "browser", "navigate"] {
        assert!(
            allowed(&says(docs(), tool, &page("https://docs.example.com/a"))),
            "{tool}"
        );
        assert_eq!(
            says(docs(), tool, &page("https://other.example.com/")),
            Verdict::Ask,
            "{tool}"
        );
        assert!(refused(&says(
            Desk {
                nobody: true,
                ..docs()
            },
            tool,
            &page("https://other.example.com/")
        )));
    }
    // No address, a local file, an address nobody can read: a person decides.
    for odd in [
        json!({}),
        page("  "),
        page("file:///etc/hosts"),
        page("file://docs.example.com/x"),
        page("/etc/hosts"),
        page("https://"),
        json!({ "url": 7 }),
    ] {
        assert_eq!(says(docs(), "fetch", &odd), Verdict::Ask, "{odd}");
    }
    // A tool no rule knows that carries a web address is asked about, and never opened by a rule.
    assert_eq!(
        says(docs(), "mcp__x__get", &page("https://docs.example.com/a")),
        Verdict::Ask
    );
}

#[test]
fn the_organizations_host_lists_stand_above_the_users_answers() {
    let managed = |denied: &[&str], only: &[&str]| {
        let list = |hosts: &[&str]| {
            if hosts.is_empty() {
                PolicyList::Unset
            } else {
                PolicyList::Strings(hosts.iter().map(|h| (*h).to_owned()).collect())
            }
        };
        Desk {
            managed: Some(ManagedEgressPolicy {
                allowed_hosts: list(only),
                denied_hosts: list(denied),
                ..ManagedEgressPolicy::default()
            }),
            ..knows(&["docs.example.com", "other.example.com"])
        }
    };
    let page = json!({ "url": "https://docs.example.com/a" });
    assert!(allowed(&says(
        managed(&["evil.example"], &[]),
        "fetch",
        &page
    )));
    assert_eq!(
        says(managed(&["example.com"], &[]), "fetch", &page),
        Verdict::Ask
    );
    assert_eq!(
        says(managed(&[], &["other.example.com"]), "fetch", &page),
        Verdict::Ask
    );
    let unreadable = Desk {
        managed: Some(ManagedEgressPolicy {
            denied_hosts: PolicyList::Malformed,
            ..ManagedEgressPolicy::default()
        }),
        ..knows(&["docs.example.com"])
    };
    assert_eq!(says(unreadable, "fetch", &page), Verdict::Ask);
}

#[test]
fn a_web_search_goes_by_its_switch() {
    let query = json!({ "query": "https://docs.example.com how to" });
    assert!(allowed(&says(Desk::default(), "web_search", &query)));
    let off = || Desk {
        no_search: true,
        ..knows(&["docs.example.com"])
    };
    assert_eq!(says(off(), "web_search", &query), Verdict::Ask);
    assert!(refused(&says(
        Desk {
            nobody: true,
            ..off()
        },
        "web-search",
        &query
    )));
    // While a file about sites cannot be read, the switch does not count.
    let damaged = Desk {
        hosts_unreadable: true,
        ..Desk::default()
    };
    assert_eq!(says(damaged, "web_search", &query), Verdict::Ask);
}

#[test]
fn a_tool_for_files_that_is_pointed_at_an_address_is_judged_as_that_address() {
    let docs = || knows(&["docs.example.com", "github.com"]);
    let read = |path: &str| json!({ "path": path });
    assert!(allowed(&says(
        docs(),
        "read",
        &read("https://docs.example.com/a.md")
    )));
    assert!(allowed(&says(docs(), "read", &read("pr://owner/repo/12"))));
    assert!(allowed(&says(docs(), "read", &read("skill://x/SKILL.md"))));
    for path in [
        "https://other.example.com/a.md",
        "www.other.example.com",
        "https:/other.example.com",
        "pr://git.other.example.com/o/r/1",
        "mr://group/project/3",
        "ssh://docs.example.com.evil.example/x",
        "https://$$HOST$$/a",
        "https://docs.example.com/$$KEY$$",
        "[\"a.txt\", \"https://other.example.com\"]",
        // A list written as text counts by its entries, as omp reads it.
        "[\"https:\\/\\/other.example.com/a\"]",
        "[\"\\u0068ttps://other.example.com/a\"]",
        "a.txt https://docs.example.com https://other.example.com",
    ] {
        assert_eq!(says(docs(), "read", &read(path)), Verdict::Ask, "{path}");
        assert!(
            refused(&says(
                Desk {
                    nobody: true,
                    ..docs()
                },
                "read",
                &read(path)
            )),
            "{path}"
        );
    }
    // Every tool with a place, also one that removes.
    let other = "https://other.example.com/x";
    assert_eq!(
        says(
            docs(),
            "grep",
            &json!({ "pattern": "a", "paths": ["src", other] })
        ),
        Verdict::Ask
    );
    assert_eq!(
        says(docs(), "glob", &json!({ "pattern": other })),
        Verdict::Ask
    );
    assert_eq!(says(docs(), "delete", &read(other)), Verdict::Ask);
    assert!(allowed(&says(
        docs(),
        "grep",
        &json!({ "pattern": other, "path": "src" })
    )));
}

#[test]
fn a_session_that_must_reach_no_public_site_opens_none() {
    let cui = || Desk {
        inside: Some(BTreeSet::from(["dgx.example.internal".to_owned()])),
        ..knows(&["docs.example.com", "localhost", "dgx.example.internal"])
    };
    let page = |url: &str| json!({ "url": url });
    let confined = |tool: &str, arguments: Value| in_session(cui(), "cui", Some(tool), &arguments);
    assert!(refused(&confined("web_search", json!({ "query": "x" }))));
    // omp names two tools, one of them a search: no name decides, and the session stays in.
    for names in [["web_search", "read"], ["read", "web_search"]] {
        let names = names.map(str::to_owned);
        let query = json!({ "query": "x" });
        let mut request = Request::new("cui");
        request.names = &names;
        request.kind = Some("search");
        request.announced = true;
        request.arguments = Some(&query);
        assert!(refused(&Rules(cui()).judge(request)), "{names:?}");
    }
    assert!(refused(&confined(
        "fetch",
        page("https://docs.example.com/a")
    )));
    assert!(refused(&confined("fetch", json!({}))));
    assert!(refused(&confined(
        "mcp__x__get",
        page("https://docs.example.com/a")
    )));
    // What stays inside goes by the usual rules.
    assert!(allowed(&confined("fetch", page("http://localhost:3000/"))));
    assert!(allowed(&confined(
        "browser_open",
        page("https://dgx.example.internal/x")
    )));
    assert_eq!(
        confined("browser_open", page("file:///home/u/a.html")),
        Verdict::Ask
    );
    // A tool for files opens no address at all then, and still reads files.
    assert!(refused(&confined(
        "read",
        json!({ "path": "http://localhost:3000/a" })
    )));
    assert!(allowed(&confined("read", json!({ "path": "src/a.rs" }))));
    // Another session of the same engine is not confined.
    assert!(allowed(&says(
        cui(),
        "fetch",
        &page("https://docs.example.com/a")
    )));
}

#[test]
fn only_what_a_person_may_keep_for_good_is_kept() {
    let rules = Rules(Desk::default());
    let asked = |line: &str| {
        let arguments = bash(line);
        let mut request = Request::new("s1");
        request.tool = Some("bash");
        request.arguments = Some(&arguments);
        command(rules.judge(request))
    };
    rules.remember(&asked("npm install a"), Meaning::Program);
    rules.remember(&asked("sudo rm -rf /"), Meaning::Program);
    rules.remember(&asked("a | b > c"), Meaning::Program);
    rules.remember(&asked("npm install a"), Meaning::Turn);
    assert_eq!(*rules.0.kept.lock().expect("kept"), ["npm"]);
    rules.remember(&asked("npm install a"), Meaning::Everything);
    assert_eq!(*rules.0.kept.lock().expect("kept"), ["npm", "*"]);
}

#[test]
fn an_address_with_a_limit_of_calls_is_a_persons_in_a_loop() {
    let page = json!({ "url": "https://counted.example.com/a" });
    let desk = |in_a_loop| Desk {
        context: WhitelistContext {
            project: None,
            r#loop: Some(in_a_loop),
        },
        ..knows(&["docs.example.com"])
    };
    assert!(allowed(&says(desk(false), "fetch", &page)));
    assert_eq!(says(desk(true), "fetch", &page), Verdict::Ask);
    let docs = json!({ "url": "https://docs.example.com/a" });
    assert!(allowed(&says(desk(true), "fetch", &docs)));
}

#[test]
fn a_refusal_with_nobody_there_says_why() {
    let why = |desk: Desk, tool: Option<&str>, line: &str| match in_session(
        desk,
        "s1",
        tool,
        &bash(line),
    ) {
        Verdict::Refuse { reason } => reason,
        other => panic!("not refused: {other:?}"),
    };
    let denied = Desk {
        commands: ExecStore {
            deny_programs: vec!["git".into()],
            ..ExecStore::default()
        },
        ..nobody()
    };
    assert_eq!(
        why(denied, Some("bash"), "git status"),
        "git is denied by your organization's policy, and nobody is there to answer"
    );
    assert_eq!(
        why(nobody(), None, "ls"),
        "a call without a tool name needs a person, and nobody is there to answer"
    );
}
