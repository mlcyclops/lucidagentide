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
use std::io;
use std::path::Path;

use lucid_policy::egress_policy::{
    EgressChoice, EgressDecision, EgressStore, EgressVerdict, decide_egress, default_egress_path,
    full_auto_egress, is_local_file_target, load_egress, record_egress,
};
use lucid_policy::exec_policy::{
    DialType, ExecOpts, ExecRisk, ExecStore, ExecVerdict, LoopDial, UNKNOWN_PROGRAM,
    classify_exec_ask, default_exec_path, denies, exec_store, exec_verdict, managed_denied,
    starts_a_program, update_exec,
};
use lucid_policy::json::Value as Rated;
use lucid_policy::lockdown_route::{http_host, lockdown_egress_exempt};
use lucid_policy::managed_config::{
    DangerKind, ManagedConfig, ManagedEgressPolicy, RiskTier, managed_policy_now,
};
use lucid_policy::network_whitelist::{
    EgressPosture, WhitelistContext, WhitelistStore, default_whitelist_path, empty_store,
    load_whitelist,
};
use serde_json::Value;

use super::browser::{self, Browser};
use super::dial::{self, GoalStop};
use super::own_settings::{self, CHANGES_SETTINGS, MAY_CHANGE_SETTINGS, Named};
use super::places::{self, Address};
use super::question::Question;
use super::{Command, Decision, Folder, Judge, Meaning, Request, Site, Verdict};
use crate::util::js_trim;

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
fn keep(change: impl FnOnce(&mut ExecStore)) -> io::Result<()> {
    let path = default_exec_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home folder"))?;
    update_exec(&path, |store| {
        let mut store = store.clone();
        change(&mut store);
        store
    })
}

/// What the rules read and where they keep things. What decides is called on the thread that reads
/// omp and returns at once; what keeps an answer may wait for a file.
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

    /// Whose rule would have let a call of `tool` through, `command` being that of a shell: a line for its card.
    fn set_aside(&self, _tool: &str, _command: Option<&str>) -> Option<String> {
        None
    }
    /// What the goal that runs in `session` lets the agent do without a person, or none when none runs.
    fn dial(&self, _session: &str) -> Option<LoopDial> {
        None
    }
    /// The rules of the goal kept a call from running.
    fn goal_stopped(&self, _stop: GoalStop) {}
    /// One more call of the goal in `session` to `host`, which may have `budget` of them: whether this is still one.
    fn within_budget(&self, _session: &str, _host: &str, _budget: f64) -> bool {
        false
    }
    /// Whether the agent asks about nothing in `session`, as far as the organization leaves that open for `kind`.
    fn full_auto(&self, _session: &str, _kind: DangerKind) -> bool {
        false
    }
    /// Whether this machine can give the agent a folder for good.
    ///
    /// # Errors
    /// It cannot, for this reason. Nobody is asked then.
    fn can_grant_folders(&self) -> Result<(), String> {
        Err("a folder can be granted for good only on Windows".to_owned())
    }
    /// A person granted `folder`.
    ///
    /// # Errors
    /// It is not granted, for this reason.
    fn grant_folder(&self, _folder: &Folder) -> Result<(), String> {
        self.can_grant_folders()
    }

    /// The command rules, with the organization's limits applied.
    fn commands(&self) -> ExecStore {
        exec_store()
    }
    /// The network rules.
    fn network(&self) -> Network {
        Network::in_force()
    }
    /// A person allowed this program for good.
    ///
    /// # Errors
    /// It was not saved.
    fn keep_program(&self, program: &str) -> io::Result<()> {
        keep(|store| {
            if !store.allow_programs.iter().any(|p| p == program) {
                store.allow_programs.push(program.to_owned());
            }
        })
    }
    /// A person allowed every command for good.
    ///
    /// # Errors
    /// It was not saved.
    fn keep_everything(&self) -> io::Result<()> {
        keep(|store| store.danger_mode = true)
    }
    /// A person allowed this site for good, or every site.
    ///
    /// # Errors
    /// It was not saved.
    fn keep_site(&self, site: &Site, choice: EgressChoice) -> io::Result<()> {
        record_egress(&site.address, choice, site.remember)
    }
}

/// An address the agent opens without its browser.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the caller builds it")]
pub struct WebTarget<'a> {
    /// The address.
    pub url: &'a str,
    /// Only it is contacted, and no reader service.
    pub direct: bool,
}

/// What the rules say about an address the agent opens without its browser.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "a new answer must be handled")]
pub enum WebRule {
    /// It may be opened.
    Allow,
    /// A person decides about this site.
    Ask(Site),
    /// It may not, for this reason, which the agent reads.
    Refuse(String),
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

/// What the reason ends with when a person would have to decide.
pub const NOBODY: &str = "and nobody is there to answer";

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

/// The site a call visits, when it names one.
fn visited<'a>(request: &Request<'a>) -> Option<&'a str> {
    if request.tool == Some("browser")
        && let Browser::Site { url, .. } = browser::action(request.arguments)
    {
        return Some(url);
    }
    target(request.arguments)
}

/// omp asks because the user set a folder to ask every time.
fn restricted_folder(description: Option<&str>) -> bool {
    let mut lines = description.unwrap_or_default().lines();
    lines.any(|line| line.starts_with("Reason: Restricted folder:"))
}

/// `address` can only be a file of this machine or a site.
fn site(address: &str, decision: Option<EgressDecision>) -> Site {
    Site {
        address: address.to_owned(),
        local_file: is_local_file_target(address),
        remember: decision.and_then(|d| d.remember),
    }
}

/// What the agent reads when an address stays closed.
const NO_PUBLIC_WEB: &str = "CUI lockdown is on and this is a CUI session, so nothing on the public web may be opened. Do not look for another way; tell the user";
const READ_RAW: &str = "under CUI lockdown a page on this machine or an enclave host is read with :raw at the end of its address, because the normal reader may pass the address on to a public service";
/// Why nothing of a session under lockdown reaches out.
pub const CONFINED: &str = "web access is blocked: this session must reach no public site";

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
            refuse(format!("this needs a person's decision, {NOBODY}"))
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
            return self.settings(request, settings_change(CHANGES_SETTINGS));
        }
        let full_auto = self.0.full_auto(request.session, DangerKind::Exec);
        let mut store = self.0.commands();
        // Only a name says so: full auto goes on.
        if named == Some(Named::Doubt)
            && !full_auto
            && !class.always_prompt
            && managed_denied(&store, &class).is_none()
        {
            return self.person(request, settings_change(MAY_CHANGE_SETTINGS));
        }
        if let Some(dial) = self.0.dial(request.session) {
            if let Some(stop) = dial::command_stopped(&store, &class, &dial) {
                return self.goal_stops(stop);
            }
            if request.tool.is_some() {
                return allow(&class.reason);
            }
        }
        // As if every command were allowed, for as long as it is on. What the organization denies still asks.
        store.danger_mode |= full_auto;
        let attended = self.0.person(request.session);
        let opts = ExecOpts {
            unattended: !attended,
            turn_allowed: false,
        };
        let verdict = exec_verdict(&store, &class, opts);
        if verdict == ExecVerdict::Allow && (request.tool.is_some() || full_auto) {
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
            return refuse(format!("{why}, {NOBODY}"));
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

    /// A change of the settings is a person's decision in every mode. Full auto asks nothing, so it refuses.
    fn settings(&self, request: &Request<'_>, ask: Verdict) -> Verdict {
        if self.0.full_auto(request.session, DangerKind::Exec) {
            refuse(format!(
                "{CHANGES_SETTINGS}, which full auto does not allow. Ask the user to do it"
            ))
        } else {
            self.person(request, ask)
        }
    }

    /// Nobody is asked about what the rules of a goal stop.
    fn goal_stops(&self, stop: GoalStop) -> Verdict {
        let why = format!("this goal may not do that: {}", stop.reason);
        self.0.goal_stopped(stop);
        refuse(why)
    }

    /// Why the goal in `session` lets no call of `tool` of this row run, when it does not.
    pub fn dialed(&self, session: &str, row: DialType, tool: &str) -> Option<String> {
        let stop = dial::stopped(&self.0.dial(session)?, row, tool)?;
        match self.goal_stops(stop) {
            Verdict::Refuse { reason } => Some(reason),
            _ => None,
        }
    }

    /// None: the network rules allow `address` without a person. The same decision reads the
    /// organization's host lists, and asks about an address without a host, as a file has none.
    fn closed(
        &self,
        session: &str,
        network: &Network,
        context: &WhitelistContext,
        address: &str,
    ) -> Option<EgressDecision> {
        let managed = network.managed.as_ref();
        let (whitelist, hosts) = (&network.whitelist, &network.hosts);
        let site = places::site(address);
        let decision = decide_egress(&site, context, managed, whitelist, hosts);
        if decision.verdict != EgressVerdict::Allow {
            return Some(decision);
        }
        let budget = decision.entry.as_ref().and_then(|e| e.call_budget);
        if let Some(budget) = budget.filter(|_| context.r#loop == Some(true)) {
            let host = http_host(Some(address)).unwrap_or_else(|| address.to_owned());
            if !self.0.within_budget(session, &host, budget) {
                self.0.goal_stopped(GoalStop::budget());
                return Some(decision);
            }
        }
        None
    }

    /// Whether full auto opens these: none of them is a site the organization closes.
    fn full_auto_opens(&self, session: &str, network: &Network, sites: &[&str]) -> bool {
        let opens = |site: Option<&str>| full_auto_egress(site, network.managed.as_ref());
        let is_file = |site: &str| is_local_file_target(site);
        self.0.full_auto(session, DangerKind::Egress)
            && if sites.is_empty() {
                opens(None)
            } else {
                sites.iter().all(|s| {
                    is_file(s) && opens(None) || !is_file(s) && opens(Some(&places::site(s)))
                })
            }
    }

    /// Whether the agent may open `target` without its browser (`webReadRule` of `desktop/web_read_policy.ts`).
    pub fn web_read(&self, session: &str, target: WebTarget<'_>) -> WebRule {
        let WebTarget { url, direct } = target;
        if http_host(Some(url)).is_none() {
            let start: String = url.chars().take(200).collect();
            return WebRule::Refuse(format!("{start} is not a valid web address"));
        }
        if let Some(inside) = self.0.confined(session) {
            if !lockdown_egress_exempt(Some(url), &inside) {
                return WebRule::Refuse(NO_PUBLIC_WEB.to_owned());
            }
            if !direct {
                return WebRule::Refuse(READ_RAW.to_owned());
            }
        }
        let network = self.0.network();
        if self.full_auto_opens(session, &network, &[url]) {
            return WebRule::Allow;
        }
        self.closed(session, &network, &self.0.context(session), url)
            .map_or(WebRule::Allow, |decision| {
                WebRule::Ask(site(url, Some(decision)))
            })
    }

    /// Whether every site is open in `session`, so that it does not matter where one leads.
    pub fn any_site(&self, session: &str) -> bool {
        self.0.full_auto(session, DangerKind::Egress)
            && self.0.confined(session).is_none()
            && self.0.network().managed.is_none()
    }

    /// A call of omp's browser that visits no site; the others go by the rule for sites, with whether they do more.
    fn browser(&self, request: &Request<'_>) -> Result<bool, Verdict> {
        let does = browser::action(request.arguments);
        let confirm = matches!(does, Browser::Site { confirm: true, .. });
        if matches!(does, Browser::Site { .. }) && !confirm {
            return Ok(false);
        }
        if self.0.confined(request.session).is_some() {
            return Err(refuse(CONFINED));
        }
        match does {
            Browser::Site { .. } => Ok(confirm),
            Browser::Inspect if self.0.network().managed.is_none() => {
                Err(self.by_mode(request, "it only looks at a page that is open"))
            }
            Browser::Inspect | Browser::Operation => Err(self.person(request, Verdict::Ask)),
        }
    }

    /// Allowed, unless this session asks about everything.
    fn by_mode(&self, request: &Request<'_>, reason: &str) -> Verdict {
        if self.0.asks_all(request.session) {
            self.person(request, Verdict::Ask)
        } else {
            allow(reason)
        }
    }

    /// A folder for good is always a person's decision.
    fn folder(&self, request: &Request<'_>) -> Verdict {
        let text = |key: &str| {
            let value = request.arguments.and_then(|a| a[key].as_str());
            js_trim(value.unwrap_or_default())
        };
        if let Err(why) = self.0.can_grant_folders() {
            return refuse(why);
        }
        if text("path").is_empty() {
            return refuse("the call names no folder");
        }
        let folder = Folder {
            path: text("path").to_owned(),
            write: text("mode") == "read-write",
            reason: text("reason").chars().take(200).collect(),
        };
        self.person(request, Verdict::AskFolder(folder))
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
            return Some(refuse(CONFINED));
        }
        let places_tool = matches!(class, Class::Look | Class::Change | Class::Removal);
        let addresses: Vec<Address> = match (class, request.arguments) {
            (Class::Search, _) => Vec::new(),
            (_, Some(arguments)) if places_tool => {
                places::named(request.tool.or(request.kind).unwrap_or_default(), arguments)
            }
            // omp gave no arguments: its own text is all there is to read.
            (_, None) if places_tool => places::addresses(request.description.unwrap_or_default()),
            _ => visited(request)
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
                return Some(refuse(CONFINED));
            }
        }
        let row = if class == Class::Search {
            DialType::WebSearch
        } else {
            DialType::WebFetch
        };
        if let Some(why) = self.dialed(request.session, row, request.tool.unwrap_or("web")) {
            return Some(refuse(why));
        }
        let network = self.0.network();
        let sites: Option<Vec<&str>> = addresses
            .iter()
            .map(|a| match a {
                Address::Site(site) => Some(site.as_str()),
                Address::Unreadable(_) => None,
            })
            .collect();
        let ask = || self.person(request, Verdict::Ask);
        let Some(sites) = sites else {
            return Some(ask());
        };
        let confirm = request.tool == Some("browser")
            && match self.browser(request) {
                Ok(confirm) => confirm,
                Err(verdict) => return Some(verdict),
            };
        // A site that is open does not open the rest of the call.
        let opened = |reason| {
            if confirm { ask() } else { allow(reason) }
        };
        if self.full_auto_opens(request.session, &network, &sites) {
            return Some(opened("full auto is on"));
        }
        if request.tool.is_none() {
            return Some(ask());
        }
        // A query is no host, so no site decision applies to it. While a file about sites
        // cannot be read, the switch does not count.
        let readable = !network.whitelist.unreadable && !network.hosts.unreadable;
        if class == Class::Search && readable && network.whitelist.posture.allow_web_search {
            return Some(allow("web search is switched on"));
        }
        let context = self.0.context(request.session);
        let mut closed = sites
            .iter()
            .filter_map(|s| Some((*s, self.closed(request.session, &network, &context, s)?)));
        Some(match (closed.next(), closed.next()) {
            (None, _) if !sites.is_empty() => {
                opened("the network rules allow every address of the call")
            }
            // One card is about one site.
            (Some((address, decision)), None) => {
                let site = site(address, Some(decision));
                self.person(request, Verdict::AskSite { site, confirm })
            }
            _ => ask(),
        })
    }

    fn decide(&self, request: &Request<'_>) -> Verdict {
        let class = class_of(request.tool, request.kind);
        if request.plan {
            return self.person(request, Verdict::Ask);
        }
        let has = |key: &str| request.arguments.is_some_and(|a| a[key].is_string());
        let carries_a_command = ["command", "cmd", "script"].into_iter().any(has);
        let starts = request
            .tool
            .is_some_and(|tool| starts_a_program(tool, request.arguments.map(rated).as_ref()));
        if class == Class::Command || starts || (request.tool.is_none() && carries_a_command) {
            return self.command(request);
        }
        if class == Class::FolderGrant {
            return self.folder(request);
        }
        if let Some(verdict) = self.outside(request, class) {
            return verdict;
        }
        let named = request.tool.or(request.kind).unwrap_or_default();
        if class != Class::Look
            && let Some(arguments) = request.arguments
            && let folder = self.0.context(request.session).project.unwrap_or_default()
            && own_settings::changed_by(request.tool, arguments, Path::new(&folder))
        {
            return self.settings(request, settings_change(CHANGES_SETTINGS));
        }
        if let Some(row) = dial::row_of(request)
            && let Some(why) = self.dialed(request.session, row, named)
        {
            return refuse(why);
        }
        // The mode decides about the rest, as TypeScript does (`permitByMode`). What has no name is not allowed by it,
        // and a folder set to ask every time asks.
        let certain = request.tool.is_some() && !restricted_folder(request.description);
        if certain || self.0.full_auto(request.session, DangerKind::Exec) {
            self.by_mode(request, "this mode does not ask about the tool")
        } else {
            self.person(request, Verdict::Ask)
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

    fn note(&self, question: &Question) -> Option<String> {
        // TypeScript says it for a command and for a tool, not for a site or a folder.
        if question.site.is_some() || question.grant.is_some() {
            return None;
        }
        let tool = question.tool.as_deref()?;
        let given = question.arguments.iter().flatten();
        let command = given
            .filter(|a| tool == "bash" && a.name == "command")
            .map(|a| a.value.whole())
            .next();
        self.0.set_aside(tool, command)
    }

    fn remember(&self, question: &Question, meaning: Meaning) -> Result<(), String> {
        let program = question.command.as_ref().and_then(|c| c.program.as_ref());
        let site = |choice| {
            let site = question.site.as_ref().filter(|s| !s.local_file);
            site.map(|site| self.0.keep_site(site, choice))
        };
        let kept = match meaning {
            Meaning::Everything => Some(self.0.keep_everything()),
            // A command that always asks has no program to keep.
            Meaning::Program => program.map(|program| self.0.keep_program(program)),
            Meaning::Site => site(EgressChoice::AllowSite),
            Meaning::EverySite => site(EgressChoice::Danger),
            Meaning::Folder => {
                let folder = question.grant.as_ref().ok_or("no folder was asked about")?;
                return self.0.grant_folder(folder);
            }
            Meaning::Once | Meaning::Turn | Meaning::Refuse => return Ok(()),
        };
        kept.ok_or("nothing was asked about that can be kept")?
            .map_err(|e| e.to_string())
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
