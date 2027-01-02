// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/exec_policy.ts` (ADR-0066, ADR-0067, ADR-0841): the shell command classifier, the verdict for a
//! classified call, the managed clamp and the omp approval form answer. A command that is not known to be safe is
//! risky; a managed denylist or a store that cannot be read never auto-allows.
//!
//! The patterns are the TS ones with JS classes spelled out (`\s`, ASCII `\b` and `\w`, ASCII-only `i` folding).

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::fsread::{FileRead, read_bounded};
use crate::json::Value;
use crate::jsutil::{Json, js_trim, os_home_dir};
use crate::managed_config::{
    EVERY_PROGRAM, ManagedExecPolicy, PolicyList, RiskTier, managed_policy_now,
};
use crate::network_whitelist::{Keep, StoreFile, read_store_file, write_store_file};
use crate::store_lock;

/// A regex built once. `{s}` in the pattern is the body of JS `\s`, for use inside `[...]`.
macro_rules! re {
    ($pattern:literal) => {{
        static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(&$pattern.replace("{s}", crate::jsutil::WS_CLASS))
                .expect("constant pattern")
        });
        &*RE
    }};
}

mod classify;
mod fatal;
mod git;
mod programs;
mod starts;
mod windows;

pub use classify::{
    UNKNOWN_PROGRAM, classify_command, classify_command_in, classify_eval, is_destructive_program,
    is_rated_program,
};
pub use starts::starts_a_program;

// ---- types --------------------------------------------------------------------------------------

/// The answer the user gave the approval dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ExecChoice {
    /// Approve this call only.
    AllowOnce,
    /// Approve matching calls for the rest of the turn (held in memory by the caller).
    AllowTurn,
    /// Approve and auto-allow this program from now on.
    AllowProgram,
    /// Auto-allow all exec.
    Danger,
    /// Block.
    Deny,
}

impl ExecChoice {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllowOnce => "allow-once",
            Self::AllowTurn => "allow-turn",
            Self::AllowProgram => "allow-program",
            Self::Danger => "danger",
            Self::Deny => "deny",
        }
    }
}

impl std::str::FromStr for ExecChoice {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        [
            Self::AllowOnce,
            Self::AllowTurn,
            Self::AllowProgram,
            Self::Danger,
            Self::Deny,
        ]
        .into_iter()
        .find(|c| c.as_str() == s)
        .ok_or(())
    }
}

/// What happens to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ExecVerdict {
    /// Runs unasked.
    Allow,
    /// Goes to the user.
    Prompt,
    /// Refused (nobody to ask).
    Block,
}

impl ExecVerdict {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Prompt => "prompt",
            Self::Block => "block",
        }
    }
}

/// Safe or risky.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ExecRisk {
    /// Read only: auto-approved.
    Safe,
    /// Gated.
    Risky,
}

impl ExecRisk {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Risky => "risky",
        }
    }
}

/// The user's standing choices (`~/.omp/lucid-exec.json`), after [`clamp_exec`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct ExecStore {
    /// Allow all exec.
    pub danger_mode: bool,
    /// Programs auto-allowed.
    pub allow_programs: Vec<String>,
    /// Programs that may never be auto-allowed (the managed denylist).
    pub deny_programs: Vec<String>,
    /// The highest tier that runs without a person (the managed `maxAutoTier`); `None` is no ceiling.
    pub max_tier: Option<RiskTier>,
}

/// The classification of one command. `Debug` leaves out the names and the reason, which quote the command.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `ExecClass` object")]
pub struct ExecClass {
    /// Safe or risky.
    pub risk: ExecRisk,
    /// The graded tier the loop dial reads.
    pub tier: RiskTier,
    /// The program a standing allow pins; `None` when nothing can be stored.
    pub key: Option<String>,
    /// Catastrophic: no standing allow silences it.
    pub always_prompt: bool,
    /// Why, for the dialog and the audit log.
    pub reason: String,
    /// The programs the call names, wherever they stand in it, for the managed denylist. [`UNKNOWN_PROGRAM`] is among
    /// them when they cannot all be known.
    pub programs: Vec<String>,
    /// It starts a program that an option, a script or a setting names. A standing allow on `key` does not cover that
    /// one, and none is stored for this call.
    pub starts_program: bool,
}

impl fmt::Debug for ExecClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecClass")
            .field("risk", &self.risk)
            .field("tier", &self.tier)
            .field("always_prompt", &self.always_prompt)
            .finish_non_exhaustive()
    }
}

/// The kind of shell that reads a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum Shell {
    /// sh, bash, zsh.
    Posix,
    /// cmd and `PowerShell`.
    Windows,
}

impl Shell {
    /// The kind this system has.
    pub const HOST: Self = if cfg!(windows) {
        Self::Windows
    } else {
        Self::Posix
    };
}

// ---- what the parts of the classifier share -----------------------------------------------------

/// True when `arg` is the long option `--full`, or a shortened spelling of at least `min` letters, with or without
/// `=value`. `min` is the shortest spelling no other option of that program shares.
fn is_long(arg: &str, full: &str, min: usize) -> bool {
    arg.strip_prefix("--").is_some_and(|a| {
        let name = a.split('=').next().unwrap_or_default();
        name.len() >= min && full.starts_with(name)
    })
}

fn is_reach_out(prog: &str) -> bool {
    matches!(
        prog,
        "curl" | "wget" | "nc" | "ncat" | "netcat" | "scp" | "sftp" | "rsync" | "telnet" | "ftp"
    )
}

/// A word, or the value of an option, that opens an address: `scheme://...`, or a path that starts with two slashes or
/// backslashes. For a POSIX shell three slashes or more are the root folder.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a fact about the shell, as in the TS"
)]
fn opens_address(a: &str, windows: bool) -> bool {
    let end = a.char_indices().nth(256).map_or(a.len(), |(at, _)| at);
    let start = &a[..end];
    re!("^(?:-[A-Za-z0-9_-]*=?)?(?:[A-Za-z][A-Za-z0-9+.-]*://|[/\\\\]{2})").is_match(start)
        && (windows || !re!("^(?:-[A-Za-z0-9_-]*=?)?/{3}").is_match(start))
}

// ---- the unattended loop dial -------------------------------------------------------------------

/// A command or tool type the dial matrix has a row for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum DialType {
    /// Shell commands.
    Shell,
    /// File edits.
    Edit,
    /// Deletes.
    Delete,
    /// Web fetches.
    WebFetch,
    /// Web searches.
    WebSearch,
    /// Subagents.
    Subagent,
}

impl DialType {
    /// Every row (`DIAL_TYPES`).
    pub const ALL: [Self; 6] = [
        Self::Shell,
        Self::Edit,
        Self::Delete,
        Self::WebFetch,
        Self::WebSearch,
        Self::Subagent,
    ];

    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Edit => "edit",
            Self::Delete => "delete",
            Self::WebFetch => "web-fetch",
            Self::WebSearch => "web-search",
            Self::Subagent => "subagent",
        }
    }

    /// The intrinsic tier (`TOOL_TYPE_TIER`); a real shell call carries its own.
    pub fn tier(self) -> RiskTier {
        match self {
            Self::Edit => RiskTier::T1,
            Self::Delete => RiskTier::T3,
            Self::Shell | Self::WebFetch | Self::WebSearch | Self::Subagent => RiskTier::T2,
        }
    }
}

/// The configured dial rows.
pub type LoopDial = BTreeMap<DialType, RiskTier>;

/// Whether an unattended call runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum LoopVerdict {
    /// Runs.
    Auto,
    /// Refused.
    Block,
}

/// Auto when `tier` is within the dial; an absent dial is T0, and T4 runs only under a T4 dial (ADR-0639).
fn loop_verdict(dial_max: Option<RiskTier>, tier: RiskTier) -> LoopVerdict {
    if tier <= dial_max.unwrap_or(RiskTier::T0) {
        LoopVerdict::Auto
    } else {
        LoopVerdict::Block
    }
}

/// Whether a command runs in a loop: auto when its tier is within the dial, where an absent dial is T0 and T4 runs only
/// under a T4 dial (ADR-0639). What the organization's policy denies does not run, whatever the dial says.
pub fn loop_exec_verdict(
    store: &ExecStore,
    cls: &ExecClass,
    dial_max: Option<RiskTier>,
) -> LoopVerdict {
    match managed_denied(store, cls) {
        Some(_) => LoopVerdict::Block,
        None => loop_verdict(dial_max, cls.tier),
    }
}

/// A dial row tightened by the managed loop ceiling; an absent row is T0.
pub fn clamp_dial_row(row: Option<RiskTier>, managed_max: Option<RiskTier>) -> RiskTier {
    let row = row.unwrap_or(RiskTier::T0);
    managed_max.map_or(row, |max| row.min(max))
}

// ---- verdict and approval asks ------------------------------------------------------------------

/// The circumstances of a call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS options object")]
pub struct ExecOpts {
    /// No human to ask: a gate blocks instead of prompting.
    pub unattended: bool,
    /// The user allowed this turn.
    pub turn_allowed: bool,
}

fn pinned_in(key: Option<&str>, list: &[String]) -> bool {
    key.is_some_and(|k| !k.is_empty() && list.iter().any(|p| p == k))
}

/// A denylist entry as it is compared with [`ExecClass::programs`]: base name, lower case, without a Windows suffix.
/// What cannot name one program (a pattern, a quote, several names in one entry, a folder, nothing) stands for every
/// program.
fn listed_program(entry: &str) -> String {
    let entry = js_trim(entry);
    let name = programs::program_name(entry);
    if name.is_empty()
        || entry.contains(['*', '?', '"', '\'', ',', ';'])
        || entry.ends_with(['/', '\\'])
    {
        EVERY_PROGRAM.to_owned()
    } else {
        name
    }
}

/// Whether the denylist names this program. The entry `*` stands for every program, also one without a name.
pub fn denies(store: &ExecStore, key: Option<&str>) -> bool {
    store.deny_programs.iter().any(|entry| {
        let entry = listed_program(entry);
        entry == EVERY_PROGRAM || Some(entry.as_str()) == key
    })
}

/// Why the organization's policy wants a person to decide on `cls`, or `None`: a program it can start is on the
/// denylist, or there is a list and the programs cannot all be known, or its tier is above the highest one that runs by
/// itself. Every gate asks here, and no setting of the user answers for it.
pub fn managed_denied(store: &ExecStore, cls: &ExecClass) -> Option<String> {
    if let Some(listed) = cls.programs.iter().find(|p| denies(store, Some(p)))
        && listed != UNKNOWN_PROGRAM
    {
        return Some(format!("{listed} is denied by your organization's policy"));
    }
    if denies(store, None) {
        return Some("this command is denied by your organization's policy".to_owned());
    }
    if !store.deny_programs.is_empty() && cls.programs.iter().any(|p| p == UNKNOWN_PROGRAM) {
        let why = "your organization denies some programs, and not every program this command starts can be read";
        return Some(why.to_owned());
    }
    store.max_tier.filter(|max| cls.tier > *max).map(|max| {
        format!(
            "your organization lets commands up to {} run without a person; this one is {}",
            max.as_str(),
            cls.tier.as_str()
        )
    })
}

/// The verdict for a classified call.
pub fn exec_verdict(store: &ExecStore, cls: &ExecClass, opts: ExecOpts) -> ExecVerdict {
    let gate = if opts.unattended {
        ExecVerdict::Block
    } else {
        ExecVerdict::Prompt
    };
    // What the organization denies beats danger mode and pins, read-only or not.
    if managed_denied(store, cls).is_some() {
        return gate;
    }
    if cls.risk == ExecRisk::Safe {
        return ExecVerdict::Allow;
    }
    // Danger mode is full auto, catastrophic commands included (ADR-0639).
    if store.danger_mode {
        return ExecVerdict::Allow;
    }
    if cls.always_prompt {
        return gate;
    }
    let pinned = !cls.starts_program && pinned_in(cls.key.as_deref(), &store.allow_programs);
    if opts.turn_allowed || pinned {
        return ExecVerdict::Allow;
    }
    gate
}

/// Whether a tool name is one of omp's exec tools (`EXEC_TOOLS`).
pub fn is_exec_tool(name: &str) -> bool {
    re!("(?-u:\\b)(?:bash|eval|shell|execute|terminal)(?-u:\\b)").is_match(name)
}

/// The lowercased names a permission ask goes by: the tool call's kind, title and name, plus request-level tool
/// names.
pub fn ask_tool_name(tool_call: &Value, request_tools: &[&Value]) -> String {
    ["kind", "title", "name", "toolName"]
        .iter()
        .filter_map(|k| tool_call.get(k))
        .chain(request_tools.iter().copied())
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn ask_input(tool_call: &Value) -> Option<&Value> {
    tool_call
        .get("rawInput")
        .filter(|v| !matches!(v, Value::Null))
        .or_else(|| tool_call.get("input"))
}

/// The command an exec call will run, from its `rawInput`; `code`, `source` and `input` count only on an exec tool.
pub fn exec_command(tool_call: &Value, tool_name: &str) -> Option<String> {
    let input = ask_input(tool_call)?;
    let keys: &[&str] = if is_exec_tool(tool_name) {
        &["command", "cmd", "script", "code", "source", "input"]
    } else {
        &["command", "cmd", "script"]
    };
    keys.iter()
        .filter_map(|k| input.get(k).and_then(Value::as_str))
        .map(js_trim)
        .find(|v| !v.is_empty())
        .map(str::to_owned)
}

/// The strings under `keys`, each once, as the lines of one text.
fn texts_in(input: &Value, keys: &[&str]) -> Option<String> {
    let texts = keys
        .iter()
        .filter_map(|k| input.get(k).and_then(Value::as_str))
        .map(js_trim)
        .filter(|v| !v.is_empty());
    let texts: Vec<&str> = unique(texts);
    (!texts.is_empty()).then(|| texts.join("\n"))
}

/// The class of an exec permission ask, and the text to show for it. `Debug` leaves the text out.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `{ cls, shown }` object")]
pub struct ExecAsk {
    /// Its class.
    pub cls: ExecClass,
    /// The command, the code, or both.
    pub shown: String,
}

impl fmt::Debug for ExecAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExecAsk")
            .field("cls", &self.cls)
            .finish_non_exhaustive()
    }
}

/// The class of an exec permission ask, or `None` when it is not one. A `command`, `cmd` or `script` string is always
/// rated as a command (ADR-0841): the tool name holds the title, which the agent writes, so it picks the eval class only
/// for an ask that carries code. Different commands in one ask are rated as the lines of one. Code beside a command:
/// the stricter tier, and no standing allow covers the pair.
pub fn classify_exec_ask(tool_call: &Value, tool_name: &str) -> Option<ExecAsk> {
    let input = ask_input(tool_call);
    let started = ["kind", "name", "toolName"]
        .into_iter()
        .filter_map(|k| tool_call.get(k)?.as_str())
        .find_map(|tool| starts::classify_start(tool, input));
    if started.is_some() {
        return started;
    }
    let command = input.and_then(|i| texts_in(i, &["command", "cmd", "script"]));
    if re!("(?-u:\\b)eval(?-u:\\b)").is_match(tool_name) {
        let code = input.and_then(|i| texts_in(i, &["code", "source", "input"]));
        match (&command, code) {
            (None, code) => {
                // Code in a field this file does not know is read, and shown, with the whole input.
                let shown = code.or_else(|| {
                    input
                        .filter(|i| match i {
                            Value::Object(m) => !m.is_empty(),
                            Value::Array(a) => !a.is_empty(),
                            _ => false,
                        })
                        .map(crate::jsutil::stringify)
                });
                return Some(ExecAsk {
                    cls: classify_eval(shown.as_deref().unwrap_or(tool_name)),
                    shown: shown.unwrap_or_else(|| "eval".to_owned()),
                });
            }
            (Some(command), Some(code)) => {
                let (a, b) = (classify_command(command), classify_eval(&code));
                let programs = unique(a.programs.iter().chain(&b.programs).cloned());
                let cls = if a.tier > b.tier { a } else { b };
                return Some(ExecAsk {
                    cls: ExecClass {
                        key: None,
                        programs,
                        ..cls
                    },
                    shown: format!("{command}\n{code}"),
                });
            }
            (Some(_), None) => {}
        }
    }
    let shown = command
        .or_else(|| exec_command(tool_call, tool_name))
        .or_else(|| is_exec_tool(tool_name).then(|| tool_name.to_owned()))?;
    let mut cls = classify_command(&shown);
    // The agent writes the title, and a command that is not text (a list of words) was not read.
    let not_text = ["command", "cmd", "script"].iter().any(|k| {
        input
            .and_then(|i| i.get(k))
            .is_some_and(|v| !matches!(v, Value::Null | Value::String(_)))
    });
    if (shown == tool_name || not_text) && !cls.programs.iter().any(|p| p == UNKNOWN_PROGRAM) {
        cls.programs.push(UNKNOWN_PROGRAM.to_owned());
    }
    Some(ExecAsk { cls, shown })
}

fn classify_ask(tool_call: &Value, request_tools: &[&Value]) -> Option<ExecClass> {
    classify_exec_ask(tool_call, &ask_tool_name(tool_call, request_tools)).map(|ask| ask.cls)
}

/// The floor a lane's session grant does not cross: why the ask must reach a human, or `None` when it is not an
/// exec ask or may run unasked.
pub fn exec_floor(
    tool_call: &Value,
    store: &ExecStore,
    request_tools: &[&Value],
) -> Option<String> {
    let cls = classify_ask(tool_call, request_tools)?;
    let strict = ExecStore {
        danger_mode: false,
        ..store.clone()
    };
    let turn = ExecOpts {
        unattended: false,
        turn_allowed: true,
    };
    (exec_verdict(&strict, &cls, turn) != ExecVerdict::Allow).then_some(cls.reason)
}

/// The part of the floor Fleet full auto mode keeps: what the organization's policy denies (ADR-0611).
pub fn exec_managed_deny(
    tool_call: &Value,
    store: &ExecStore,
    request_tools: &[&Value],
) -> Option<String> {
    managed_denied(store, &classify_ask(tool_call, request_tools)?)
}

/// The affirmative option of omp's approval form, or `None` for a form that is not an approval.
pub fn elicitation_approval<'a>(options: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let yes = re!("(?-u:\\b)(?i-u:approve|allow|yes|proceed|accept)(?-u:\\b)");
    options.into_iter().find(|o| yes.is_match(o))
}

/// The response to omp's form elicitation; omp reads anything but an explicit accept as a denial.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ElicitationAnswer {
    /// Accept, choosing this offered option.
    Accept(String),
    /// Decline.
    Decline,
}

impl ElicitationAnswer {
    /// The wire shape: `{action: "accept", content: {value}}` or `{action: "decline"}`.
    pub fn to_value(&self) -> Value {
        let text = |s: &str| Value::String(s.to_owned());
        match self {
            Self::Accept(value) => Value::Object(vec![
                ("action".to_owned(), text("accept")),
                (
                    "content".to_owned(),
                    Value::Object(vec![("value".to_owned(), text(value))]),
                ),
            ]),
            Self::Decline => Value::Object(vec![("action".to_owned(), text("decline"))]),
        }
    }
}

/// The option strings omp offered, from `requestedSchema.properties.value.enum`.
pub fn elicitation_options(params: &Value) -> Vec<String> {
    ["requestedSchema", "properties", "value", "enum"]
        .iter()
        .try_fold(params, |v, key| v.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// Accepts the affirmative option of an approval form (a redundant inner gate, after our own allowed the call).
pub fn elicitation_answer(params: &Value) -> ElicitationAnswer {
    let options = elicitation_options(params);
    elicitation_approval(options.iter().map(String::as_str))
        .map_or(ElicitationAnswer::Decline, |v| {
            ElicitationAnswer::Accept(v.to_owned())
        })
}

// ---- store updates, the managed ceiling, persistence --------------------------------------------

/// Keeps the first of each value, in order (a JS `Set`).
fn unique<T: Clone + Eq + std::hash::Hash>(list: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut seen = HashSet::new();
    list.into_iter()
        .filter(|x| seen.insert(x.clone()))
        .collect()
}

/// A new store with the user's choice folded in; a catastrophic or compound command is never pinned, nor is one that
/// starts a program it names.
pub fn apply_exec_choice(store: &ExecStore, cls: &ExecClass, choice: ExecChoice) -> ExecStore {
    let mut next = ExecStore {
        allow_programs: unique(store.allow_programs.iter().cloned()),
        ..store.clone()
    };
    match choice {
        ExecChoice::AllowProgram if !cls.always_prompt && !cls.starts_program => {
            if let Some(key) = cls.key.as_ref().filter(|k| !k.is_empty())
                && !next.allow_programs.contains(key)
            {
                next.allow_programs.push(key.clone());
            }
        }
        ExecChoice::Danger => next.danger_mode = true,
        _ => {}
    }
    next
}

/// The user's store tightened by the managed ceiling: denylisted programs leave the allow list and are pinned to
/// prompt, `disableDangerMode` ends allow-all, and `maxAutoTier` is the highest tier that runs without a person. A
/// denylist that cannot be read denies every program.
pub fn clamp_exec(store: &ExecStore, managed: Option<&ManagedExecPolicy>) -> ExecStore {
    let Some(managed) = managed else {
        return store.clone();
    };
    let denied: Vec<String> = match &managed.denylist {
        PolicyList::Unset => Vec::new(),
        PolicyList::Strings(list) => list.iter().map(|p| listed_program(p)).collect(),
        PolicyList::Malformed => vec![EVERY_PROGRAM.to_owned()],
    };
    ExecStore {
        danger_mode: !managed.disable_danger_mode && store.danger_mode,
        allow_programs: unique(
            store
                .allow_programs
                .iter()
                .map(|p| js_trim(p).to_lowercase())
                .filter(|p| !denied.contains(&programs::program_name(p))),
        ),
        deny_programs: unique(
            store
                .deny_programs
                .iter()
                .map(|p| listed_program(p))
                .chain(denied.iter().cloned()),
        ),
        max_tier: store
            .max_tier
            .into_iter()
            .chain(managed.max_auto_tier)
            .min(),
    }
}

/// `~/.omp/lucid-exec.json`.
pub fn default_exec_path() -> Option<PathBuf> {
    Some(os_home_dir()?.join(".omp").join("lucid-exec.json"))
}

/// Reads the store. A missing, unreadable or mistyped file is the empty store, so risky calls prompt.
pub fn load_exec(path: &Path) -> ExecStore {
    let FileRead::Text(text) = read_bounded(path) else {
        return ExecStore::default();
    };
    Value::parse(&text)
        .ok()
        .and_then(|v| store_from(&v))
        .unwrap_or_default()
}

fn store_from(v: &Value) -> Option<ExecStore> {
    if !v.is_object() {
        return None;
    }
    let list = |key: &str| match PolicyList::from_value(v.get(key)) {
        PolicyList::Unset => Some(Vec::new()),
        PolicyList::Strings(programs) => Some(programs),
        PolicyList::Malformed => None,
    };
    Some(ExecStore {
        danger_mode: v.get("dangerMode") == Some(&Value::Bool(true)),
        allow_programs: list("allowPrograms")?,
        deny_programs: list("denyPrograms")?,
        max_tier: None,
    })
}

/// Writes the whole store, best effort. A change of what is in the file goes through [`update_exec`], or a change of
/// another writer between the load and this write is lost.
pub fn save_exec(path: &Path, store: &ExecStore) {
    let _ = write_exec(path, store, Keep::Nothing);
}

/// Replaces the file by temp file and rename.
fn write_exec(path: &Path, store: &ExecStore, keep: Keep) -> io::Result<()> {
    let list = |v: &[String]| Json::Arr(v.iter().map(|x| Json::Str(x.clone())).collect());
    let mut members = vec![
        ("dangerMode", Json::Bool(store.danger_mode)),
        ("allowPrograms", list(&store.allow_programs)),
    ];
    if !store.deny_programs.is_empty() {
        members.push(("denyPrograms", list(&store.deny_programs)));
    }
    write_store_file(path, Json::Obj(members).pretty().as_bytes(), keep, "")
}

fn live_store(path: Option<&Path>) -> ExecStore {
    path.map_or_else(ExecStore::default, load_exec)
}

/// The user's store clamped by the live policy (`execStore`).
pub fn exec_store() -> ExecStore {
    let managed = managed_policy_now()
        .policy
        .config()
        .and_then(crate::managed_config::ManagedConfig::exec_policy);
    clamp_exec(
        &live_store(default_exec_path().as_deref()),
        managed.as_ref(),
    )
}

/// Held across a change within this process, so that its threads wait for one another without using up the wait of the
/// policy lock, which keeps the other processes out.
static ONE_CHANGE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Changes the store at `path`: it is loaded, changed by `change` and saved under the policy lock, so no writer of
/// either engine drops what another saved. Every change of the file goes through here. Over a file that cannot be read,
/// its old text is kept beside it.
///
/// # Errors
/// The change was not saved: the lock could not be had or the write failed. A request the change stood for is denied.
pub fn update_exec(path: &Path, change: impl FnOnce(&ExecStore) -> ExecStore) -> io::Result<()> {
    let _one = ONE_CHANGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _held = store_lock::policy_write(path)?;
    let (store, keep) = match read_store_file(path) {
        StoreFile::Missing => (ExecStore::default(), Keep::Nothing),
        StoreFile::Object(v) => match store_from(&v) {
            Some(store) => (store, Keep::Nothing),
            None => (ExecStore::default(), Keep::Unreadable),
        },
        StoreFile::Unreadable => (ExecStore::default(), Keep::Unreadable),
    };
    write_exec(path, &change(&store), keep)
}

/// Persists the user's choice (`recordExec`) with [`update_exec`]. The other choices save nothing.
///
/// # Errors
/// As [`update_exec`], or there is no home folder.
pub fn record_exec(cls: &ExecClass, choice: ExecChoice) -> io::Result<()> {
    if !matches!(choice, ExecChoice::AllowProgram | ExecChoice::Danger) {
        return Ok(());
    }
    let path = default_exec_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home folder"))?;
    update_exec(&path, |store| apply_exec_choice(store, cls, choice))
}
