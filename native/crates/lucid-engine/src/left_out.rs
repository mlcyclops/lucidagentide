// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `left-out` of the owner table: `/api/left-out`, what omp itself would load for the current workspace and
//! for each agent's folder and a LUCID session does not, as `desktop/dev.ts` over `harness/launcher/left_out.ts`.
//!
//! Only plain files of a normal size are read, nothing is run, and a search ends at its time limit with what it has.
//! The workspace's own files are not to be trusted: its YAML is read as events, so that no alias is ever unfolded.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use lucid_base::atomic_file::write_atomic;
use lucid_base::node_path;
use lucid_cli::start_folder::{omp_folders, resolve};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value, json};
use yaml_rust2::Yaml;
use yaml_rust2::parser::{Event, Parser, Tag};
use yaml_rust2::scanner::TScalarStyle;

use crate::local::{Asked, Asker, Local, Outcome, truthy};
use crate::log::log;
use crate::usage::Config;
use crate::workspace::Workspace;

const LIMIT: Duration = Duration::from_secs(3);
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_NAMES: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Item {
    kind: &'static str,
    path: String,
}

/// `path.join(...)` of this machine.
fn join(parts: &[&str]) -> String {
    node_path::join(if cfg!(windows) { "win32" } else { "linux" }, parts)
}

/// One search, which gives nothing more once its time is up.
struct Search {
    until: Instant,
    /// In the order found.
    found: Vec<Item>,
    places: HashMap<String, usize>,
}

impl Search {
    fn new(limit: Duration) -> Self {
        Self {
            until: Instant::now() + limit,
            found: Vec::new(),
            places: HashMap::new(),
        }
    }

    fn late(&self) -> bool {
        Instant::now() >= self.until
    }

    fn add(&mut self, kind: &'static str, path: &str) {
        /// What does not print.
        static HIDDEN: LazyLock<Option<Regex>> =
            LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\x{2028}\x{2029}]").ok());
        let path = HIDDEN
            .as_ref()
            .map_or_else(|| "?".into(), |hidden| hidden.replace_all(path, "?"))
            .into_owned();
        if let Some(&at) = self.places.get(&path) {
            if let Some(item) = self.found.get_mut(at) {
                item.kind = kind;
            }
        } else {
            self.places.insert(path.clone(), self.found.len());
            self.found.push(Item { kind, path });
        }
    }

    /// The names in `dir` that do not begin with a dot, as JavaScript orders them.
    fn names(&self, dir: &str) -> Vec<String> {
        if self.late() {
            return Vec::new();
        }
        let read = || -> std::io::Result<Vec<String>> {
            fs::read_dir(dir)?
                .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                .collect()
        };
        let mut names = read().unwrap_or_default();
        names.retain(|n| !n.starts_with('.'));
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        names.truncate(MAX_NAMES);
        names
    }

    /// The text of a plain file of a normal size.
    fn text(&self, file: &str) -> Option<String> {
        // A pipe is not opened: it could hold the search for ever.
        if self.late() || !fs::metadata(file).is_ok_and(|s| s.is_file() && s.len() <= MAX_BYTES) {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(file)
            .ok()?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        u64::try_from(bytes.len())
            .is_ok_and(|n| n <= MAX_BYTES)
            .then(|| String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The fields of a JSON file that holds an object.
    fn json(&self, file: &str) -> Map<String, Value> {
        let said = self.text(file).and_then(|t| serde_json::from_str(&t).ok());
        record(said.as_ref())
    }

    /// Folders in `dir` that hold one of `files`.
    fn folders_with(&self, dir: &str, files: &[&str]) -> Vec<String> {
        self.names(dir)
            .into_iter()
            .map(|n| join(&[dir, &n]))
            .filter(|sub| self.names(sub).iter().any(|f| files.contains(&f.as_str())))
            .collect()
    }

    fn modules(&self, dir: &str, endings: &[&str]) -> Vec<String> {
        self.names(dir)
            .into_iter()
            .filter(|n| endings.iter().any(|e| n.ends_with(e)) && !n.ends_with(".d.ts"))
            .map(|n| join(&[dir, &n]))
            .filter(|p| !Path::new(p).is_dir())
            .collect()
    }

    fn tools(&mut self, dir: &str) {
        let mut paths = self.modules(dir, &[".js", ".cjs", ".mjs", ".ts"]);
        paths.extend(self.folders_with(dir, &["index.ts"]));
        for path in paths {
            self.add("tool", &path);
        }
    }

    /// Hooks and custom tools under `root`: an omp folder, or an installed marketplace plugin.
    fn hooks_and_tools(&mut self, root: &str) {
        for when in ["pre", "post"] {
            for path in self.modules(&join(&[root, "hooks", when]), &[".ts", ".js"]) {
                self.add("hook", &path);
            }
        }
        self.tools(&join(&[root, "tools"]));
    }

    fn plugins(&mut self, root: &str) {
        let installed = record(
            self.json(&join(&[root, "omp-plugins.lock.json"]))
                .get("plugins"),
        );
        let package = self.json(&join(&[root, "package.json"]));
        let mut names: Vec<String> = record(package.get("dependencies"))
            .keys()
            .cloned()
            .collect();
        for name in installed.keys() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        for name in names {
            let path = join(&[root, "node_modules", &name]);
            let manifest = self.json(&join(&[&path, "package.json"]));
            let enabled = record(installed.get(&name)).get("enabled") != Some(&Value::Bool(false));
            if (truthy(manifest.get("omp")) || truthy(manifest.get("pi"))) && enabled {
                self.add("plugin", &path);
            }
        }
        let market = self.json(&join(&[root, "installed_plugins.json"]));
        for entries in record(market.get("plugins")).values() {
            for entry in entries.as_array().into_iter().flatten() {
                let at = entry.get("installPath").and_then(Value::as_str);
                if let Some(at) = at.filter(|p| Path::new(p).is_absolute()) {
                    self.hooks_and_tools(at);
                }
            }
        }
    }
}

fn record(value: Option<&Value>) -> Map<String, Value> {
    value
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// A scalar that is a string other than the empty one.
fn string(text: String, style: TScalarStyle, tag: Option<&Tag>) -> Option<String> {
    let plain = style == TScalarStyle::Plain && tag.is_none_or(|t| t.suffix != "str");
    // The core schema's null has two spellings that `from_str` takes for strings.
    let is_text = !plain
        || (!matches!(text.as_str(), "Null" | "NULL")
            && matches!(Yaml::from_str(&text), Yaml::String(_)));
    (is_text && !text.is_empty()).then_some(text)
}

/// A list of strings, shared by all that name it: an alias copies nothing.
type Strings = Rc<Vec<Rc<str>>>;

/// What an anchor names, as far as the list of extensions can use it.
#[derive(Clone)]
enum Anchored {
    Text(Rc<str>),
    List(Strings),
    /// A map, by the list under its own `extensions`.
    Map(Option<Strings>),
}

/// What a map waits for.
#[derive(Default)]
enum Key {
    /// Its next key.
    #[default]
    Next,
    /// The value of this key.
    Of(String),
    /// The value of a key that is no text.
    Other,
}

/// An open list or map of the document.
struct Open {
    map: bool,
    anchor: usize,
    /// In a map, where it stands.
    key: Key,
    /// The strings that stand directly in this list.
    strings: Vec<Rc<str>>,
    /// The strings of the list under the key `extensions` of this map.
    extensions: Option<Strings>,
}

/// The strings of the list under `extensions` of a YAML file that holds one document, a map. Nothing of any other,
/// and nothing of one that is not read by `until`.
fn extensions_of(text: &str, until: Instant) -> Strings {
    let mut parser = Parser::new_from_str(text);
    let mut open: Vec<Open> = Vec::new();
    let mut anchors: HashMap<usize, Anchored> = HashMap::new();
    let (mut documents, mut out) = (0_usize, Strings::default());
    loop {
        let Ok((event, _)) = parser.next_token() else {
            return Strings::default();
        };
        if Instant::now() >= until {
            return Strings::default();
        }
        // What ended with this event; nothing of use for a scalar that is no text.
        let (value, anchor) = match event {
            Event::StreamEnd => break,
            Event::DocumentStart => {
                documents += 1;
                continue;
            }
            Event::MappingStart(anchor, _) | Event::SequenceStart(anchor, _) => {
                open.push(Open {
                    map: matches!(event, Event::MappingStart(..)),
                    anchor,
                    key: Key::Next,
                    strings: Vec::new(),
                    extensions: None,
                });
                continue;
            }
            Event::Scalar(text, style, anchor, tag) => {
                let text = string(text, style, tag.as_ref());
                (text.map(|t| Anchored::Text(t.into())), anchor)
            }
            Event::Alias(id) => (anchors.get(&id).cloned(), 0),
            Event::SequenceEnd => {
                let Some(done) = open.pop() else { break };
                (Some(Anchored::List(Rc::new(done.strings))), done.anchor)
            }
            Event::MappingEnd => {
                let Some(done) = open.pop() else { break };
                if open.is_empty() {
                    out = done.extensions.clone().unwrap_or_default();
                }
                (Some(Anchored::Map(done.extensions)), done.anchor)
            }
            Event::Nothing | Event::StreamStart | Event::DocumentEnd => continue,
        };
        if anchor > 0
            && let Some(value) = &value
        {
            anchors.insert(anchor, value.clone());
        }
        let Some(above) = open.last_mut() else {
            continue;
        };
        if !above.map {
            if let Some(Anchored::Text(text)) = value {
                above.strings.push(text);
            }
            continue;
        }
        match std::mem::take(&mut above.key) {
            Key::Next => {
                above.key = match value {
                    Some(Anchored::Text(text)) => Key::Of(text.to_string()),
                    _ => Key::Other,
                };
            }
            Key::Of(key) if key == "extensions" => {
                above.extensions = Some(match value {
                    Some(Anchored::List(list)) => list,
                    _ => Strings::default(),
                });
            }
            // A merge takes the other map's list unless this one has its own.
            Key::Of(key) if key == "<<" => {
                if let Some(Anchored::Map(list)) = value {
                    above.extensions = above.extensions.take().or(list);
                }
            }
            Key::Of(_) | Key::Other => {}
        }
    }
    if documents == 1 {
        out
    } else {
        Strings::default()
    }
}

/// Each path once, where it first stood, as the last item that has it.
fn once_each<'a>(items: impl Iterator<Item = &'a Item>) -> Vec<&'a Item> {
    let (mut out, mut at) = (Vec::new(), HashMap::new());
    for item in items {
        match at.entry(item.path.as_str()) {
            Entry::Occupied(place) => out[*place.get()] = item,
            Entry::Vacant(place) => {
                place.insert(out.len());
                out.push(item);
            }
        }
    }
    out
}

/// What omp itself would load for a session in `workspace`.
fn find(workspace: &str, agent_dir: &str, home: &str, limit: Duration) -> Vec<Item> {
    let mut search = Search::new(limit);
    let own = join(&[workspace, ".omp"]);
    for root in [agent_dir, &own] {
        let folder = join(&[root, "extensions"]);
        let mut paths = search.modules(&folder, &[".ts", ".js"]);
        paths.extend(search.folders_with(&folder, &["index.ts", "index.js", "package.json"]));
        for path in paths {
            search.add("extension", &path);
        }
        let config = search
            .text(&join(&[root, "config.yml"]))
            .unwrap_or_default();
        for raw in extensions_of(&config, search.until).iter() {
            if search.late() {
                break;
            }
            let path = match raw.strip_prefix('~') {
                Some(rest) => join(&[home, rest]),
                None => resolve(workspace, &[raw]),
            };
            search.add("extension", &path);
        }
        search.hooks_and_tools(root);
        let commands = join(&[root, "commands"]);
        let index = ["index.ts", "index.js", "index.mjs", "index.cjs"];
        for path in search.folders_with(&commands, &index) {
            search.add("command", &path);
        }
    }
    for root in [home, workspace] {
        search.tools(&join(&[root, ".claude", "tools"]));
    }
    let above = node_path::dirname(agent_dir);
    search.plugins(&join(&[&above, "plugins"]));
    search.plugins(&join(&[&own, "plugins"]));
    search.found
}

fn note(items: &[&Item]) -> String {
    let shown: Vec<String> = items
        .iter()
        .take(3)
        .map(|x| {
            let path = x.path.trim_end_matches(std::path::is_separator);
            let name = path.rsplit(std::path::is_separator).next().unwrap_or(path);
            format!("{name} ({})", x.kind)
        })
        .collect();
    let many = if items.len() == 1 {
        "this file".to_owned()
    } else {
        format!("these {} files", items.len())
    };
    let more = match items.len().checked_sub(3) {
        Some(more) if more > 0 => format!(" and {more} more"),
        _ => String::new(),
    };
    format!(
        "LUCID runs only its own program code in the agent, so it does not use {many} made for omp: {}{more}. In omp itself they work as before.",
        shown.join(", ")
    )
}

/// `Bun.hash`: Zig's `std.hash.Wyhash` with the seed 0.
fn wyhash(input: &[u8]) -> u64 {
    const SECRET: [u64; 4] = [
        0xa076_1d64_78bd_642f,
        0xe703_7ed1_a0b4_28db,
        0x8ebc_6af0_9c88_c6e3,
        0x5899_65cc_7537_4cc3,
    ];
    fn mum(a: u64, b: u64) -> (u64, u64) {
        let x = u128::from(a).wrapping_mul(u128::from(b));
        #[expect(
            clippy::cast_possible_truncation,
            clippy::as_conversions,
            reason = "the two halves"
        )]
        ((x as u64), (x >> 64) as u64)
    }
    fn mix(a: u64, b: u64) -> u64 {
        let (low, high) = mum(a, b);
        low ^ high
    }
    /// Up to eight bytes from `at`, the first the lowest.
    fn read(bytes: &[u8], at: usize, n: usize) -> u64 {
        bytes
            .iter()
            .skip(at)
            .take(n)
            .rev()
            .fold(0, |all, b| (all << 8) | u64::from(*b))
    }
    let byte = |at: usize| u64::from(input.get(at).copied().unwrap_or_default());
    let len = input.len();
    let mut state = [mix(SECRET[0], SECRET[1]); 3];
    let (a, b) = if len <= 16 {
        if len >= 4 {
            let (end, quarter) = (len - 4, (len >> 3) << 2);
            (
                (read(input, 0, 4) << 32) | read(input, quarter, 4),
                (read(input, end, 4) << 32) | read(input, end - quarter, 4),
            )
        } else if len > 0 {
            ((byte(0) << 16) | (byte(len >> 1) << 8) | byte(len - 1), 0)
        } else {
            (0, 0)
        }
    } else {
        let mut i = 0;
        if len >= 48 {
            while i + 48 < len {
                for (lane, (own, secret)) in state.iter_mut().zip(&SECRET[1..]).enumerate() {
                    let at = i + 16 * lane;
                    *own = mix(read(input, at, 8) ^ secret, read(input, at + 8, 8) ^ *own);
                }
                i += 48;
            }
            state[0] ^= state[1] ^ state[2];
        }
        while i + 16 < len {
            state[0] = mix(
                read(input, i, 8) ^ SECRET[1],
                read(input, i + 8, 8) ^ state[0],
            );
            i += 16;
        }
        (read(input, len - 16, 8), read(input, len - 8, 8))
    };
    let (a, b) = mum(a ^ SECRET[1], b ^ state[0]);
    let len = u64::try_from(len).unwrap_or(u64::MAX);
    mix(a ^ SECRET[0] ^ len, b ^ SECRET[1])
}

/// `n.toString(36)`.
fn base36(mut n: u64) -> String {
    let mut digits = Vec::new();
    loop {
        digits.extend(char::from_digit(u32::try_from(n % 36).unwrap_or(0), 36));
        n /= 36;
        if n == 0 {
            break;
        }
    }
    digits.into_iter().rev().collect()
}

/// Which sets of files the user was told about.
#[derive(Debug)]
struct Memory(PathBuf);

impl Memory {
    fn key(items: &[Item]) -> String {
        let mut paths: Vec<&str> = items.iter().map(|x| x.path.as_str()).collect();
        paths.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        base36(wyhash(paths.join("\n").as_bytes()))
    }

    fn known(&self) -> Vec<String> {
        let file = self.0.to_string_lossy();
        let said = Search::new(LIMIT).json(&file);
        let told = said.get("told").and_then(Value::as_array);
        told.into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|k| !k.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn is_new(&self, items: &[Item]) -> bool {
        !items.is_empty() && !self.known().contains(&Self::key(items))
    }

    /// Best effort: when it cannot be written, the note shows again.
    fn told(&self, items: &[Item]) {
        let key = Self::key(items);
        let mut told = self.known();
        told.retain(|k| *k != key);
        let mut told = told.split_off(told.len().saturating_sub(199));
        told.push(key);
        let write = || {
            self.0.parent().map_or(Ok(()), fs::create_dir_all)?;
            write_atomic(&self.0, json!({ "told": told }).to_string().as_bytes())
        };
        if let Err(e) = write() {
            log(format_args!("left-out: what was told is not kept: {e}"));
        }
    }
}

/// The group `left-out`.
#[derive(Debug)]
pub struct LeftOut {
    home: String,
    env: HashMap<String, String>,
    memory: Memory,
    workspace: Workspace,
    asker: Asker,
}

impl LeftOut {
    /// For the workspace the settings of `group` name. `env` reads a variable of this program's environment.
    #[must_use]
    pub fn new(
        group: &Config,
        workspace: Workspace,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Self {
        let data = env("LUCID_DATA_ROOT").filter(|v| !v.is_empty());
        let data = data.map_or_else(|| group.home.join(".omp"), |v| group.folder.join(v));
        Self {
            home: group.home.to_string_lossy().into_owned(),
            env: group.env.clone(),
            memory: Memory(data.join("lucid-left-out.json")),
            workspace,
            asker: Asker::default(),
        }
    }

    /// The current workspace and each agent's folder, each once.
    fn folders(&self) -> Result<Vec<String>, String> {
        let workspace = self.workspace.current().map_err(|e| e.to_string())?;
        let mut folders = vec![workspace.to_string_lossy().into_owned()];
        let (_, body) = self
            .asker
            .get("/api/fleet/status")
            .ok_or("the engine did not name the agents")?;
        let said: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
        let lanes = said["data"]["lanes"]
            .as_array()
            .ok_or("the engine did not name the agents")?;
        for cwd in lanes.iter().filter_map(|l| l["cwd"].as_str()) {
            if !folders.iter().any(|f| f == cwd) {
                folders.push(cwd.to_owned());
            }
        }
        Ok(folders)
    }
}

impl Local for LeftOut {
    fn group(&self) -> &'static str {
        "left-out"
    }

    fn needs_workspace(&self) -> bool {
        true
    }

    fn asker(&self) -> Option<&Asker> {
        Some(&self.asker)
    }

    fn answer(&self, asked: &Asked<'_>, _body: &[u8]) -> Outcome {
        let folders = match self.folders() {
            Ok(folders) => folders,
            Err(why) => {
                log(format_args!("left-out: {why}"));
                return Outcome::json(&json!({ "ok": false, "error": "internal error" }));
            }
        };
        let agent_dir = omp_folders(&self.env.clone().into_iter().collect(), &self.home).agent_dir;
        // ponytail: one folder after another, each with its own limit; side by side when a slow disk shows up.
        let found: Vec<Vec<Item>> = folders
            .iter()
            .map(|folder| find(folder, &agent_dir, &self.home, LIMIT))
            .collect();
        if asked.method == "POST" {
            for items in found.iter().filter(|items| !items.is_empty()) {
                self.memory.told(items);
            }
            return Outcome::data(&json!({}));
        }
        let new = found.iter().filter(|items| self.memory.is_new(items));
        let fresh = once_each(new.flatten());
        let note = (!fresh.is_empty()).then(|| note(&fresh));
        Outcome::data(&json!({ "items": found.first(), "note": note }))
    }
}

#[cfg(test)]
mod tests;
