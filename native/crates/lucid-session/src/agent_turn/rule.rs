// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Who may say yes to a tool: the [`Judge`] of the chat.
//!
//! One decision for every question omp sends, whichever way it asks. The exact name of the tool
//! decides, its kind only where omp names none, a title never. A command is rated by
//! `lucid_policy::exec_policy`, an address by `lucid_policy::egress_policy`. What no rule settles
//! goes to a person; with nobody there it is refused.
//!
//! Nothing is allowed here that has no name: a call omp does not name is put to a person however
//! harmless it looks.

use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use lucid_policy::egress_policy::{
    EgressStore, EgressVerdict, decide_egress, default_egress_path, is_local_file_target,
    load_egress,
};
use lucid_policy::exec_policy::{
    ExecOpts, ExecRisk, ExecStore, ExecVerdict, UNKNOWN_PROGRAM, classify_exec_ask,
    default_exec_path, denies, exec_store, exec_verdict, load_exec, managed_denied, save_exec,
    starts_a_program,
};
use lucid_policy::json::Value as Rated;
use lucid_policy::lockdown_route::lockdown_egress_exempt;
use lucid_policy::managed_config::{
    ManagedConfig, ManagedEgressPolicy, RiskTier, managed_policy_now,
};
use lucid_policy::network_whitelist::{
    EgressPosture, WhitelistContext, WhitelistStore, default_whitelist_path, empty_store,
    load_whitelist,
};
use serde_json::Value;

use super::own_settings::{self, CHANGES_SETTINGS, MAY_CHANGE_SETTINGS, Named};
use super::places::{self, Address};
use super::{Command, Decision, Judge, Meaning, Request, Verdict};

/// The network rules as they stand.
#[derive(Debug, Clone)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct Network {
    /// The organization's host lists.
    pub managed: Option<ManagedEgressPolicy>,
    /// The user's whitelist, with the web-search switch.
    pub whitelist: WhitelistStore,
    /// The user's standing answers per host.
    pub hosts: EgressStore,
}

impl Network {
    /// The policy in force and the user's files, read now. Without a home folder nothing is known
    /// of them, and every host asks.
    fn in_force() -> Self {
        let whitelist = default_whitelist_path().map(|path| load_whitelist(&path));
        let hosts = default_egress_path().map(|path| load_egress(&path));
        Self {
            managed: managed_policy_now()
                .policy
                .config()
                .and_then(ManagedConfig::egress_policy),
            whitelist: whitelist.unwrap_or_else(|| WhitelistStore {
                posture: EgressPosture {
                    allow_all: false,
                    allow_web_search: false,
                },
                unreadable: true,
                ..empty_store()
            }),
            hosts: hosts.unwrap_or_else(|| EgressStore {
                unreadable: true,
                ..EgressStore::default()
            }),
        }
    }
}

/// Change the user's standing answers about commands. What the organization limits is not written.
fn keep(change: impl FnOnce(&mut ExecStore)) {
    static ONE_WRITER: Mutex<()> = Mutex::new(());
    let _one = ONE_WRITER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(path) = default_exec_path() {
        let mut store = load_exec(&path);
        change(&mut store);
        save_exec(&path, &store);
    }
}

/// What the rules read and where they keep things. Called on the thread that reads omp: every
/// method returns at once.
///
/// The rules themselves are those of `lucid-policy`: the policy in force and the user's files, read
/// at every question, so a change counts from the next one on. The app says what only it knows
/// about a session.
pub trait Policy: Send + Sync {
    /// For a session that must reach no public site: the hosts that still count as inside. None
    /// for every other session.
    fn confined(&self, session: &str) -> Option<BTreeSet<String>>;
    /// Whether a person is there to answer for `session`.
    fn person(&self, session: &str) -> bool;
    /// Whether `session` asks about every tool that changes something or is LUCID's own.
    fn asks_all(&self, session: &str) -> bool;
    /// The project of `session`, and whether a loop runs in it.
    fn context(&self, session: &str) -> WhitelistContext;
    /// Record a decision.
    fn record(&self, decision: &Decision);

    /// The command rules, with the organization's limits applied.
    fn commands(&self) -> ExecStore {
        exec_store()
    }
    /// The network rules.
    fn network(&self) -> Network {
        Network::in_force()
    }
    /// A person allowed this program for good.
    fn keep_program(&self, program: &str) {
        keep(|store| {
            if !store.allow_programs.iter().any(|p| p == program) {
                store.allow_programs.push(program.to_owned());
            }
        });
    }
    /// A person allowed every command for good.
    fn keep_everything(&self) {
        keep(|store| store.danger_mode = true);
    }
}

/// The [`Judge`] over a [`Policy`].
pub struct Rules<P>(pub P);

impl<P> fmt::Debug for Rules<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rules").finish_non_exhaustive()
    }
}

/// What a tool does, by its exact name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// It runs a command or code.
    Command,
    /// It searches the web.
    Search,
    /// It opens an address.
    Network,
    /// It only looks at places, which are files unless one is an address.
    Look,
    /// It changes places.
    Change,
    /// It removes or moves a file.
    Removal,
    /// It asks for a folder for good.
    FolderGrant,
    /// One of LUCID's own, with a rule in its own card or route.
    Own,
    /// It only looks, at nothing outside.
    Quiet,
    /// No rule knows it.
    Unknown,
}

/// LUCID's own tools.
const OWN: [&str; 43] = [
    "agent_builder_open",
    "artifact_count",
    "artifact_find",
    "artifact_lookup",
    "artifact_slice",
    "artifact_track",
    "browser_click",
    "browser_close",
    "browser_drag",
    "browser_keys",
    "browser_run",
    "browser_screenshot",
    "browser_scroll",
    "browser_type",
    "checkin_peers",
    "checkin_send",
    "codegraph_query",
    "design_apply",
    "design_read",
    "design_request",
    "drift_apply",
    "drift_export",
    "drift_read",
    "drift_status",
    "fleet_status",
    "img2threejs_assess",
    "img2threejs_generate",
    "img2threejs_probe",
    "img2threejs_state",
    "img2threejs_validate",
    "knowledge_search",
    "memory_recall",
    "memory_retain",
    "openfilm_job",
    "openfilm_look",
    "openfilm_render",
    "preview_click",
    "preview_inspect",
    "preview_open",
    "preview_screenshot",
    "preview_type",
    "request_secret",
    "slash_command_create",
];

fn class_of(tool: Option<&str>, kind: Option<&str>) -> Class {
    let Some(tool) = tool else {
        // omp names no tool: its kind says what the call is, and a person decides.
        return match kind {
            Some("execute") => Class::Command,
            Some("fetch") => Class::Network,
            Some("read" | "search") => Class::Look,
            Some("edit") => Class::Change,
            Some("delete" | "move") => Class::Removal,
            _ => Class::Unknown,
        };
    };
    match tool {
        "bash" | "eval" | "shell" | "execute" | "terminal" => Class::Command,
        "web_search" | "web-search" => Class::Search,
        "browser" | "browser_open" | "web" | "fetch" | "navigate" => Class::Network,
        "read" | "grep" | "ast_grep" | "find" | "glob" => Class::Look,
        "write" | "edit" | "ast_edit" => Class::Change,
        "delete" | "move" => Class::Removal,
        "sandbox_grant_dir" => Class::FolderGrant,
        "todo" | "wait" => Class::Quiet,
        _ if OWN.contains(&tool) => Class::Own,
        _ => Class::Unknown,
    }
}

/// The arguments as the command rating reads them.
fn rated(value: &Value) -> Rated {
    match value {
        Value::Null => Rated::Null,
        Value::Bool(b) => Rated::Bool(*b),
        Value::Number(n) => Rated::Number(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => Rated::String(s.clone()),
        Value::Array(list) => Rated::Array(list.iter().map(rated).collect()),
        Value::Object(fields) => {
            Rated::Object(fields.iter().map(|(k, v)| (k.clone(), rated(v))).collect())
        }
    }
}

fn rank(tier: RiskTier) -> u8 {
    match tier {
        RiskTier::T0 => 0,
        RiskTier::T1 => 1,
        RiskTier::T2 => 2,
        RiskTier::T3 => 3,
        RiskTier::T4 => 4,
    }
}

/// A change of the settings: asked every time, and no answer stands for the next one.
fn settings_change(reason: &str) -> Verdict {
    Verdict::AskCommand(Command {
        program: None,
        reason: reason.to_owned(),
        always_ask: true,
        programs: Vec::new(),
        reach: rank(RiskTier::T4),
    })
}

fn allow(reason: &str) -> Verdict {
    Verdict::Allow {
        reason: reason.to_owned(),
    }
}

fn refuse(reason: impl Into<String>) -> Verdict {
    Verdict::Refuse {
        reason: reason.into(),
    }
}

/// The address a tool that is no file tool is pointed at. A search query is none.
fn target(arguments: Option<&Value>) -> Option<&str> {
    let arguments = arguments?;
    ["url", "href", "uri", "link"]
        .into_iter()
        .filter_map(|key| arguments.get(key)?.as_str())
        .map(str::trim)
        .find(|address| !address.is_empty())
}

/// omp asks because the user set a folder to ask every time.
fn restricted_folder(description: Option<&str>) -> bool {
    let mut lines = description.unwrap_or_default().lines();
    lines.any(|line| line.starts_with("Reason: Restricted folder:"))
}

fn web(address: &str) -> bool {
    let starts = |p: &str| {
        address
            .get(..p.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(p))
    };
    starts("http://") || starts("https://")
}

impl<P: Policy> Rules<P> {
    /// Ask a person, or refuse when nobody is there.
    fn person(&self, request: &Request<'_>, verdict: Verdict) -> Verdict {
        if self.0.person(request.session) {
            verdict
        } else {
            refuse("this needs a person's decision, and nobody is there to answer")
        }
    }

    fn command(&self, request: &Request<'_>) -> Verdict {
        let unrated = |reason: &str| {
            let command = Command {
                program: None,
                reason: reason.to_owned(),
                always_ask: true,
                programs: Vec::new(),
                reach: rank(RiskTier::T4),
            };
            self.person(request, Verdict::AskCommand(command))
        };
        let Some(arguments) = request.arguments else {
            return unrated("omp does not give the command, so it cannot be rated");
        };
        let name = request.tool.unwrap_or("execute");
        let call = Rated::Object(vec![
            ("kind".to_owned(), Rated::String(name.to_owned())),
            ("rawInput".to_owned(), rated(arguments)),
        ]);
        let Some(ask) = classify_exec_ask(&call, name) else {
            return unrated("the call carries no command that can be rated");
        };
        let class = ask.cls;
        let folder = self.0.context(request.session).project.unwrap_or_default();
        let folder = Path::new(&folder);
        let named = (class.risk != ExecRisk::Safe)
            .then(|| own_settings::named_in(&ask.shown, folder))
            .flatten();
        // The places count whatever the command is rated: a harmless `command` beside a `path` hides nothing.
        if named == Some(Named::Points) || own_settings::changed_by(request.tool, arguments, folder)
        {
            return self.person(request, settings_change(CHANGES_SETTINGS));
        }
        let store = self.0.commands();
        // Only a name says so: auto mode goes on, unless something else wants a person.
        if named == Some(Named::Doubt)
            && !class.always_prompt
            && managed_denied(&store, &class).is_none()
        {
            return self.person(request, settings_change(MAY_CHANGE_SETTINGS));
        }
        let attended = self.0.person(request.session);
        let opts = ExecOpts {
            unattended: !attended,
            turn_allowed: false,
        };
        let verdict = exec_verdict(&store, &class, opts);
        if verdict == ExecVerdict::Allow && request.tool.is_some() {
            return allow(&class.reason);
        }
        let denied = managed_denied(&store, &class);
        if !attended {
            // What has no name is not allowed by a rule, whatever its command looks like.
            let why = if verdict == ExecVerdict::Allow {
                "a call without a tool name needs a person"
            } else {
                denied.as_deref().unwrap_or(&class.reason)
            };
            return refuse(format!("{why}, and nobody is there to answer"));
        }
        let told = !class.programs.iter().any(|p| p == UNKNOWN_PROGRAM);
        let always_ask = class.always_prompt || denied.is_some() || request.tool.is_none();
        Verdict::AskCommand(Command {
            // No name stands for a command that cannot be allowed by name.
            program: class.key.filter(|_| !class.starts_program && !always_ask),
            reason: denied.unwrap_or(class.reason),
            always_ask,
            programs: if told { class.programs } else { Vec::new() },
            reach: rank(class.tier),
        })
    }

    /// Whether the network rules allow `address` without a person. The same decision reads the
    /// organization's host lists, and asks about an address without a host, as a file has none.
    fn open(network: &Network, context: &WhitelistContext, address: &Address) -> bool {
        let Address::Site(address) = address else {
            return false;
        };
        let managed = network.managed.as_ref();
        let (whitelist, hosts) = (&network.whitelist, &network.hosts);
        let site = places::site(address);
        let decision = decide_egress(&site, context, managed, whitelist, hosts);
        // Nobody counts the calls of a loop here, so an entry with a limit allows none of them.
        let limited = decision.entry.is_some_and(|e| e.call_budget.is_some());
        decision.verdict == EgressVerdict::Allow && !(limited && context.r#loop == Some(true))
    }

    /// A call that reaches out; None when it does not.
    fn outside(&self, request: &Request<'_>, class: Class) -> Option<Verdict> {
        // Names that differ decide nothing, but one that reaches out is enough to keep a confined
        // session in.
        let reaching = request
            .names
            .iter()
            .any(|n| matches!(class_of(Some(n), None), Class::Search | Class::Network));
        if request.tool.is_none() && reaching && self.0.confined(request.session).is_some() {
            return Some(refuse(
                "web access is blocked: this session must reach no public site",
            ));
        }
        let places_tool = matches!(class, Class::Look | Class::Change | Class::Removal);
        let addresses: Vec<Address> = match (class, request.arguments) {
            (Class::Search, _) => Vec::new(),
            (_, Some(arguments)) if places_tool => {
                places::named(request.tool.or(request.kind).unwrap_or_default(), arguments)
            }
            // omp gave no arguments: its own text is all there is to read.
            (_, None) if places_tool => places::addresses(request.description.unwrap_or_default()),
            _ => target(request.arguments)
                .map(|address| Address::Site(address.to_owned()))
                .into_iter()
                .collect(),
        };
        let reaches_out = match class {
            Class::Search | Class::Network => true,
            Class::Unknown => addresses
                .iter()
                .any(|a| matches!(a, Address::Site(s) if web(s))),
            _ => places_tool && !addresses.is_empty(),
        };
        if !reaches_out {
            return None;
        }
        if let Some(inside) = self.0.confined(request.session) {
            let stays = |address: &Address| match address {
                Address::Site(site) => {
                    is_local_file_target(site) || lockdown_egress_exempt(Some(site), &inside)
                }
                Address::Unreadable(_) => false,
            };
            // A tool that opens files opens no address at all then, and a search names none.
            if places_tool || addresses.is_empty() || !addresses.iter().all(stays) {
                return Some(refuse(
                    "web access is blocked: this session must reach no public site",
                ));
            }
        }
        let ask = self.person(request, Verdict::Ask);
        if request.tool.is_none() || class == Class::Unknown {
            return Some(ask);
        }
        let network = self.0.network();
        if class == Class::Search {
            // A query is no host, so no site decision applies to it. While a file about sites
            // cannot be read, the switch does not count.
            let readable = !network.whitelist.unreadable && !network.hosts.unreadable;
            return Some(if readable && network.whitelist.posture.allow_web_search {
                allow("web search is switched on")
            } else {
                ask
            });
        }
        let context = self.0.context(request.session);
        let allowed =
            !addresses.is_empty() && addresses.iter().all(|a| Self::open(&network, &context, a));
        Some(if allowed {
            allow("the network rules allow every address of the call")
        } else {
            ask
        })
    }

    fn decide(&self, request: &Request<'_>) -> Verdict {
        let class = class_of(request.tool, request.kind);
        let ask = || self.person(request, Verdict::Ask);
        let has = |key: &str| request.arguments.is_some_and(|a| a[key].is_string());
        let carries_a_command = ["command", "cmd", "script"].into_iter().any(has);
        let starts = request
            .tool
            .is_some_and(|tool| starts_a_program(tool, request.arguments.map(rated).as_ref()));
        if class == Class::Command || starts || (request.tool.is_none() && carries_a_command) {
            return self.command(request);
        }
        if let Some(verdict) = self.outside(request, class) {
            return verdict;
        }
        if class != Class::Look
            && let Some(arguments) = request.arguments
            && let folder = self.0.context(request.session).project.unwrap_or_default()
            && own_settings::changed_by(request.tool, arguments, Path::new(&folder))
        {
            return self.person(request, settings_change(CHANGES_SETTINGS));
        }
        let quiet = match class {
            // omp asks about a removal by itself, in every mode.
            Class::Look | Class::Quiet | Class::Own | Class::Removal => true,
            // An edit that removes its file.
            Class::Change => {
                request.tool == Some("edit") && matches!(request.kind, Some("delete" | "move"))
            }
            // A standing folder grant changes the machine, and a tool no rule knows may do
            // anything: never without a person. The others were settled above.
            Class::FolderGrant
            | Class::Unknown
            | Class::Command
            | Class::Search
            | Class::Network => false,
        };
        // What has no name is not allowed by a rule, and a folder set to ask every time asks.
        let allowed = request.tool.is_some()
            && quiet
            && !restricted_folder(request.description)
            && !self.0.asks_all(request.session);
        if allowed {
            allow("a tool that is allowed by its name")
        } else {
            ask()
        }
    }
}

impl<P: Policy> Judge for Rules<P> {
    fn judge(&self, request: Request<'_>) -> Verdict {
        self.decide(&request)
    }

    fn denied_now(&self, command: &Command) -> bool {
        let store = self.0.commands();
        command.programs.iter().any(|p| denies(&store, Some(p))) || denies(&store, None)
    }

    fn remember(&self, command: &Command, meaning: Meaning) {
        match (meaning, &command.program) {
            (Meaning::Everything, _) => self.0.keep_everything(),
            // A command that always asks has no program to keep.
            (Meaning::Program, Some(program)) => self.0.keep_program(program),
            _ => {}
        }
    }

    fn record(&self, decision: &Decision) {
        self.0.record(decision);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    /// A tool LUCID adds has to get a rule here with it, or it asks a person every time.
    #[test]
    fn every_tool_of_lucids_extensions_has_a_rule() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../harness/omp");
        let mut found = 0;
        for file in fs::read_dir(folder).expect("harness/omp") {
            let path = file.expect("an entry").path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if !name.ends_with("_extension.ts") {
                continue;
            }
            let source = fs::read_to_string(&path).expect("an extension");
            for (at, _) in source.match_indices("name: \"") {
                let tool = source[at + 7..].split('"').next().unwrap_or_default();
                let is_tool = !tool.is_empty()
                    && tool
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                if is_tool {
                    found += 1;
                    assert_ne!(
                        class_of(Some(tool), None),
                        Class::Unknown,
                        "{tool} in {name}"
                    );
                }
            }
        }
        assert!(found >= OWN.len(), "only {found} tools found");
        for tool in OWN {
            assert_eq!(class_of(Some(tool), None), Class::Own, "{tool}");
        }
    }
}
