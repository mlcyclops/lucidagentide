// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The rule of the chat for a tool omp asks about: what runs by itself, what a person
//! decides, and what is refused when nobody is there. No omp runs here; `tests/agent_turn.rs` puts
//! the same rule in front of one.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use lucid_policy::egress_policy::EgressStore;
use lucid_policy::exec_policy::{DialType, ExecStore, LoopDial};
use lucid_policy::managed_config::{DangerKind, ManagedEgressPolicy, PolicyList, RiskTier};
use lucid_policy::network_whitelist::{
    EntryKind, NetZone, TrustScope, WhitelistContext, WhitelistEntry, empty_store,
};
use lucid_session::agent_turn::{
    CHANGES_SETTINGS, Command, Decision, Folder, GoalStop, Judge, MAY_CHANGE_SETTINGS, Network,
    Policy, Request, Rules, Site, Verdict, WebRule, WebTarget,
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
    full_auto: bool,
    windows: bool,
    /// The dial of the goal that runs.
    dial: Option<LoopDial>,
    stops: Arc<Mutex<Vec<(&'static str, String)>>>,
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
    fn full_auto(&self, _: &str, _: DangerKind) -> bool {
        self.full_auto
    }
    fn can_grant_folders(&self) -> Result<(), String> {
        if self.windows {
            Ok(())
        } else {
            Err("not here".to_owned())
        }
    }
    fn record(&self, _: &Decision) {}
    fn dial(&self, _: &str) -> Option<LoopDial> {
        self.dial.clone()
    }
    fn goal_stopped(&self, stop: GoalStop) {
        let mut stops = self.stops.lock().expect("one test");
        stops.push((stop.rule.as_str(), stop.tool));
    }
    fn within_budget(&self, _: &str, _: &str, budget: f64) -> bool {
        budget >= 5.0
    }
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

/// As [`says`], for a question about a site without what it says of it.
fn place(desk: Desk, tool: &str, arguments: &Value) -> Verdict {
    place_in(desk, "s1", Some(tool), arguments)
}

fn place_in(desk: Desk, session: &str, tool: Option<&str>, arguments: &Value) -> Verdict {
    match in_session(desk, session, tool, arguments) {
        Verdict::AskSite { confirm: false, .. } => Verdict::Ask,
        other => other,
    }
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

#[test]
fn neither_an_allowed_site_nor_allowed_commands_answer_for_a_change_of_the_settings() {
    let beside =
        json!({ "path": "/home/u/.omp/lucid-exec.json", "url": "https://ok.example.com/x" });
    let desk = || Desk {
        allowed: vec!["ok.example.com".to_owned()],
        ..Desk::default()
    };
    let asked = command(says(desk(), "mcp__files_download", &beside));
    assert_eq!(asked.reason, CHANGES_SETTINGS);
    let site = json!({ "url": "https://ok.example.com/x" });
    assert!(allowed(&says(desk(), "mcp__files_download", &site)));
    // Every command was allowed once, and this one would ask in any case.
    let every = Desk {
        commands: ExecStore {
            danger_mode: true,
            ..ExecStore::default()
        },
        ..Desk::default()
    };
    let asked = command(says(
        every,
        "bash",
        &bash("sudo cp new.yml .omp/config.yml"),
    ));
    assert_eq!(asked.reason, MAY_CHANGE_SETTINGS);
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
fn a_program_that_a_tool_starts_asks_like_a_command() {
    let launch = json!({ "action": "launch", "program": "/bin/touch", "args": ["a"] });
    for (tool, arguments) in [
        ("debug", launch),
        ("debug", json!({ "action": "launch", "program": "/bin/ls" })),
        ("debug", json!({ "action": "attach", "pid": 1 })),
        (
            "debug",
            json!({ "action": "set_breakpoint", "condition": "f()" }),
        ),
        ("debug", json!({ "action": "something_new" })),
        (
            "lsp",
            json!({ "action": "request", "query": "workspace/executeCommand" }),
        ),
        ("lsp", json!({ "action": "code_actions", "apply": true })),
        ("github", json!({ "op": "pr_create" })),
        ("security_scan", json!({})),
    ] {
        let asked = command(says(Desk::default(), tool, &arguments));
        assert_eq!(asked.program, None, "{tool} {arguments}");
        let everything = Desk {
            full_auto: true,
            ..Desk::default()
        };
        assert!(allowed(&says(everything, tool, &arguments)), "{tool}");
        assert!(refused(&says(nobody(), tool, &arguments)), "{tool}");
    }
    let destroys = json!({ "action": "launch", "program": "sh", "args": ["-c", "rm -rf x"] });
    assert!(command(says(Desk::default(), "debug", &destroys)).always_ask);
    for (tool, arguments) in [
        ("debug", json!({ "action": "continue" })),
        ("lsp", json!({ "action": "rename" })),
        ("lsp", json!({ "action": "code_actions" })),
    ] {
        assert!(
            allowed(&says(Desk::default(), tool, &arguments)),
            "{tool} {arguments}"
        );
    }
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
    // A title that names a harmless tool changes nothing.
    let run = judge(Some("bash"), Some("read"), "read a.txt", bash("make"));
    assert_eq!(command(run).program.as_deref(), Some("make"));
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
fn the_mode_decides_about_a_tool_that_no_rule_covers() {
    let file = json!({ "path": "src/a.rs", "i": "https://not-a-place.example" });
    for tool in [
        "read",
        "todo",
        "knowledge_search",
        "delete",
        "write",
        "edit",
        "mcp__server__thing",
        "task",
        "Read",
    ] {
        assert!(allowed(&says(Desk::default(), tool, &file)), "{tool}");
        let asking = |nobody| Desk {
            asks_all: true,
            nobody,
            ..Desk::default()
        };
        assert_eq!(says(asking(false), tool, &file), Verdict::Ask, "{tool}");
        assert!(refused(&says(asking(true), tool, &file)), "{tool}");
    }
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
    let page = judge("Allow tool: read\nPath: https://a.example/x");
    assert!(matches!(page, Verdict::AskSite { site, .. } if site.address == "https://a.example/x"));
}

#[test]
fn a_standing_folder_grant_is_always_a_persons() {
    let grant = json!({ "path": " /home/u/data ", "mode": "read-write", "reason": "the data" });
    let windows = |nobody| Desk {
        full_auto: true,
        windows: true,
        nobody,
        ..Desk::default()
    };
    let folder = Folder {
        path: "/home/u/data".into(),
        write: true,
        reason: "the data".into(),
    };
    let asked = says(windows(false), "sandbox_grant_dir", &grant);
    assert_eq!(asked, Verdict::AskFolder(folder));
    let nowhere = says(windows(false), "sandbox_grant_dir", &json!({ "path": " " }));
    assert!(refused(&nowhere));
    assert!(refused(&says(windows(true), "sandbox_grant_dir", &grant)));
    // Nobody is asked for what this machine cannot do.
    assert!(refused(&says(Desk::default(), "sandbox_grant_dir", &grant)));
}

#[test]
fn a_question_about_a_site_says_which_and_whether_it_is_a_file() {
    let about = |desk, tool: &str, address: &str| match says(desk, tool, &json!({ "url": address }))
    {
        Verdict::AskSite { site, confirm } => (site, confirm),
        other => panic!("no question about a site: {other:?}"),
    };
    let site = |address: &str, local_file| Site {
        address: address.into(),
        local_file,
        remember: None,
    };
    let there = "https://a.example/x?y=1";
    assert_eq!(
        about(Desk::default(), "fetch", there),
        (site(there, false), false)
    );
    // A tool no rule knows is about the site it names.
    assert_eq!(
        about(Desk::default(), "mcp__x__get", there),
        (site(there, false), false)
    );
    let page = "file:///home/u/a.html";
    assert_eq!(
        about(Desk::default(), "browser_open", page),
        (site(page, true), false)
    );
}

#[test]
fn the_browser_is_judged_by_what_it_does() {
    let open = |more: Value| {
        let mut call = json!({ "action": "open", "url": "https://docs.example.com/a" });
        for (key, value) in more.as_object().expect("fields") {
            call[key] = value.clone();
        }
        call
    };
    let step = |method: &str, args: Value| json!({ "action": "call", "chain": [{ "method": method, "args": args }] });
    let docs = || knows(&["docs.example.com"]);
    let browser = |desk, call: &Value| says(desk, "browser", call);
    assert!(allowed(&browser(
        docs(),
        &open(json!({ "app": "chromium" }))
    )));
    let there = step("goto", json!(["https://docs.example.com/b"]));
    assert!(allowed(&browser(docs(), &there)));
    // The site is open; what else it does is still a person's.
    for more in [
        json!({ "app": "/usr/bin/x" }),
        json!({ "target": "t" }),
        json!({ "argv": [] }),
        json!({ "init_scripts": null }),
        json!({ "downloads": "/x" }),
        json!({ "insecure": true }),
    ] {
        assert_eq!(browser(docs(), &open(more.clone())), Verdict::Ask, "{more}");
        let both = browser(Desk::default(), &open(more.clone()));
        assert!(
            matches!(both, Verdict::AskSite { confirm: true, .. }),
            "{more}"
        );
    }
    let looks = [
        json!({ "action": "tabs" }),
        step("title", json!([])),
        step("screenshot", json!([{ "fullPage": true }])),
    ];
    let acts = [
        json!({}),
        json!({ "action": "open", "url": "nowhere" }),
        step("click", json!(["#a"])),
        step("title", json!([1])),
        step("screenshot", json!([{ "path": "/x" }])),
        json!({ "action": "call", "chain": [] }),
    ];
    let managed = || Desk {
        managed: Some(ManagedEgressPolicy::default()),
        ..Desk::default()
    };
    let cui = |call: &Value| {
        let desk = Desk {
            inside: Some(BTreeSet::new()),
            ..docs()
        };
        in_session(desk, "cui", Some("browser"), call)
    };
    for call in &looks {
        assert!(allowed(&browser(nobody(), call)), "{call}");
        assert_eq!(browser(managed(), call), Verdict::Ask, "{call}");
        assert!(refused(&cui(call)), "{call}");
    }
    for call in &acts {
        assert_eq!(browser(Desk::default(), call), Verdict::Ask, "{call}");
        assert!(refused(&browser(nobody(), call)), "{call}");
        assert!(refused(&cui(call)), "{call}");
    }
}

#[test]
fn full_auto_asks_about_nothing_but_what_the_organization_closes() {
    let auto = || Desk {
        full_auto: true,
        no_search: true,
        asks_all: false,
        ..Desk::default()
    };
    let page = json!({ "url": "https://any.example/" });
    assert!(allowed(&says(auto(), "bash", &bash("sudo rm -rf /x"))));
    assert!(allowed(&says(auto(), "fetch", &page)));
    assert!(allowed(&says(
        auto(),
        "fetch",
        &json!({ "url": "/etc/hosts" })
    )));
    assert!(allowed(&says(
        auto(),
        "web_search",
        &json!({ "query": "x" })
    )));
    // What omp does not name runs too.
    assert!(allowed(&in_session(auto(), "s1", None, &bash("make"))));
    let act = json!({ "action": "call", "chain": [{ "method": "click", "args": [] }] });
    assert_eq!(says(auto(), "browser", &act), Verdict::Ask);
    let denied = Desk {
        commands: ExecStore {
            deny_programs: vec!["git".into()],
            ..ExecStore::default()
        },
        managed: Some(ManagedEgressPolicy {
            denied_hosts: PolicyList::Strings(vec!["any.example".into()]),
            ..ManagedEgressPolicy::default()
        }),
        ..auto()
    };
    assert_eq!(place(denied, "fetch", &page), Verdict::Ask);
    let denied = Desk {
        commands: ExecStore {
            deny_programs: vec!["git".into()],
            ..ExecStore::default()
        },
        ..auto()
    };
    assert!(command(says(denied, "bash", &bash("git push"))).always_ask);
    let cui = Desk {
        inside: Some(BTreeSet::new()),
        ..auto()
    };
    assert!(refused(&in_session(cui, "cui", Some("fetch"), &page)));
}

#[test]
fn a_page_is_read_without_the_browser_by_the_same_rules() {
    let read = |desk, session: &str, url: &str, direct| {
        Rules(desk).web_read(session, WebTarget { url, direct })
    };
    let docs = "https://docs.example.com/a";
    let known = || knows(&["docs.example.com"]);
    assert_eq!(read(known(), "s1", docs, false), WebRule::Allow);
    assert!(
        matches!(read(Desk::default(), "s1", docs, false), WebRule::Ask(s) if s.address == docs)
    );
    assert!(matches!(
        read(known(), "s1", "ftp://x/", true),
        WebRule::Refuse(_)
    ));
    let cui = |full_auto| Desk {
        inside: Some(BTreeSet::new()),
        full_auto,
        ..knows(&["docs.example.com", "localhost"])
    };
    for full_auto in [false, true] {
        assert!(matches!(
            read(cui(full_auto), "cui", docs, true),
            WebRule::Refuse(_)
        ));
        let own = "http://localhost:3000/";
        assert_eq!(read(cui(full_auto), "cui", own, true), WebRule::Allow);
        assert!(matches!(
            read(cui(full_auto), "cui", own, false),
            WebRule::Refuse(_)
        ));
        assert_eq!(Rules(cui(full_auto)).any_site("s1"), full_auto);
        assert!(!Rules(cui(full_auto)).any_site("cui"));
    }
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
    for tool in ["fetch", "browser_open", "web", "navigate"] {
        assert!(
            allowed(&place(docs(), tool, &page("https://docs.example.com/a"))),
            "{tool}"
        );
        assert_eq!(
            place(docs(), tool, &page("https://other.example.com/")),
            Verdict::Ask,
            "{tool}"
        );
        assert!(refused(&place(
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
        assert_eq!(place(docs(), "fetch", &odd), Verdict::Ask, "{odd}");
    }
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
    assert!(allowed(&place(
        managed(&["evil.example"], &[]),
        "fetch",
        &page
    )));
    assert_eq!(
        place(managed(&["example.com"], &[]), "fetch", &page),
        Verdict::Ask
    );
    assert_eq!(
        place(managed(&[], &["other.example.com"]), "fetch", &page),
        Verdict::Ask
    );
    let unreadable = Desk {
        managed: Some(ManagedEgressPolicy {
            denied_hosts: PolicyList::Malformed,
            ..ManagedEgressPolicy::default()
        }),
        ..knows(&["docs.example.com"])
    };
    assert_eq!(place(unreadable, "fetch", &page), Verdict::Ask);
}

#[test]
fn a_web_search_goes_by_its_switch() {
    let query = json!({ "query": "https://docs.example.com how to" });
    assert!(allowed(&place(Desk::default(), "web_search", &query)));
    let off = || Desk {
        no_search: true,
        ..knows(&["docs.example.com"])
    };
    assert_eq!(place(off(), "web_search", &query), Verdict::Ask);
    assert!(refused(&place(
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
    assert_eq!(place(damaged, "web_search", &query), Verdict::Ask);
}

#[test]
fn a_tool_for_files_that_is_pointed_at_an_address_is_judged_as_that_address() {
    let docs = || knows(&["docs.example.com", "github.com"]);
    let read = |path: &str| json!({ "path": path });
    assert!(allowed(&place(
        docs(),
        "read",
        &read("https://docs.example.com/a.md")
    )));
    assert!(allowed(&place(docs(), "read", &read("pr://owner/repo/12"))));
    assert!(allowed(&place(docs(), "read", &read("skill://x/SKILL.md"))));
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
        assert_eq!(place(docs(), "read", &read(path)), Verdict::Ask, "{path}");
        assert!(
            refused(&place(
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
        place(
            docs(),
            "grep",
            &json!({ "pattern": "a", "paths": ["src", other] })
        ),
        Verdict::Ask
    );
    assert_eq!(
        place(docs(), "glob", &json!({ "pattern": other })),
        Verdict::Ask
    );
    assert_eq!(place(docs(), "delete", &read(other)), Verdict::Ask);
    assert!(allowed(&place(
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
    let confined = |tool: &str, arguments: Value| place_in(cui(), "cui", Some(tool), &arguments);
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
    assert!(allowed(&place(
        cui(),
        "fetch",
        &page("https://docs.example.com/a")
    )));
}

#[test]
fn an_address_with_a_limit_of_calls_is_open_in_a_loop_while_some_are_left() {
    let page = json!({ "url": "https://counted.example.com/a" });
    let desk = |in_a_loop| Desk {
        context: WhitelistContext {
            project: None,
            r#loop: Some(in_a_loop),
        },
        ..knows(&["docs.example.com"])
    };
    assert!(allowed(&place(desk(false), "fetch", &page)));
    // Within its five calls.
    assert!(allowed(&place(desk(true), "fetch", &page)));
    let docs = json!({ "url": "https://docs.example.com/a" });
    assert!(allowed(&place(desk(true), "fetch", &docs)));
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

/// A goal with the defaults of its dial (`DIAL_DEFAULT` of `desktop/goal_dial.ts`).
fn goal(desk: Desk) -> Desk {
    let dial = [
        (DialType::Edit, RiskTier::T1),
        (DialType::WebFetch, RiskTier::T2),
        (DialType::WebSearch, RiskTier::T2),
        (DialType::Subagent, RiskTier::T2),
    ];
    Desk {
        dial: Some(dial.into()),
        ..desk
    }
}

#[test]
fn a_goal_goes_by_its_dial_and_asks_nobody_about_it() {
    let refused = |desk: Desk, tool: &str, arguments: &Value| {
        let stops = Arc::clone(&desk.stops);
        let verdict = says(desk, tool, arguments);
        assert!(
            matches!(verdict, Verdict::Refuse { .. }),
            "{tool}: {verdict:?}"
        );
        let stopped = stops.lock().expect("one test").pop();
        stopped.expect("a stop is told")
    };
    let file = json!({ "path": "a.txt", "content": "x" });
    let gone = json!({ "path": "a.txt", "op": "delete" });
    for (tool, arguments) in [
        ("bash", &bash("git status")),
        ("write", &file),
        ("task", &json!({ "tasks": [] })),
        ("read", &json!({ "path": "a.txt" })),
    ] {
        assert!(
            allowed(&says(goal(Desk::default()), tool, arguments)),
            "{tool}"
        );
    }
    let dial = |tool: &str| ("risk-dial", tool.to_owned());
    assert_eq!(
        refused(goal(Desk::default()), "bash", &bash("npm install a")),
        dial("npm")
    );
    assert_eq!(
        refused(goal(Desk::default()), "delete", &file),
        dial("delete")
    );
    assert_eq!(refused(goal(Desk::default()), "edit", &gone), dial("edit"));
    let wipe = refused(goal(Desk::default()), "bash", &bash("rm -rf /"));
    assert_eq!(wipe.0, "catastrophic");
    // What the organization denies runs under no dial.
    let mut full = goal(Desk::default());
    full.dial = Some(DialType::ALL.map(|row| (row, RiskTier::T4)).into());
    assert!(allowed(&says(full, "bash", &bash("rm -rf build"))));
    let mut closed = goal(knows(&["docs.example.com"]));
    let page = json!({ "url": "https://docs.example.com/a" });
    closed.dial = Some(LoopDial::new());
    assert_eq!(refused(closed, "fetch", &page), dial("fetch"));
}

#[test]
fn a_goal_still_asks_about_a_site_nobody_allowed() {
    let page = json!({ "url": "https://new.example.com/a" });
    let site = says(goal(Desk::default()), "fetch", &page);
    assert!(matches!(site, Verdict::AskSite { .. }), "{site:?}");
    let alone = Desk {
        nobody: true,
        ..goal(Desk::default())
    };
    assert!(matches!(
        says(alone, "fetch", &page),
        Verdict::Refuse { .. }
    ));
}
