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

use lucid_policy::egress_policy::{
    EgressStore, EgressVerdict, decide_egress, is_local_file_target,
};
use lucid_policy::exec_policy::{
    ExecOpts, ExecStore, ExecVerdict, UNKNOWN_PROGRAM, classify_exec_ask, exec_verdict,
    managed_denied,
};
use lucid_policy::json::Value as Rated;
use lucid_policy::lockdown_route::lockdown_egress_exempt;
use lucid_policy::managed_config::{ManagedEgressPolicy, RiskTier};
use lucid_policy::network_whitelist::{WhitelistContext, WhitelistStore};
use serde_json::Value;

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
    /// The project, and whether a loop runs.
    pub context: WhitelistContext,
}

/// What the rules read and where they keep things. Called on the thread that reads omp: every
/// method returns at once.
pub trait Policy: Send + Sync {
    /// The command rules, with the organization's limits applied.
    fn commands(&self) -> ExecStore;
    /// The network rules.
    fn network(&self) -> Network;
    /// For a session that must reach no public site: the hosts that still count as inside. None
    /// for every other session.
    fn confined(&self, session: &str) -> Option<BTreeSet<String>>;
    /// Whether a person is there to answer for `session`.
    fn person(&self, session: &str) -> bool;
    /// Whether `session` asks about every tool that changes something or is LUCID's own.
    fn asks_all(&self, session: &str) -> bool;
    /// A person allowed this program for good.
    fn keep_program(&self, program: &str);
    /// A person allowed every command for good.
    fn keep_everything(&self);
    /// Record a decision.
    fn record(&self, decision: &Decision);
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
        let call = Rated::Object(vec![("rawInput".to_owned(), rated(arguments))]);
        let Some(ask) = classify_exec_ask(&call, name) else {
            return unrated("the call carries no command that can be rated");
        };
        let class = ask.cls;
        let store = self.0.commands();
        let attended = self.0.person(request.session);
        let opts = ExecOpts {
            unattended: !attended,
            turn_allowed: false,
        };
        let denied = managed_denied(&store, &class);
        match exec_verdict(&store, &class, opts) {
            ExecVerdict::Block => refuse(format!(
                "{}, and nobody is there to answer",
                denied.as_deref().unwrap_or(&class.reason)
            )),
            // What has no name is not allowed by a rule, whatever its command looks like.
            ExecVerdict::Allow if request.tool.is_some() => allow(&class.reason),
            ExecVerdict::Allow | ExecVerdict::Prompt if !attended => {
                refuse("a call without a tool name needs a person, and nobody is there to answer")
            }
            ExecVerdict::Allow | ExecVerdict::Prompt => {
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
        }
    }

    /// Whether the network rules allow `address` without a person. The organization's host lists
    /// are read by the same decision.
    fn open(network: &Network, address: &Address) -> bool {
        let Address::Site(address) = address else {
            return false;
        };
        let site = places::site(address);
        let managed = network.managed.as_ref();
        !is_local_file_target(&site)
            && decide_egress(
                &site,
                &network.context,
                managed,
                &network.whitelist,
                &network.hosts,
            )
            .verdict
                == EgressVerdict::Allow
    }

    /// A call that reaches out; None when it does not.
    fn outside(&self, request: &Request<'_>, class: Class) -> Option<Verdict> {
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
            // A search is public whatever it carries, and a tool that opens files opens no
            // address at all then.
            let never = places_tool || class == Class::Search;
            if never || addresses.is_empty() || !addresses.iter().all(stays) {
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
            // A query is no host, so no site decision applies to it.
            return Some(if network.whitelist.posture.allow_web_search {
                allow("web search is switched on")
            } else {
                ask
            });
        }
        let allowed = !addresses.is_empty() && addresses.iter().all(|a| Self::open(&network, a));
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
        if class == Class::Command || (request.tool.is_none() && carries_a_command) {
            return self.command(request);
        }
        if let Some(verdict) = self.outside(request, class) {
            return verdict;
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

    fn remember(&self, command: &Command, meaning: Meaning) {
        match (meaning, &command.program) {
            (Meaning::Everything, _) => self.0.keep_everything(),
            (Meaning::Program, Some(program)) if !command.always_ask => {
                self.0.keep_program(program);
            }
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
