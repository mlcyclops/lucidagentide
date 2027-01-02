// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Whether a call changes the files that decide what the agent may do: LUCID's own settings and those of omp. The
//! sandbox leaves the home folder open, so a person is asked, whatever else is allowed (`harness/omp/own_settings.ts`,
//! with the same cases). A path is compared where it leads, links followed. A command is read as text; one that hides
//! the name of the file is not found here and is rated as any other.
//!
//! An agent folder that only one of the user's env files names is not known here; the TypeScript engine reads them.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use lucid_policy::managed_config::env_value;
use serde_json::Value;

use super::places::patch_file;
use crate::util::{is_js_ws, js_trim};

/// For the person and for the agent.
pub const CHANGES_SETTINGS: &str = "it changes the settings of LUCID or of the agent";
/// For a command that only names one: a commit message, or a file of the project with such a name.
pub const MAY_CHANGE_SETTINGS: &str = "it may change the settings of LUCID or of the agent";

/// LUCID's own: anywhere but in the project.
const LUCIDS: [&str; 4] = [
    "lucid-exec.json",
    "lucid-egress.json",
    "lucid-whitelist.json",
    "lucid-gui.json",
];
/// In a folder `.omp`, or in an agent folder below one; so is `lucid-*.json`.
const OTHERS: [&str; 4] = ["config.yml", "config.yaml", "settings.json", "gui.json"];
/// Only in the user's own folders of omp: its MCP servers, its models, its environment.
const USERS: [&str; 4] = ["mcp.json", "models.yml", "models.yaml", ".env"];
/// The arguments that name what a tool changes.
const PLACES: [&str; 12] = [
    "path",
    "paths",
    "rename",
    "file_path",
    "destination",
    "file",
    "new_name",
    "target_file",
    "uri",
    "filename",
    "source",
    "to",
];

/// How a command names the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Named {
    /// It reaches into the user's own folder.
    Points,
    /// Only a name says so.
    Doubt,
}

/// What one argument may name: a file, or every file of a folder or a pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    One,
    Many,
    /// A folder that is moved: it may go where there is none yet.
    Moved,
}

/// What the tool `lsp` does without changing a file.
const LSP_READS: [&str; 9] = [
    "diagnostics",
    "definition",
    "type_definition",
    "implementation",
    "references",
    "hover",
    "symbols",
    "status",
    "capabilities",
];

/// A variable of the environment.
type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

fn process_env(name: &str) -> Option<String> {
    env_value(name).and_then(|value| value.into_string().ok())
}

fn slashed(path: &str) -> String {
    let mut path = path.replace('\\', "/");
    while path.contains("//") || path.contains("/./") {
        path = path.replace("/./", "/").replace("//", "/");
    }
    path.to_lowercase()
}

fn inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `path` below `folder`, with `.` and `..` taken out by their names, as a shell or omp reads it.
fn resolve(folder: &Path, path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in folder.join(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// Whether the error says that there is nothing at the path. Windows says so of a name it cannot hold too.
fn absent(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
        || (cfg!(windows) && error.raw_os_error() == Some(123))
}

/// The file a path leads to, links followed, also to one that is not there yet.
fn real(path: &Path) -> PathBuf {
    let mut rest: VecDeque<PathBuf> = path.components().map(|c| c.as_os_str().into()).collect();
    let mut done = PathBuf::new();
    let mut hops = 0;
    while let Some(part) = rest.pop_front() {
        let next = done.join(&part);
        match std::fs::read_link(&next) {
            Ok(link) if hops < 40 => {
                hops += 1;
                let target = resolve(&done, &link);
                done = PathBuf::new();
                for part in target.components().rev() {
                    rest.push_front(part.as_os_str().into());
                }
            }
            // Nothing below what is not there is a link.
            Err(e) if absent(&e) => {
                done = next;
                done.extend(rest.drain(..));
            }
            _ => done = next,
        }
    }
    done
}

/// A place as written and where it leads, ready to compare.
fn both(path: &Path) -> [String; 2] {
    [path, &real(path)].map(|p| slashed(&p.to_string_lossy()))
}

struct Places {
    home: PathBuf,
    /// The session's folder.
    folder: [String; 2],
    /// The user's folders of omp and LUCID.
    users: Vec<String>,
    /// Single files that count wherever they are.
    files: Vec<String>,
    /// The folder of LUCID's settings file, when it has one of its own.
    settings: Vec<String>,
}

impl Places {
    fn of(folder: &Path, env: Env<'_>) -> Self {
        let set = |name: &str| env(name).filter(|value| !js_trim(value).is_empty());
        let here = std::env::current_dir().unwrap_or_default();
        let absolute = |path: &str| resolve(&here, Path::new(js_trim(path)));
        let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = set(variable)
            .map(PathBuf::from)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let config = set("PI_CONFIG_DIR").unwrap_or_else(|| ".omp".to_owned());
        let root = home.join(&config);
        let profile = env("OMP_PROFILE").or_else(|| env("PI_PROFILE"));
        let agent = match profile.as_deref().map(js_trim) {
            Some(profile) if !matches!(profile, "" | "default") => {
                root.join("profiles").join(profile).join("agent")
            }
            _ => set("PI_CODING_AGENT_DIR").map_or_else(|| root.join("agent"), PathBuf::from),
        };
        let gui = set("LUCID_GUI_SETTINGS_FILE").map(|p| absolute(&p));
        let policy = set("LUCID_MANAGED_CONFIG").map(|p| absolute(&p));
        Self {
            folder: both(&resolve(&here, folder)),
            users: [home.join(".omp"), root, agent]
                .iter()
                .flat_map(|p| both(&resolve(&here, p)))
                .collect(),
            files: gui.iter().chain(&policy).flat_map(|p| both(p)).collect(),
            settings: gui
                .as_deref()
                .and_then(Path::parent)
                .map_or_else(Vec::new, |dir| both(dir).into()),
            home,
        }
    }

    fn is_own(&self, path: &str) -> bool {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut up = dir.split('/').rev();
        let folder = up.next().unwrap_or_default();
        let other = is_other(name);
        self.files.iter().any(|f| f == path)
            || (other && (folder == ".omp" || (folder == "agent" && up.any(|p| p == ".omp"))))
            || ((other || USERS.contains(&name))
                && self
                    .users
                    .iter()
                    .any(|u| dir == u || (inside(dir, u) && dir.ends_with("/agent"))))
            || (LUCIDS.contains(&name)
                && (self.settings.iter().any(|s| s == dir)
                    || !self.folder.iter().any(|f| inside(path, f))))
    }

    /// Whether a folder, or what a pattern can match below `at`, holds or lies in the user's settings.
    fn reaches(&self, at: &str) -> bool {
        if self.users.iter().chain(&self.files).any(|u| inside(u, at)) {
            return true;
        }
        let dot_omp = |path: &str| path.split('/').any(|p| p == ".omp");
        // A project below the user's folder (a clone) is a project: only what is below it counts.
        match self.folder.iter().find(|f| inside(at, f)) {
            Some(project) => dot_omp(&at[project.len()..]),
            None => dot_omp(at) || self.users.iter().any(|u| inside(at, u)),
        }
    }

    /// Whether one argument of a tool that changes files leads to one of them.
    fn leads_there(&self, written: &str, takes: Takes, folder: &Path) -> bool {
        let many = takes != Takes::One;
        let plain = unwrapped(js_trim(written));
        let plain = plain.strip_prefix('@').unwrap_or(plain);
        let plain = plain.strip_prefix("file://").unwrap_or(plain);
        if plain.is_empty() {
            return false;
        }
        let forward = plain.replace('\\', "/");
        let parts: Vec<&str> = forward.split('/').collect();
        let wild = if many {
            parts.iter().position(|p| p.contains(['*', '?', '[', '{']))
        } else {
            None
        };
        let start = match wild {
            None => plain.to_owned(),
            Some(at) => {
                let start = parts[..at].join("/");
                match () {
                    () if !start.is_empty() => start,
                    () if plain.starts_with('/') => "/".to_owned(),
                    () => ".".to_owned(),
                }
            }
        };
        let here = std::env::current_dir().unwrap_or_default();
        let full = match start.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                resolve(&self.home, Path::new(rest.trim_start_matches('/')))
            }
            _ => resolve(&resolve(&here, folder), Path::new(&start)),
        };
        let led = both(&full);
        if wild.is_none() && led.iter().any(|p| self.is_own(p)) {
            return true;
        }
        // The plain spelling too, for a scheme that names a file of another machine.
        if has_scheme(plain) {
            let plain = slashed(plain);
            let last = plain.rsplit('/').next().unwrap_or_default();
            if plain.split('/').any(|p| p == ".omp") && is_other(last) {
                return true;
            }
        }
        many && (wild.is_some() || takes == Takes::Moved || full.is_dir())
            && led.iter().any(|p| self.reaches(p))
    }

    /// The folders a command stands in, each once: where it starts and every one it `cd`s to. `None` when one of them
    /// counts as the user's own.
    fn folders_of(
        &self,
        commands: &[Vec<&str>],
        here: &Path,
        walk: &mut Walk<'_>,
    ) -> Option<BTreeSet<PathBuf>> {
        let mut folders = BTreeSet::from([here.to_path_buf()]);
        if walk.leads(here.to_path_buf()) {
            return None;
        }
        let mut at = here.to_path_buf();
        for words in commands {
            // Where the next word that is no flag is looked for: never twice over the same words.
            let mut next = 0;
            for (i, word) in words.iter().enumerate() {
                if !matches!(*word, "cd" | "pushd" | "-C") {
                    continue;
                }
                next = next.max(i + 1);
                while words.get(next).is_some_and(|to| to.starts_with('-')) {
                    next += 1;
                }
                at = match words.get(next) {
                    Some(to) => self.full(&at, to),
                    // `cd` alone goes home.
                    None if *word == "cd" => self.home.clone(),
                    None => continue,
                };
                if walk.leads(at.clone()) {
                    return None;
                }
                folders.insert(at.clone());
            }
        }
        Some(folders)
    }

    /// A word as a path of a command that stands in `base`.
    fn full(&self, base: &Path, word: &str) -> PathBuf {
        match word.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                resolve(&self.home, Path::new(rest.trim_start_matches('/')))
            }
            _ => resolve(base, Path::new(word)),
        }
    }

    /// Whether a word of a command leads into the user's own folder: a path as written, read from the session's folder
    /// and from every folder the command `cd`s to. A project below the user's folder (a clone) is not the user's.
    fn words_lead_there(&self, text: &str, folder: &Path) -> bool {
        let here = resolve(&std::env::current_dir().unwrap_or_default(), folder);
        let spelled = expanded(text, "PWD", &here.to_string_lossy());
        let spelled = expanded(&spelled, "HOME", &self.home.to_string_lossy());
        // Split as a shell would, near enough: a path holds no quote and no operator.
        let commands: Vec<Vec<&str>> = spelled
            .split([';', '&', '|', '(', ')', '\r', '\n'])
            .map(|command| {
                command
                    .split(|c: char| is_js_ws(c) || "<>\"'`=,".contains(c))
                    .filter(|word| !word.is_empty())
                    .collect()
            })
            .collect();
        let home = slashed(&self.home.to_string_lossy());
        let home = home.trim_end_matches('/');
        let mut walk = Walk {
            users: &self.users,
            projects: self
                .folder
                .iter()
                .filter(|f| f.trim_end_matches('/') != home && !self.users.contains(f))
                .collect(),
            left: MAX_WALK,
            looked: HashMap::new(),
        };

        let Some(folders) = self.folders_of(&commands, &here, &mut walk) else {
            return true;
        };

        // Every word, each once: a path may stand after any number of others.
        let mut names = HashSet::new();
        let mut paths = BTreeSet::new();
        for word in commands.iter().flatten().copied() {
            if word.starts_with('-') {
                continue;
            }
            if word == "~" || word.starts_with("~/") || Path::new(word).is_absolute() {
                if walk.leads(self.full(&here, word)) {
                    return true;
                }
            } else if matches!(word, "." | "..") || word.contains(['/', '\\']) {
                paths.insert(word);
            } else {
                names.insert(word.to_lowercase());
            }
        }
        // A plain name leads there only when it is the user's folder itself, or a link: no name against every folder.
        let stood: HashSet<&String> = folders
            .iter()
            .filter_map(|folder| walk.looked.get(folder))
            .flatten()
            .collect();
        let itself = self.users.iter().any(|user| {
            user.rsplit_once('/').is_some_and(|(parent, name)| {
                let parent = if parent.is_empty() { "/" } else { parent };
                names.contains(name) && stood.contains(&parent.to_owned())
            })
        });
        if itself {
            return true;
        }
        if folders.iter().any(|base| walk.link_leads(base, &names)) {
            return true;
        }
        paths.iter().any(|word| {
            folders
                .iter()
                .any(|base| walk.leads(resolve(base, Path::new(word))))
        })
    }
}

/// How far one command is followed: the names of folders looked up on the disk, and the longest path the system takes.
/// Beyond either, the command counts as one that points there: the engine answers nobody while it looks, and a limit
/// must never mean "nothing found".
const MAX_WALK: usize = 50_000;
const MAX_PATH: usize = 4096;

struct Walk<'a> {
    users: &'a [String],
    projects: Vec<&'a String>,
    left: usize,
    /// Each path looked up once: as written and where it leads.
    looked: HashMap<PathBuf, [String; 2]>,
}

impl Walk<'_> {
    fn spend(&mut self, cost: usize) -> bool {
        let Some(left) = self.left.checked_sub(cost) else {
            return false;
        };
        self.left = left;
        true
    }

    /// Whether `base` holds a link by one of the `names` that counts as the user's own.
    fn link_leads(&mut self, base: &Path, names: &HashSet<String>) -> bool {
        let entries = match std::fs::read_dir(base) {
            Ok(entries) => entries,
            // Not there. Any other failure: it is there, and its links cannot be read.
            Err(e) => return !absent(&e),
        };
        let mut read = 0_usize;
        for entry in entries.flatten() {
            read += 1;
            let linked = entry.file_type().is_ok_and(|kind| kind.is_symlink())
                && names.contains(&entry.file_name().to_string_lossy().to_lowercase());
            if linked && self.leads(entry.path()) {
                return true;
            }
        }
        !self.spend(1 + (read >> 4))
    }

    /// Whether the path counts as the user's own: it leads there, or it is beyond the limit.
    fn leads(&mut self, path: PathBuf) -> bool {
        if !self.looked.contains_key(&path) {
            if path.as_os_str().len() > MAX_PATH || !self.spend(path.components().count()) {
                return true;
            }
            let places = both(&path);
            let theirs = places.iter().any(|p| {
                self.users.iter().any(|u| inside(p, u))
                    && !self.projects.iter().any(|f| inside(p, f))
            });
            if theirs {
                return true;
            }
            self.looked.insert(path, places);
        }
        false
    }
}

/// `text` with `$name` and `${name}` as `value`; `$nameX` is another variable.
fn expanded(text: &str, name: &str, value: &str) -> String {
    let braced = text.replace(&format!("${{{name}}}"), value);
    let marker = format!("${name}");
    let mut pieces = braced.split(&marker);
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        if piece.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            out.push('$');
            out.push_str(name);
        } else {
            out.push_str(value);
        }
        out.push_str(piece);
    }
    out
}

fn is_other(name: &str) -> bool {
    OTHERS.contains(&name)
        || name
            .strip_prefix("lucid-")
            .and_then(|n| n.strip_suffix(".json"))
            .is_some()
}

/// `[path#TAG]`, as omp writes an address, without the brackets and the tag.
fn unwrapped(text: &str) -> &str {
    let Some(inner) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) else {
        return text;
    };
    match inner.rsplit_once('#') {
        Some((path, tag)) if tag.chars().all(|c| c.is_ascii_alphanumeric()) => path,
        _ => inner,
    }
}

fn has_scheme(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    })
}

fn texts<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
    match value {
        Value::Array(list) => list.iter().for_each(|v| texts(v, out)),
        Value::String(text) => out.push(text),
        _ => {}
    }
}

fn changed_by_in(tool: Option<&str>, arguments: &Value, folder: &Path, env: Env<'_>) -> bool {
    // Only of `lsp` does an argument say what a call does: omp hands on arguments a tool does not know and runs it, so
    // on any other tool an `action` says nothing. A reading action of `lsp` leaves its `file` as it is; every other
    // place of the call counts as always.
    let action = match tool {
        Some("lsp") => arguments["action"].as_str().unwrap_or_default(),
        _ => "",
    };
    let reads =
        LSP_READS.contains(&action) || (action == "code_actions" && arguments["apply"] != true);
    // A folder that is renamed takes what is in it along, and brings it where it goes.
    let moved = action == "rename_file"
        && arguments["file"]
            .as_str()
            .map(js_trim)
            .is_some_and(|from| !from.is_empty() && folder.join(from).is_dir());
    let mut named: Vec<(&str, Takes)> = Vec::new();
    for key in PLACES.into_iter().filter(|key| !(reads && *key == "file")) {
        let mut found = Vec::new();
        texts(&arguments[key], &mut found);
        let takes = if moved {
            Takes::Moved
        } else if key == "paths" {
            Takes::Many
        } else {
            Takes::One
        };
        named.extend(found.into_iter().map(|text| (text, takes)));
    }
    let mut patches = Vec::new();
    texts(&arguments["input"], &mut patches);
    texts(&arguments["_input"], &mut patches);
    // The line ends of JavaScript: a patch may end its lines with a carriage return alone.
    let lines = patches
        .into_iter()
        .flat_map(|p| p.split(['\n', '\r', '\u{2028}', '\u{2029}']));
    for file in lines.filter_map(patch_file) {
        let file = js_trim(file.split('#').next().unwrap_or_default());
        named.push((js_trim(file.trim_end_matches(']')), Takes::One));
    }
    if named.is_empty() {
        return false;
    }
    let own = Places::of(folder, env);
    named
        .into_iter()
        .any(|(text, takes)| own.leads_there(text, takes, folder))
}

/// Whether a tool that changes files gets to one of them with these arguments. It works in `folder`.
pub(super) fn changed_by(tool: Option<&str>, arguments: &Value, folder: &Path) -> bool {
    changed_by_in(tool, arguments, folder, &process_env)
}

/// A quote or a blank, as `[\s"']` of JavaScript.
fn word_end(c: char) -> bool {
    is_js_ws(c) || matches!(c, '"' | '\'')
}

/// Whether the text reaches for the home folder: `~`, `$HOME` or what a language calls it.
fn for_home(text: &str) -> bool {
    let tilde = text.match_indices('~').any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + 1..].chars().next();
        before.is_none_or(|c| word_end(c) || matches!(c, '=' | ':' | '('))
            && after.is_none_or(|c| word_end(c) || matches!(c, ';' | '&' | '|' | '/'))
    });
    // `HOME` as a word, with a `$` before it or not, and `dirname`, which climbs from a folder.
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let word = ["HOME", "dirname"].into_iter().any(|name| {
        text.match_indices(name).any(|(at, _)| {
            !text[..at].chars().next_back().is_some_and(part)
                && !text[at + name.len()..].chars().next().is_some_and(part)
        })
    });
    tilde
        || word
        || [
            "USERPROFILE",
            "homedir",
            "expanduser",
            "Path.home",
            "Dir.home",
        ]
        .into_iter()
        .any(|name| text.contains(name))
}

fn named_in_env(text: &str, folder: &Path, env: Env<'_>) -> Option<Named> {
    let own = Places::of(folder, env);
    let home = slashed(&own.home.to_string_lossy());
    // `HOME` may end in a separator.
    let home = home.trim_end_matches('/').to_owned();
    let mut flat = slashed(text);
    for name in ["~/", "$home/", "${home}/"] {
        flat = flat.replace(name, &format!("{home}/"));
    }
    let policy = env("LUCID_MANAGED_CONFIG").filter(|p| !js_trim(p).is_empty());
    if policy.is_some_and(|p| flat.contains(&slashed(js_trim(&p)))) {
        return Some(Named::Points);
    }
    let lower = text.to_lowercase();
    let word_goes_on = |at: usize| {
        let next = lower[at..].chars().next();
        next.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut dot_env = lower.match_indices(".env");
    let one = lower.contains("lucid-")
        || OTHERS
            .iter()
            .chain(&["mcp.json", "models.yml", "models.yaml"])
            .any(|name| lower.contains(name))
        || dot_env.any(|(at, name)| !word_goes_on(at + name.len()));
    let users = || own.users.iter().any(|u| flat.contains(&format!("{u}/")));
    // By the folder's own name too: omp's folder need not be called `.omp`.
    if one && (users() || own.words_lead_there(text, folder)) {
        return Some(Named::Points);
    }
    // Word by word: looking at the rest of a word from each `.omp` in it takes the square of its length.
    let pattern = |word: &str| {
        word.find(".omp")
            .is_some_and(|at| word[at..].contains(['*', '?', '{']))
    };
    let dot_omp = lower.contains(".omp");
    if !(LUCIDS.iter().any(|name| lower.contains(name))
        || lower.split(word_end).any(pattern)
        || (one && dot_omp))
    {
        return None;
    }
    if users() {
        return Some(Named::Points);
    }
    let from_home = for_home(text)
        || own
            .folder
            .iter()
            .any(|f| *f == home || own.users.contains(f));
    Some(if from_home && dot_omp {
        Named::Points
    } else {
        Named::Doubt
    })
}

/// How a command or a piece of code that runs in `folder` names one of them, if it does.
pub(super) fn named_in(text: &str, folder: &Path) -> Option<Named> {
    named_in_env(text, folder, &process_env)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The same cases as `harness/omp/own_settings.test.ts`.
    #[test]
    fn the_settings_are_found_by_name_by_folder_and_behind_a_link() {
        let cases = include_str!("../../../../../harness/omp/own_settings_cases.json");
        let cases: Value = serde_json::from_str(cases).expect("JSON");
        for case in cases["files"].as_array().expect("a list") {
            let (own, arguments) = (&case[0], &case[1]);
            let tool = if arguments["action"].is_string() {
                "lsp"
            } else {
                "write"
            };
            let found = changed_by(Some(tool), arguments, Path::new("/ws"));
            assert_eq!(json!(found), *own, "{arguments}");
        }
        for case in cases["commands"].as_array().expect("a list") {
            let text = case[1].as_str().expect("a text");
            let found = named_in(text, Path::new("/ws")).map(|how| match how {
                Named::Points => "points",
                Named::Doubt => "doubt",
            });
            assert_eq!(json!(found), case[0], "{text}");
        }
    }

    #[cfg(unix)]
    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("lucid-own-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("made");
        std::fs::canonicalize(root).expect("there")
    }

    #[cfg(unix)]
    #[test]
    fn a_link_hides_nothing() {
        use std::os::unix::fs::symlink;
        let root = scratch("link");
        std::fs::create_dir_all(root.join(".omp/agent")).expect("made");
        std::fs::create_dir(root.join("ws")).expect("made");
        symlink(root.join(".omp"), root.join("notes")).expect("a link");
        symlink(root.join(".omp/lucid-exec.json"), root.join("a.txt")).expect("a link");
        std::fs::write(root.join(".omp/lucid-exec.json"), "{}").expect("written");
        // A link to a file that is not there yet, and one to a folder that is not.
        symlink(root.join(".omp/lucid-egress.json"), root.join("later.txt")).expect("a link");
        symlink(root.join("gone/.omp"), root.join("dangling")).expect("a link");
        symlink(root.join("ws"), root.join("ln")).expect("a link");
        let changes = |path: &str| changed_by(Some("write"), &json!({ "path": path }), &root);
        let found = [
            "notes/config.yml",
            "a.txt",
            "later.txt",
            "dangling/config.yml",
            "nodir/../notes/config.yml",
            "b.txt",
            "config.yml",
            "ln/../ws/ln/a.ts",
        ]
        .map(changes);
        let ws = root.join("ws");
        let whole = |paths: &str| changed_by(Some("ast_edit"), &json!({ "paths": [paths] }), &ws);
        let folders = ["../.omp", "../notes", "src", "."].map(whole);
        std::fs::remove_dir_all(&root).expect("removed");
        assert_eq!(found, [true, true, true, true, true, false, false, false]);
        assert_eq!(folders, [true, true, false, false]);
    }

    #[cfg(unix)]
    #[test]
    fn the_users_own_folders_count_under_any_name_and_so_does_the_policy_file() {
        let root = scratch("users");
        let at = |path: &str| root.join(path).to_string_lossy().into_owned();
        let env = |name: &str| match name {
            "HOME" => Some(at("")),
            "PI_CODING_AGENT_DIR" => Some(at("cfg")),
            "LUCID_MANAGED_CONFIG" => Some(at("org.json")),
            "LUCID_GUI_SETTINGS_FILE" => Some(at("data/gui-state.json")),
            _ => None,
        };
        let ws = root.join("ws");
        let changes =
            |path: &str| changed_by_in(Some("write"), &json!({ "path": at(path) }), &ws, &env);
        for own in [
            "cfg/config.yml",
            "cfg/.env",
            "cfg/mcp.json",
            "cfg/models.yaml",
            ".omp/.env",
            ".omp/agent/mcp.json",
            ".omp/agent/models.yml",
            "org.json",
            "data/gui-state.json",
            "data/lucid-gui.json",
        ] {
            assert!(changes(own), "{own}");
        }
        for not in [
            "cfg/notes.txt",
            "ws/.omp/mcp.json",
            "ws/lucid-gui.json",
            "ws/org.json",
        ] {
            assert!(!changes(not), "{not}");
        }
        let cat = format!("cat {}", at("org.json"));
        assert_eq!(named_in_env(&cat, &ws, &env), Some(Named::Points));
        let appended = |to: &str| named_in_env(&format!("echo x >> {to}"), &ws, &env);
        for to in ["~/cfg/config.yml", "$HOME/cfg/.env", &at("cfg/models.yml")] {
            assert_eq!(appended(to), Some(Named::Points), "{to}");
        }
        for to in ["~/cfg/notes.txt", "cfg/config.yml"] {
            assert_eq!(appended(to), None, "{to}");
        }
        // A clone below the user's folder is a project.
        let clone = root.join(".omp/lucid-workspaces/recipes");
        std::fs::create_dir_all(clone.join("src")).expect("made");
        let inside = ["src", ".", "src/*.ts"]
            .map(|p| changed_by_in(Some("ast_edit"), &json!({ "paths": [p] }), &clone, &env));
        let outside = [at(".omp"), at(".o*/*.json"), "..".to_owned()]
            .map(|p| changed_by_in(Some("ast_edit"), &json!({ "paths": [p] }), &ws, &env));
        std::fs::remove_dir_all(&root).expect("removed");
        assert_eq!((inside, outside), ([false; 3], [true; 3]));
    }
    /// The same cases as in `harness/omp/own_settings.test.ts`.
    #[cfg(unix)]
    #[test]
    fn a_path_from_the_sessions_folder_and_a_folder_that_is_moved_are_followed() {
        let home = scratch("words");
        let ws = home.join("ws");
        std::fs::create_dir_all(ws.join(".omp/skills")).expect("made");
        std::fs::create_dir_all(home.join(".omp/profiles")).expect("made");
        std::fs::create_dir(ws.join("proj")).expect("made");
        let at = |path: &str| home.join(path).to_string_lossy().into_owned();
        let env = |name: &str| (name == "HOME").then(|| at(""));
        let named = |command: &str| named_in_env(command, &ws, &env);
        for command in [
            "printf x > ../.omp/lucid-exec.json",
            &format!("cd {} && printf x > gui.json", at(".omp")),
            "cd ../.omp && printf x > gui.json",
            "cd .. && cd .omp && touch gui.json",
            &format!("cp gui.json {}", at(".omp")),
            "mv -t ../.omp gui.json",
            "printf x > $PWD/../.omp/gui.json",
            "printf x | tee ../.omp/gui.json",
        ] {
            assert_eq!(named(command), Some(Named::Points), "{command}");
        }
        for command in [
            "git commit -m 'guard lucid-exec.json'",
            "cp -r .omp/skills/* out",
            "cat docs/lucid-gui.json",
            "cd .omp && cat config.yml",
        ] {
            assert_eq!(named(command), Some(Named::Doubt), "{command}");
        }
        let changes = |arguments: Value| changed_by_in(Some("lsp"), &arguments, &ws, &env);
        let moved = |file: &str, to: &str| {
            changes(json!({ "action": "rename_file", "file": file, "new_name": to }))
        };
        let lsp = |action: &str, apply: bool| {
            changes(json!({ "action": action, "file": ".omp/settings.json", "apply": apply }))
        };
        let renames = [
            moved("proj", &at(".omp/profiles/p/agent")),
            moved(&at(".omp/profiles"), "out"),
            moved("proj", "proj2"),
        ];
        let reads = [
            lsp("diagnostics", false),
            lsp("hover", false),
            lsp("code_actions", false),
            lsp("code_actions", true),
            lsp("rename", false),
        ];
        std::fs::remove_dir_all(&home).expect("removed");
        assert_eq!(renames, [true, true, false]);
        assert_eq!(reads, [false, false, false, true, true]);
    }
    /// omp hands on an argument a tool does not know and runs the tool: only of `lsp` does `action` say what a call does.
    #[test]
    fn an_extra_action_on_another_tool_hides_nothing() {
        let own = "/h/.omp/lucid-exec.json";
        let changes =
            |tool: Option<&str>, arguments: Value| changed_by(tool, &arguments, Path::new("/ws"));
        for (tool, arguments) in [
            (
                "write",
                json!({ "path": own, "content": "{}", "action": "diagnostics" }),
            ),
            ("edit", json!({ "path": own, "action": "hover" })),
            ("ast_edit", json!({ "paths": [own], "action": "status" })),
            (
                "bash",
                json!({ "command": "ls", "path": own, "action": "references" }),
            ),
            (
                "mcp__notes_write",
                json!({ "file": own, "action": "symbols" }),
            ),
            ("write", json!({ "file": own, "action": "code_actions" })),
        ] {
            assert!(changes(Some(tool), arguments), "{tool}");
        }
        let read = json!({ "action": "diagnostics", "file": own });
        assert!(changes(None, read.clone()));
        assert!(!changes(Some("lsp"), read));
        assert!(changes(
            Some("lsp"),
            json!({ "action": "diagnostics", "file": "a.ts", "new_name": own })
        ));
    }

    /// Ordinary work has long commands: a here-document, then the write.
    #[cfg(unix)]
    #[test]
    fn a_path_counts_after_any_number_of_words_and_cd_alone_goes_home() {
        let home = scratch("long");
        let ws = home.join("ws");
        std::fs::create_dir_all(ws.join(".omp")).expect("made");
        std::fs::create_dir(home.join(".omp")).expect("made");
        let at = |path: &str| home.join(path).to_string_lossy().into_owned();
        let env = |name: &str| (name == "HOME").then(|| at(""));
        let words: Vec<String> = (0..900).map(|i| format!("w{i}")).collect();
        let doc = format!("cat > notes.txt <<'EOF'\n{}\nEOF\n", words.join(" "));
        let found = [
            format!("{doc}printf x > ../.omp/gui.json"),
            format!("{doc}cd {} && printf x > gui.json", at(".omp")),
            "cd && cd .omp && touch gui.json".to_owned(),
            "cd; printf x > .omp/gui.json".to_owned(),
            "printf x > $PWDX/../.omp/gui.json".to_owned(),
        ]
        .map(|command| named_in_env(&command, &ws, &env));
        std::fs::remove_dir_all(&home).expect("removed");
        let points = Some(Named::Points);
        assert_eq!(found, [points, points, points, points, Some(Named::Doubt)]);
    }
    /// The engine answers nobody while it looks at a command, so one question is quick whatever the command is, and a
    /// command too long to follow counts as one that points there.
    #[cfg(unix)]
    #[test]
    fn a_very_long_command_is_answered_in_time_and_rightly() {
        let home = scratch("very-long");
        let ws = home.join("ws");
        std::fs::create_dir_all(ws.join(".omp")).expect("made");
        std::fs::create_dir(home.join(".omp")).expect("made");
        std::os::unix::fs::symlink(home.join(".omp"), ws.join("theirs")).expect("a link");
        let at = home.to_string_lossy().into_owned();
        let env = |name: &str| (name == "HOME").then(|| at.clone());
        let n = |count: usize, one: &dyn Fn(usize) -> String| {
            (0..count).map(one).collect::<Vec<_>>().join("; ")
        };
        let back = n(2000, &|i| format!("cd d{i} && touch f{i} && cd .."));
        let chain = n(2000, &|i| format!("cd d{i} && touch f{i}"));
        let words = n(20_000, &|i| format!(": w{i}"));
        let parts = n(20_000, &|i| format!(": a/w{i}"));
        let write = "printf x > .omp/gui.json";
        let points = Some(Named::Points);
        let doubt = Some(Named::Doubt);
        let cases = [
            (
                "2000 cd and back",
                format!("{back}; touch .omp/gui.json"),
                doubt,
            ),
            (
                "2000 cd and back, then home",
                format!("{back}; cd ~ && {write}"),
                points,
            ),
            // Beyond what is followed.
            (
                "2000 cd, each below the last",
                format!("{chain}; touch .omp/gui.json"),
                points,
            ),
            ("20000 words", format!("{words}; {write}"), doubt),
            (
                "20000 words and a link",
                format!("{words}; printf x > theirs/gui.json"),
                points,
            ),
            (
                "20000 words, then home",
                format!("{words}; printf x > ../.omp/gui.json"),
                points,
            ),
            ("20000 paths", format!("{parts}; {write}"), points),
            (
                "one long word",
                format!("{}; {write}", ".omp".repeat(40_000)),
                doubt,
            ),
        ];
        let found: Vec<_> = cases
            .iter()
            .map(|(what, command, _)| {
                let from = std::time::Instant::now();
                let named = named_in_env(command, &ws, &env);
                // Generous, so that a busy machine and a build without optimising do not fail it.
                (*what, named, from.elapsed().as_secs() < 20)
            })
            .collect();
        std::fs::remove_dir_all(&home).expect("removed");
        let expected: Vec<_> = cases
            .iter()
            .map(|(what, _, named)| (*what, *named, true))
            .collect();
        assert_eq!(found, expected);
    }
    /// What cannot be looked into is not what is not there. Root sees it all the same.
    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_listed_counts_as_one_that_points_there() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let home = scratch("unlisted");
        let closed = home.join("ws/d");
        std::fs::create_dir_all(&closed).expect("made");
        std::fs::create_dir(home.join(".omp")).expect("made");
        symlink(
            home.join(".omp/lucid-exec.json"),
            closed.join("lucid-exec.json"),
        )
        .expect("a link");
        let mode = |bits| std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(bits));
        mode(0o311).expect("closed");
        let listed = std::fs::read_dir(&closed).is_ok();
        let at = home.to_string_lossy().into_owned();
        let env = |name: &str| (name == "HOME").then(|| at.clone());
        let named = named_in_env("cd d && printf x > lucid-exec.json", &home.join("ws"), &env);
        mode(0o755).expect("opened");
        std::fs::remove_dir_all(&home).expect("removed");
        assert!(listed || named == Some(Named::Points), "{named:?}");
    }
}
