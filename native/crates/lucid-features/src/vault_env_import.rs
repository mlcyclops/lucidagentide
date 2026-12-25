// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A workspace's `.env` and the vault (port of `desktop/vault_env_import.ts`, P-VAULT-ENV.1, ADR-0477).
//!
//! - [`EnvFiles::scan`]: each name of the file, the slot it would fill, and how that compares with the vault.
//! - [`EnvFiles::import`]: the chosen names in one write to the vault, then, when asked for, the file is
//!   blanked to `NAME=` and added to `.gitignore`. A write that fails changes no file.
//! - [`EnvFiles::workspace_secrets`]: the secrets of the workspace a session runs in, and no other's.
//! - [`EnvFiles::materialize`]: writes those into the file for some minutes, for tools that read only a file.
//!
//! What `materialize` wrote is blanked again by a timer, on request, at shutdown, or at the next start after a
//! crash. A journal under the data root, written before the file, says what to blank: the path, the names and
//! a keyed digest of each value, never a value. Only a value that matches a digest is blanked, so what the
//! user typed over it stays. The temporary files of the file go with it. A file that could not be judged or
//! blanked stays recorded. Both engines read and write the same journal; what this one does not understand of
//! it is kept and counted as failed.
//!
//! The file is opened once and judged by that handle: a regular file, not a link, at most 256 KiB, directly in
//! the workspace. No value reaches a result, an error or a log line.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lucid_base::atomic_file::{is_temp_name, write_atomic_with};
use lucid_base::child::run_bounded;
use lucid_base::synced_path::{SyncedPathEnv, is_synced_path};
use lucid_vault::engine_vault::{
    Secret, VaultKind, VaultMetaPatch, VaultSource, is_env_name, vault_last4,
};
use lucid_vault::env_file::{
    DotEnvAssignment, EnvSlotKind, blank_dot_env, map_env_name, parse_dot_env,
};
use lucid_vault::env_name_policy::{may_hold_workspace_env, provider_key_envs};
use lucid_vault::files::{file_id, open_no_follow, read_open, remove_and_overwrite};
use lucid_vault::fips_crypto::FipsCrypto;
use lucid_vault::secret_fallback::HostEnv;
use lucid_vault::vault_store::{VaultStore, workspace_ref};
use lucid_workspace::agent_folder::real_path;
use lucid_workspace::repo_collect::drop_git_vars;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::state_file::make_private_dir;
use crate::vault_env::VaultEnv;

/// The file when none is named.
pub const DEFAULT_ENV_FILE: &str = ".env";
/// The journal's name under the data root.
pub const MATERIALIZED_FILE: &str = "vault-env-materialized.json";
/// How long [`EnvFiles::materialize`] keeps the values in the file when nothing else is said, minutes.
pub const DEFAULT_MINUTES: u32 = 15;
const MAX_MINUTES: u32 = 240;
/// Far above any real one.
const MAX_ENV_BYTES: u64 = 256 * 1024;
const MAX_IGNORE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_JOURNAL_BYTES: u64 = 4 * 1024 * 1024;
/// The longest sleep of a timer: the clock it sleeps by may stand still while the machine does.
const WAKE: Duration = Duration::from_secs(60);
const GIT_TIMEOUT: Duration = Duration::from_secs(15);
const GIT_OUTPUT: u64 = 64 * 1024;

/// Why nothing, or not everything, was done. Never holds a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvFileError(String);

impl fmt::Display for EnvFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EnvFileError {}

fn failed(why: impl fmt::Display) -> EnvFileError {
    EnvFileError(why.to_string())
}

/// How a value compares with what its slot holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum EnvStatus {
    /// The slot is empty.
    New,
    /// It holds this value already.
    Same,
    /// It holds another one.
    Replaces,
}

fn slot_name(slot: EnvSlotKind) -> &'static str {
    match slot {
        EnvSlotKind::GitHost => "git-host",
        EnvSlotKind::ProviderKey => "provider-key",
        EnvSlotKind::Workspace => "workspace",
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `serialize_with` passes a reference"
)]
fn write_slot<S: serde::Serializer>(slot: &EnvSlotKind, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(slot_name(*slot))
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde `serialize_with` passes a reference"
)]
fn write_kind<S: serde::Serializer>(kind: &VaultKind, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(kind.as_str())
}

/// One name of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EnvScanRow {
    /// The name.
    pub name: String,
    /// Its first line.
    pub line: usize,
    /// The kind of slot it fills.
    #[serde(serialize_with = "write_slot")]
    pub slot: EnvSlotKind,
    /// The vault entry.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The variable it is injected as.
    pub env_name: String,
    /// What it seems to hold.
    #[serde(serialize_with = "write_kind")]
    pub kind: VaultKind,
    /// The git host of a git slot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<&'static str>,
    /// The last four characters of a value of twelve or more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last4: Option<String>,
    /// Compared with the vault.
    pub status: EnvStatus,
    /// Why it cannot be imported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    /// A provider or git name of a file that came with the repository: it fills a slot of this workspace, not
    /// the user's own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub from_repo: bool,
}

/// A line that could not be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct EnvProblem {
    /// Its number.
    pub line: usize,
    /// What is wrong with it.
    pub reason: &'static str,
}

/// What a file holds. Names only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
#[expect(clippy::struct_excessive_bools, reason = "the TS reply shape")]
pub struct EnvScan {
    /// The workspace, links resolved.
    pub workspace: String,
    /// The file's name.
    pub file: String,
    /// It is there.
    pub exists: bool,
    /// One row per name, in file order.
    pub rows: Vec<EnvScanRow>,
    /// Lines that could not be read.
    pub problems: Vec<EnvProblem>,
    /// The workspace is in a git repository.
    pub is_git: bool,
    /// Git ignores the file; outside git, `.gitignore` names it.
    pub ignored: bool,
    /// Some commit ever held it; `None` when git cannot say.
    pub committed: Option<bool>,
    /// Git has or would take it, or there is a repository and git gave no clear answer: it counts as one
    /// that came with the repository.
    pub tracked: bool,
}

/// What to import, and what to do with the file afterwards.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS option object")]
pub struct EnvImportOptions {
    /// Only these names; `None` is every one that can be.
    pub names: Option<Vec<String>>,
    /// Blank the imported names in the file.
    pub blank: bool,
    /// Add the file to `.gitignore`.
    pub gitignore: bool,
    /// Names whose saved provider key or git token the user agreed to replace.
    pub confirm_replace: Vec<String>,
}

/// One name that is in the vault now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EnvImported {
    /// The name.
    pub name: String,
    /// The vault entry.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The kind of slot.
    #[serde(serialize_with = "write_slot")]
    pub slot: EnvSlotKind,
    /// The variable it is injected as.
    pub env_name: String,
}

/// One name that was not imported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct EnvSkipped {
    /// The name.
    pub name: String,
    /// Why.
    pub reason: String,
}

/// The outcome of [`EnvFiles::import`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct EnvImportResult {
    /// The names in the vault now.
    pub imported: Vec<EnvImported>,
    /// The names that are not.
    pub skipped: Vec<EnvSkipped>,
    /// The file was blanked.
    pub blanked: bool,
    /// It was added to `.gitignore`.
    pub gitignored: bool,
    /// Some commit ever held it: the values have to be changed at their source.
    pub committed: Option<bool>,
    /// What could not be done to the file after the names were stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_problem: Option<String>,
}

/// The outcome of [`EnvFiles::materialize`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Materialized {
    /// The file, from the workspace.
    pub path: String,
    /// The names of the workspace's secrets, sorted.
    pub names: Vec<String>,
    /// When it is blanked again, epoch ms.
    pub until: u64,
}

/// The outcome of [`EnvFiles::unmaterialize`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Unmaterialized {
    /// The file changed.
    pub blanked: bool,
    /// The names that were looked for.
    pub names: Vec<String>,
}

/// How many files were blanked again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS object")]
pub struct Reblanked {
    /// Changed.
    pub reblanked: usize,
    /// Could not be, or are recorded in a way this build does not understand; they stay in the journal.
    pub failed: usize,
}

/// What the journal says about one file. The TypeScript engine reads and writes the same.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    path: String,
    names: Vec<String>,
    /// Epoch ms.
    until: f64,
    /// `<salt>:<HMAC-SHA-256(salt, "NAME=value")>` in hex.
    digests: Vec<String>,
    /// Fields of another build.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

/// The journal: the entries this build understands, and the others as they are.
#[derive(Default)]
struct Journal {
    ours: Vec<Entry>,
    others: Vec<Value>,
}

impl Entry {
    fn is_valid(&self) -> bool {
        let hex =
            |s: &str, n| s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        self.names.iter().all(|n| is_env_name(n))
            && self.digests.iter().all(|d| {
                d.split_once(':')
                    .is_some_and(|(salt, mac)| hex(salt, 32) && hex(mac, 64))
            })
    }

    /// Everything `entries` hold about one file, with the path and the time of the last.
    fn merge(entries: impl IntoIterator<Item = Entry>) -> Option<Entry> {
        entries.into_iter().reduce(|all, next| {
            let names: BTreeSet<String> = all.names.into_iter().chain(next.names).collect();
            let mut digests = all.digests;
            for d in next.digests {
                if !digests.contains(&d) {
                    digests.push(d);
                }
            }
            let mut rest = all.rest;
            rest.extend(next.rest);
            Entry {
                path: next.path,
                until: next.until,
                names: names.into_iter().collect(),
                digests,
                rest,
            }
        })
    }

    /// The digest that says LUCID wrote this value. An error when that could not be computed.
    fn digest_of(
        &self,
        crypto: &FipsCrypto,
        a: &DotEnvAssignment,
    ) -> Result<Option<&str>, EnvFileError> {
        if a.value.is_empty() {
            return Ok(None);
        }
        let mut last: Option<(&str, String)> = None;
        for d in &self.digests {
            let salt = d.split_once(':').map_or("", |(salt, _)| salt);
            if last.as_ref().is_none_or(|(s, _)| *s != salt) {
                last = Some((salt, digest(crypto, salt, &a.name, &a.value)?));
            }
            if last.as_ref().is_some_and(|(_, made)| made == d) {
                return Ok(Some(d));
            }
        }
        Ok(None)
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        // Writing to a String cannot fail.
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn digest(
    crypto: &FipsCrypto,
    salt: &str,
    name: &str,
    value: &str,
) -> Result<String, EnvFileError> {
    let key: Vec<u8> = salt
        .as_bytes()
        .chunks(2)
        .filter_map(|two| u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok())
        .collect();
    let mac = crypto
        .hmac_sha256(&key, format!("{name}={value}").as_bytes())
        .map_err(failed)?;
    Ok(format!("{salt}:{}", hex(&mac)))
}

/// A path as it is compared: Windows ignores case.
fn key(path: &str) -> String {
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

/// The text of a file and whether it was UTF-8. One that was not is shown, but never written back.
struct EnvText {
    text: String,
    exact: bool,
}

impl EnvText {
    fn of(bytes: Vec<u8>) -> EnvText {
        match String::from_utf8(bytes) {
            Ok(text) => EnvText { text, exact: true },
            Err(e) => EnvText {
                text: String::from_utf8_lossy(e.as_bytes()).into_owned(),
                exact: false,
            },
        }
    }

    /// The text of a file that is about to be written again.
    fn into_editable(self, name: &str) -> Result<String, EnvFileError> {
        if self.exact {
            Ok(self.text)
        } else {
            Err(failed(format!(
                "{name} is not UTF-8 text; it was not changed"
            )))
        }
    }
}

/// A workspace folder with its links resolved.
fn real_workspace(workspace: &Path) -> Result<String, EnvFileError> {
    let text = workspace
        .to_str()
        .ok_or_else(|| failed("the workspace's path is not Unicode text"))?;
    if !fs::metadata(workspace).map_err(failed)?.is_dir() {
        return Err(failed("the workspace is not a folder"));
    }
    real_path(text).map_err(failed)
}

/// `.env` or `.env.<suffix>` directly in the workspace.
fn env_file_of(ws: &str, file: &str) -> Result<PathBuf, EnvFileError> {
    let suffix = file.strip_prefix(".env").map(|r| {
        r.strip_prefix('.')
            .map_or((r, r.is_empty()), |s| (s, !s.is_empty()))
    });
    let ok = suffix.is_some_and(|(s, fits)| {
        fits && s.len() <= 40
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    });
    if !ok {
        return Err(failed(
            "only a .env file directly in the workspace can be imported",
        ));
    }
    Ok(Path::new(ws).join(file))
}

/// Reads a `.env` of the workspace `ws`, `None` when there is none.
fn read_env_file(ws: &str, path: &Path) -> Result<Option<EnvText>, EnvFileError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let not_regular = || {
        failed(format!(
            "{name} is not a regular file (a link, folder or device); it was not read"
        ))
    };
    let file = match open_no_follow(path, fs::OpenOptions::new().read(true)) {
        Ok(file) => file,
        Err(e) => {
            return match fs::symlink_metadata(path) {
                // A link to nowhere is not "no file": a later write would land where it leads.
                Ok(meta) if !meta.is_file() => Err(not_regular()),
                Err(_) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                _ => Err(failed(format!("{name} cannot be read ({e})"))),
            };
        }
    };
    let meta = file.metadata().map_err(failed)?;
    if !meta.is_file() {
        return Err(not_regular());
    }
    // The name still leads to the opened file, directly in the workspace.
    let same = open_no_follow(path, fs::OpenOptions::new().read(true))
        .and_then(|again| Ok(file_id(&again, &again.metadata()?)))
        .is_ok_and(|id| id.is_some() && id == file_id(&file, &meta));
    if !same {
        return Err(not_regular());
    }
    let real = path.to_str().map(real_path);
    let parent = real
        .and_then(Result::ok)
        .and_then(|r| Some(key(Path::new(&r).parent()?.to_str()?)));
    if parent != Some(key(ws)) {
        return Err(failed(format!(
            "{name} does not sit directly in the workspace; it was not read"
        )));
    }
    match read_open(file, MAX_ENV_BYTES) {
        Ok(bytes) => Ok(Some(EnvText::of(bytes))),
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => Err(failed(format!(
            "{name} is larger than {} KiB; it was not read",
            MAX_ENV_BYTES / 1024
        ))),
        Err(e) => Err(failed(format!("{name} cannot be read ({e})"))),
    }
}

// ---- git ----

/// Git's answers about a workspace. `None` is "git cannot say".
struct Git<'a> {
    program: Option<&'a Path>,
    ws: &'a str,
}

impl Git<'_> {
    /// Exit code and output, with the settings that start other programs off.
    fn run(&self, args: &[&str]) -> Option<(i32, String)> {
        let mut command = Command::new(self.program?);
        drop_git_vars(&mut command);
        command
            .args([
                "-c",
                "core.fsmonitor=false",
                "-c",
                "log.showSignature=false",
            ])
            .args(args)
            .current_dir(self.ws)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1");
        let done = run_bounded(command, GIT_TIMEOUT, GIT_OUTPUT).ok()?;
        Some((
            done.code?,
            String::from_utf8_lossy(&done.stdout).into_owned(),
        ))
    }

    fn is_inside(&self) -> bool {
        self.run(&["rev-parse", "--is-inside-work-tree"])
            .is_some_and(|(_, out)| out.trim() == "true")
    }

    /// Some commit on any ref ever held `file`.
    fn ever_committed(&self, file: &str) -> Option<bool> {
        let args = ["log", "--all", "--format=%H", "-n", "1", "--", file];
        match self.run(&args)? {
            (0, out) => Some(!out.trim().is_empty()),
            _ => None,
        }
    }

    fn check_ignore(&self, file: &str) -> Option<bool> {
        match self.run(&["check-ignore", "-q", "--", file])?.0 {
            0 => Some(true),
            1 => Some(false),
            _ => None,
        }
    }

    /// Git's `answer`, or without one what `.gitignore` says.
    fn is_ignored(&self, answer: Option<bool>, file: &str) -> Result<bool, EnvFileError> {
        if let Some(answer) = answer {
            return Ok(answer);
        }
        let text = read_ignore_file(self.ws)?.unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        let names = |line: &str| {
            let rule = line.strip_prefix('/').unwrap_or(line);
            rule == file || rule == ".env*" || (rule == ".env.*" && file != DEFAULT_ENV_FILE)
        };
        Ok(text.lines().any(|l| names(l.trim())))
    }
}

/// `ws` or a folder above it has a `.git`.
fn has_repository(ws: &str) -> bool {
    Path::new(ws).ancestors().any(|dir| {
        !matches!(fs::symlink_metadata(dir.join(".git")), Err(e) if e.kind() == io::ErrorKind::NotFound)
    })
}

/// The workspace's `.gitignore`, `None` when there is none.
fn read_ignore_file(ws: &str) -> Result<Option<Vec<u8>>, EnvFileError> {
    let not_read = |e: &dyn fmt::Display| failed(format!(".gitignore cannot be read ({e})"));
    let file = match open_no_follow(
        &Path::new(ws).join(".gitignore"),
        fs::OpenOptions::new().read(true),
    ) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(not_read(&e)),
    };
    if !file.metadata().map_err(|e| not_read(&e))?.is_file() {
        return Err(not_read(&"not a regular file"));
    }
    read_open(file, MAX_IGNORE_BYTES)
        .map(Some)
        .map_err(|e| not_read(&e))
}

/// Adds `/<file>` to the workspace's `.gitignore`. Every other byte stays.
fn add_to_ignore_file(ws: &str, file: &str) -> Result<(), EnvFileError> {
    let mut text = read_ignore_file(ws)?.unwrap_or_default();
    let eol = if text.windows(2).any(|w| w == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if !text.is_empty() && !text.ends_with(b"\n") {
        text.extend(eol.bytes());
    }
    let added = format!("# secrets live in the LUCID vault (P-VAULT-ENV.1){eol}/{file}{eol}");
    text.extend(added.bytes());
    let path = Path::new(ws).join(".gitignore");
    let rights = fs::symlink_metadata(&path).ok().map(|m| m.permissions());
    write_atomic_with(&path, &text, |from, to| {
        if let Some(rights) = &rights {
            fs::set_permissions(from, rights.clone())?;
        }
        fs::rename(from, to)
    })
    .map(|_| ())
    .map_err(failed)
}

/// Writes a `.env` or the journal, whole or not at all. Afterwards the user alone can read it.
fn replace(path: &Path, data: &[u8], rename: Rename) -> Result<(), EnvFileError> {
    write_atomic_with(path, data, rename)
        .map(|_| ())
        .map_err(failed)
}

/// Removes the temporary files that writes of `path` which never ended left beside it. Runs while no write
/// of this process does. One of another process that is still at it fails and changes nothing.
fn remove_temps(path: &Path) -> Result<(), EnvFileError> {
    let (Some(dir), Some(file)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Ok(());
    };
    let not_removed = |e: &io::Error| failed(format!("a temporary file of {file} is left ({e})"));
    let mut result = Ok(());
    for entry in fs::read_dir(dir).map_err(|e| not_removed(&e))? {
        let entry = entry.map_err(|e| not_removed(&e))?;
        let name = entry.file_name();
        // The type is that of the name itself: a link is no file.
        if !name.to_str().is_some_and(|n| is_temp_name(n, file))
            || !entry.file_type().is_ok_and(|t| t.is_file())
        {
            continue;
        }
        match remove_and_overwrite(&entry.path()) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => result = Err(not_removed(&e)),
            _ => {}
        }
    }
    result
}

// ---- which workspace ----

fn is_under(child: &str, parent: &str) -> bool {
    let sep = std::path::MAIN_SEPARATOR;
    child
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || parent.ends_with(sep) || rest.starts_with(sep))
}

/// The one of `workspaces` that `cwd` belongs to (all with links resolved): it, a folder in it, or one of its
/// lanes under `<workspace>.lucid-worktrees`. The most specific wins.
pub fn owning_workspace<'a>(
    cwd: &str,
    workspaces: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let cwd = key(cwd);
    workspaces
        .into_iter()
        .filter(|ws| {
            let ws = key(ws);
            is_under(&cwd, &ws) || is_under(&cwd, &format!("{ws}.lucid-worktrees"))
        })
        .fold(None, |best: Option<&str>, ws| match best {
            Some(b) if b.len() >= ws.len() => best,
            _ => Some(ws),
        })
}

// ---- the files ----

struct Planned {
    row: EnvScanRow,
    value: String,
}

struct Plan {
    scan: EnvScan,
    rows: Vec<Planned>,
    text: Option<EnvText>,
}

type Rename = fn(&Path, &Path) -> io::Result<()>;

#[derive(Default)]
struct Timers {
    /// What this process wrote and has not blanked, by [`key`] of the path, with the number of its timer.
    written: HashMap<String, (Entry, u64)>,
    next: u64,
}

struct Shared {
    store: Arc<VaultStore>,
    env: Arc<VaultEnv>,
    host: HostEnv,
    git: Option<PathBuf>,
    journal: PathBuf,
    rename: Rename,
    /// Also held over every step that reads and then writes a `.env` or the journal.
    timers: Mutex<Timers>,
    changed: Condvar,
}

/// The `.env` files of the user's workspaces. Methods block, on git, the disk and the vault. Dropping it
/// blanks what [`EnvFiles::materialize`] wrote.
pub struct EnvFiles(Arc<Shared>);

impl fmt::Debug for EnvFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvFiles")
            .field("journal", &self.0.journal)
            .finish_non_exhaustive()
    }
}

impl Drop for EnvFiles {
    fn drop(&mut self) {
        // Only what this process wrote: the journal may list another engine's.
        let written = std::mem::take(&mut self.0.timers().written);
        self.0.changed.notify_all();
        for (entry, _) in written.into_values() {
            let _ = self.0.unmaterialize_path(&entry.path);
        }
    }
}

impl EnvFiles {
    /// `git` is the absolute path of the git to ask, and `journal` the journal's path
    /// ([`MATERIALIZED_FILE`] under the data root).
    pub fn new(
        store: Arc<VaultStore>,
        env: Arc<VaultEnv>,
        host: HostEnv,
        git: Option<PathBuf>,
        journal: PathBuf,
    ) -> EnvFiles {
        Self::with_rename(store, env, host, git, journal, |a, b| fs::rename(a, b))
    }

    /// [`EnvFiles::new`] with the rename that gives a changed `.env` its name (a test refuses it).
    #[doc(hidden)]
    pub fn with_rename(
        store: Arc<VaultStore>,
        env: Arc<VaultEnv>,
        host: HostEnv,
        git: Option<PathBuf>,
        journal: PathBuf,
        rename: Rename,
    ) -> EnvFiles {
        EnvFiles(Arc::new(Shared {
            store,
            env,
            host,
            git,
            journal,
            rename,
            timers: Mutex::default(),
            changed: Condvar::new(),
        }))
    }

    /// What `file` in `workspace` holds.
    ///
    /// # Errors
    /// The file is not one that is read, or the vault cannot be.
    pub fn scan(&self, workspace: &Path, file: &str) -> Result<EnvScan, EnvFileError> {
        Ok(self.0.plan(workspace, file)?.scan)
    }

    /// Stores names of the file in the vault, all or none, then does what `options` ask with the file. What
    /// fails after the names were stored is in [`EnvImportResult::file_problem`].
    ///
    /// # Errors
    /// Nothing was stored and the file is as it was.
    pub fn import(
        &self,
        workspace: &Path,
        file: &str,
        options: &EnvImportOptions,
    ) -> Result<EnvImportResult, EnvFileError> {
        self.0.import(workspace, file, options)
    }

    /// The secrets of the workspace that `cwd` belongs to, for the environment of a session there. Empty when
    /// there are none or the vault cannot be read. `Debug` of the values prints nothing.
    pub fn workspace_secrets(&self, cwd: &Path) -> BTreeMap<String, Secret> {
        self.0.workspace_secrets(cwd)
    }

    /// Writes the workspace's secrets into `file` for `minutes` (1 to 240). Refused in a folder a cloud
    /// program uploads, and unless git ignores the file.
    ///
    /// # Errors
    /// Why it was refused or could not be written; the file is as it was.
    pub fn materialize(
        &self,
        workspace: &Path,
        file: &str,
        minutes: u32,
    ) -> Result<Materialized, EnvFileError> {
        let minutes = minutes.clamp(1, MAX_MINUTES);
        self.materialize_for(
            workspace,
            file,
            Duration::from_secs(u64::from(minutes) * 60),
        )
    }

    /// [`EnvFiles::materialize`] for any time (a test does not wait a minute).
    #[doc(hidden)]
    pub fn materialize_for(
        &self,
        workspace: &Path,
        file: &str,
        time: Duration,
    ) -> Result<Materialized, EnvFileError> {
        Shared::materialize(&self.0, workspace, file, time)
    }

    /// Blanks what [`EnvFiles::materialize`] wrote, or, when nothing is recorded, every name of the
    /// workspace's secrets.
    ///
    /// # Errors
    /// The file is not one that is read or could not be written; the record of it stays.
    pub fn unmaterialize(
        &self,
        workspace: &Path,
        file: &str,
    ) -> Result<Unmaterialized, EnvFileError> {
        self.0.unmaterialize(workspace, file)
    }

    /// At start: blanks every file the journal lists, which an engine that was stopped could not.
    pub fn reblank_journal(&self) -> Reblanked {
        let mut timers = self.0.timers();
        let journal = self.0.read_journal();
        for e in journal.iter().flat_map(|j| &j.ours) {
            timers.written.remove(&key(&e.path));
        }
        self.0.changed.notify_all();
        self.0.reblank(journal, Vec::new())
    }

    /// At shutdown: blanks every file that was written now or is in the journal.
    pub fn unmaterialize_all(&self) -> Reblanked {
        let mut timers = self.0.timers();
        let written = std::mem::take(&mut timers.written).into_values();
        self.0.changed.notify_all();
        self.0
            .reblank(self.0.read_journal(), written.map(|w| w.0).collect())
    }
}

/// `v` as a value of a `.env` line.
fn quoted(v: &str) -> String {
    if v.contains(['\'', '\r', '\n']) {
        let v = v
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        format!("\"{v}\"")
    } else {
        format!("'{v}'")
    }
}

/// `text`, in which the names of `env` are blank, with their values: a `NAME=` line is filled, a name that is
/// not there is added at the end.
fn filled(text: &str, env: &BTreeMap<String, Secret>) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let assignments = parse_dot_env(text).assignments;
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
        .collect();
    for a in &assignments {
        let line = a.start_line.checked_sub(1).and_then(|i| lines.get_mut(i));
        if let (Some(value), Some(line)) = (env.get(&a.name), line)
            && line.ends_with(&format!("{}=", a.name))
        {
            line.push_str(&quoted(value.expose()));
        }
    }
    let mut out = lines.join(eol);
    for (name, value) in env {
        if assignments.iter().any(|a| a.name == *name) {
            continue;
        }
        if !out.is_empty() && !out.ends_with(eol) {
            out.push_str(eol);
        }
        out.extend([name, "=", &quoted(value.expose()), eol]);
    }
    out
}

/// How long the values may stay: until the time is over by the one clock or the other. `left` is by the clock
/// that nobody sets and that may stand still while the machine sleeps, `until` and `now` are epoch ms.
fn time_left(left: Duration, until: u64, now: u64) -> Duration {
    left.min(Duration::from_millis(until.saturating_sub(now)))
}

fn now_ms() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "a date in milliseconds is far below 2^53"
)]
fn js_number(ms: u64) -> f64 {
    ms as f64
}

impl Shared {
    fn timers(&self) -> MutexGuard<'_, Timers> {
        self.timers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn crypto(&self) -> &FipsCrypto {
        self.store.vault().crypto()
    }

    fn git<'a>(&'a self, ws: &'a str) -> Git<'a> {
        Git {
            program: self.git.as_deref(),
            ws,
        }
    }

    fn plan(&self, workspace: &Path, file: &str) -> Result<Plan, EnvFileError> {
        let ws = real_workspace(workspace)?;
        let path = env_file_of(&ws, file)?;
        // Git first, so that a scan is never older than its answers. No file, nothing to ask about.
        let git = self.git(&ws);
        let there =
            !matches!(fs::symlink_metadata(&path), Err(e) if e.kind() == io::ErrorKind::NotFound);
        let inside = there && git.is_inside();
        let (answer, ever) = if inside {
            (git.check_ignore(file), git.ever_committed(file))
        } else {
            (None, None)
        };
        let git_ignores = there && git.is_ignored(answer, file)?;
        let unclear = if inside {
            answer.is_none() || ever.is_none()
        } else {
            there && has_repository(&ws)
        };
        let text = read_env_file(&ws, &path)?;
        let exists = text.is_some();
        let (is_git, ignored) = (exists && inside, exists && git_ignores);
        let committed = ever.filter(|_| exists);
        let tracked = committed == Some(true) || (is_git && !ignored) || (exists && unclear);

        let vault = self.store.vault().read();
        if let Some(why) = vault.problem {
            return Err(failed(format!("the vault is unreadable: {why}")));
        }
        let parsed = parse_dot_env(text.as_ref().map_or("", |t| &t.text));
        let providers = provider_key_envs();
        // Slots are filled in the order in which the engine looks for a token, rows shown in the file's.
        let mut entries = parsed.entries();
        entries.sort_by_key(|a| a.name == "GH_TOKEN");
        let mut filled: HashMap<String, &str> = HashMap::new();
        let mut rows = Vec::new();
        for a in entries {
            // A name that is too long has no entry; it is blocked below.
            let own = if is_env_name(&a.name) {
                workspace_ref(self.crypto(), &ws, &a.name).map_err(failed)?
            } else {
                String::new()
            };
            let mut slot =
                map_env_name(&a.name, &a.value, &providers, |_| own.clone()).map_err(failed)?;
            let from_repo = tracked && slot.slot != EnvSlotKind::Workspace;
            if from_repo {
                slot.slot = EnvSlotKind::Workspace;
                slot.reference = own;
                slot.env_name.clone_from(&a.name);
                slot.host = None;
            }
            let status = match vault.entries.get(&slot.reference) {
                None => EnvStatus::New,
                Some(held) if held.value.expose() == a.value => EnvStatus::Same,
                Some(_) => EnvStatus::Replaces,
            };
            let blocked = if a.value.is_empty() {
                Some("empty value".to_owned())
            } else if slot.slot == EnvSlotKind::Workspace && !may_hold_workspace_env(&a.name) {
                Some("reserved name".to_owned())
            } else if let Some(by) = filled.get(&slot.reference) {
                Some(format!("same slot as {by}"))
            } else {
                filled.insert(slot.reference.clone(), &a.name);
                None
            };
            rows.push(Planned {
                row: EnvScanRow {
                    name: a.name.clone(),
                    line: a.start_line,
                    slot: slot.slot,
                    reference: slot.reference,
                    env_name: slot.env_name,
                    kind: slot.kind,
                    host: slot.host,
                    last4: vault_last4(&a.value, slot.kind).filter(|l| !l.is_empty()),
                    status,
                    blocked,
                    from_repo,
                },
                value: a.value.clone(),
            });
        }
        rows.sort_by_key(|r| r.row.line);
        let problems = parsed.problems.iter().map(|p| EnvProblem {
            line: p.line,
            reason: p.reason,
        });
        Ok(Plan {
            scan: EnvScan {
                file: file.to_owned(),
                exists,
                rows: rows.iter().map(|r| r.row.clone()).collect(),
                problems: problems.collect(),
                is_git,
                ignored,
                committed,
                tracked,
                workspace: ws,
            },
            rows,
            text,
        })
    }

    fn import(
        &self,
        workspace: &Path,
        file: &str,
        options: &EnvImportOptions,
    ) -> Result<EnvImportResult, EnvFileError> {
        let Plan { scan, rows, text } = self.plan(workspace, file)?;
        let Some(text) = text else {
            return Err(failed(format!("{file} was not found in the workspace")));
        };
        let mut skipped = Vec::new();
        let mut skip = |name: &str, reason: &str| {
            skipped.push(EnvSkipped {
                name: name.to_owned(),
                reason: reason.to_owned(),
            });
        };
        let mut take = Vec::new();
        for r in &rows {
            let name = &r.row.name;
            if options.names.as_ref().is_some_and(|w| !w.contains(name)) {
                continue;
            }
            if let Some(why) = &r.row.blocked {
                skip(name, why);
            } else if r.row.status == EnvStatus::Replaces
                && r.row.slot != EnvSlotKind::Workspace
                && !options.confirm_replace.contains(name)
            {
                skip(
                    name,
                    "would replace your saved key; confirm the replacement to import it",
                );
            } else {
                take.push(r);
            }
        }
        let wanted: BTreeSet<&String> = options.names.iter().flatten().collect();
        for name in wanted {
            if !rows.iter().any(|r| r.row.name == *name) {
                skip(name, "not in the file");
            }
        }
        if !take.is_empty() {
            self.store_rows(&scan, &take)?;
        }

        let mut problems = Vec::new();
        let mut blanked = false;
        if options.blank && !take.is_empty() {
            match self.blank_imported(&scan.workspace, file, text, &take) {
                Ok(changed) => blanked = changed,
                Err(e) => problems.push(format!(
                    "{file} was not blanked and may still hold the values ({e})"
                )),
            }
        }
        let mut gitignored = false;
        if options.gitignore && !scan.ignored {
            match add_to_ignore_file(&scan.workspace, file) {
                Ok(()) => gitignored = true,
                Err(e) => problems.push(format!("{file} was not added to .gitignore ({e})")),
            }
        }
        Ok(EnvImportResult {
            imported: take
                .iter()
                .map(|r| EnvImported {
                    name: r.row.name.clone(),
                    reference: r.row.reference.clone(),
                    slot: r.row.slot,
                    env_name: r.row.env_name.clone(),
                })
                .collect(),
            skipped,
            blanked,
            gitignored,
            committed: scan.committed,
            file_problem: (!problems.is_empty()).then(|| problems.join("; ")),
        })
    }

    /// One write to the vault, then the engine's own environment.
    fn store_rows(&self, scan: &EnvScan, take: &[&Planned]) -> Result<(), EnvFileError> {
        let folder = Path::new(&scan.workspace)
            .file_name()
            .map_or(scan.workspace.as_str().into(), |n| n.to_string_lossy());
        let file = &scan.file;
        let mut set = BTreeMap::new();
        let mut meta = BTreeMap::new();
        for Planned { row, value } in take {
            let name = &row.name;
            let workspace = row.slot == EnvSlotKind::Workspace;
            let label = match row.host {
                Some(host) => format!("{host} token (from {file})"),
                None if row.from_repo => {
                    format!("{name} ({folder}, from the repository's {file})")
                }
                None if workspace => format!("{name} ({folder})"),
                None => name.clone(),
            };
            let patch = VaultMetaPatch {
                kind: Some(row.kind),
                label: Some(label),
                env_name: Some(row.env_name.clone()),
                host: row.host.map(str::to_owned),
                workspace: workspace.then(|| scan.workspace.clone()),
                rotated_at: (row.status == EnvStatus::Replaces).then(|| js_number(now_ms())),
                ..VaultMetaPatch::default()
            };
            meta.insert(row.reference.clone(), patch);
            set.insert(row.reference.clone(), Secret::from(value.as_str()));
        }
        self.store
            .put_many_readable(set, meta, VaultSource::EnvImport)
            .map_err(|e| failed(format!("{e}; the file was left as it was")))?;
        for Planned { row, value } in take {
            if row.slot == EnvSlotKind::ProviderKey {
                self.env.set(&row.env_name, value);
            }
        }
        self.env.refresh();
        Ok(())
    }

    /// Blanks what was imported, in the very text it was imported from.
    fn blank_imported(
        &self,
        ws: &str,
        file: &str,
        read: EnvText,
        take: &[&Planned],
    ) -> Result<bool, EnvFileError> {
        let _one = self.timers();
        let path = env_file_of(ws, file)?;
        let now = read_env_file(ws, &path)?;
        let read = read.into_editable(file)?;
        if now.is_none_or(|n| n.text != read) {
            return Err(failed("it changed while it was imported"));
        }
        let next = blank_dot_env(&read, |a| take.iter().any(|t| t.row.name == a.name));
        if next == read {
            return Ok(false);
        }
        replace(&path, next.as_bytes(), self.rename)?;
        Ok(true)
    }

    fn workspace_secrets(&self, cwd: &Path) -> BTreeMap<String, Secret> {
        let mut env = BTreeMap::new();
        let Some(Ok(cwd)) = cwd.to_str().filter(|_| cwd.exists()).map(real_path) else {
            return env;
        };
        let vault = self.store.vault().read();
        let scoped = || {
            vault.entries.iter().filter_map(|(r, e)| {
                let ws = e.meta.workspace.as_deref()?;
                let name = e.meta.env_name.as_deref()?;
                r.starts_with("ws:").then_some((r, ws, name, &e.value))
            })
        };
        let Some(ours) = owning_workspace(&cwd, scoped().map(|(_, ws, ..)| ws)) else {
            return env;
        };
        for (reference, ws, name, value) in scoped() {
            let is_ours = ws == ours
                && workspace_ref(self.crypto(), ours, "X").is_ok_and(|x| {
                    x.strip_suffix('X')
                        .is_some_and(|p| reference.starts_with(p))
                });
            if is_ours && !value.expose().is_empty() && may_hold_workspace_env(name) {
                env.insert(name.to_owned(), value.clone());
            }
        }
        env
    }

    // ---- the journal ----

    /// An error, and so no write over it, when the file is there and not understood.
    fn read_journal(&self) -> Result<Journal, EnvFileError> {
        let not_read = |why: String| {
            let file = self.journal.display();
            failed(format!(
                "the journal of written .env files, {file}, {why}; it was left as it is"
            ))
        };
        let read = open_no_follow(&self.journal, fs::OpenOptions::new().read(true))
            .and_then(|f| read_open(f, MAX_JOURNAL_BYTES));
        let bytes = match read {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Journal::default()),
            Err(e) => return Err(not_read(format!("cannot be read ({e})"))),
        };
        let list: Vec<Value> =
            serde_json::from_slice(&bytes).map_err(|_| not_read("is not understood".to_owned()))?;
        let mut journal = Journal::default();
        for value in list {
            match Entry::deserialize(&value) {
                Ok(entry) if entry.is_valid() => journal.ours.push(entry),
                _ => journal.others.push(value),
            }
        }
        Ok(journal)
    }

    fn write_journal(&self, journal: Journal) -> Result<(), EnvFileError> {
        let mut list = journal.others;
        list.extend(journal.ours.into_iter().map(|e| {
            // Whole milliseconds without a fraction, as the TypeScript writes them.
            let mut value = serde_json::json!({
                "path": e.path, "names": e.names, "until": number(e.until), "digests": e.digests,
            });
            if let Some(fields) = value.as_object_mut() {
                fields.extend(e.rest);
            }
            value
        }));
        if let Some(dir) = self.journal.parent() {
            make_private_dir(dir).map_err(failed)?;
        }
        let text = Value::Array(list).to_string();
        replace(&self.journal, text.as_bytes(), |a, b| fs::rename(a, b))
    }

    /// Records `entry` for its path in place of what was there, or, with `None`, nothing.
    fn journal_set(&self, path: &str, entry: Option<&Entry>) -> Result<(), EnvFileError> {
        let mut all = self.read_journal()?;
        all.ours.retain(|e| key(&e.path) != key(path));
        all.ours.extend(entry.cloned());
        self.write_journal(all)
    }

    /// Blanks each file of the journal and of `written`; what fails stays in the journal, and so does what
    /// is not understood of it.
    fn reblank(&self, journal: Result<Journal, EnvFileError>, written: Vec<Entry>) -> Reblanked {
        let mut done = Reblanked::default();
        let (journaled, others) = match journal {
            Ok(j) => (j.ours, Some(j.others)),
            Err(why) => {
                crate::note(format_args!("[vault-env] {why}"));
                done.failed += 1;
                (Vec::new(), None)
            }
        };
        if let Some(n) = others.as_ref().map(Vec::len).filter(|n| *n > 0) {
            crate::note(format_args!(
                "[vault-env] {n} entries of the journal of written .env files are not understood; they were kept"
            ));
            done.failed += n;
        }
        let mut all: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        for e in journaled.into_iter().chain(written) {
            all.entry(key(&e.path)).or_default().push(e);
        }
        let mut keep = Vec::new();
        for e in all.into_values().filter_map(Entry::merge) {
            let path = Path::new(&e.path);
            let dir = path.parent().unwrap_or(Path::new(""));
            if fs::symlink_metadata(dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
                continue;
            }
            let blanked = (|| {
                let ws = real_workspace(dir)?;
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                self.reblank_at(&ws, &env_file_of(&ws, name)?, &e)
            })();
            match blanked {
                Ok(changed) => done.reblanked += usize::from(changed),
                Err(why) => {
                    crate::note(format_args!(
                        "[vault-env] a written .env could not be blanked again: {why}"
                    ));
                    done.failed += 1;
                    keep.push(e);
                }
            }
        }
        let written = others.map(|others| self.write_journal(Journal { ours: keep, others }));
        if let Some(Err(why)) = written {
            crate::note(format_args!(
                "[vault-env] the journal of written .env files was not updated: {why}"
            ));
        }
        done
    }

    /// Blanks the values that `entry` says LUCID wrote.
    fn reblank_at(&self, ws: &str, path: &Path, entry: &Entry) -> Result<bool, EnvFileError> {
        Self::blank_where(ws, path, |a| {
            Ok(entry.digest_of(self.crypto(), a)?.is_some())
        })
    }

    /// Blanks the values that `pick` takes, all or none, and removes the temporary files.
    fn blank_where(
        ws: &str,
        path: &Path,
        pick: impl Fn(&DotEnvAssignment) -> Result<bool, EnvFileError>,
    ) -> Result<bool, EnvFileError> {
        // Both are tried, whichever fails.
        let removed = remove_temps(path);
        let blanked = Self::blank_file(ws, path, pick)?;
        removed.map(|()| blanked)
    }

    fn blank_file(
        ws: &str,
        path: &Path,
        pick: impl Fn(&DotEnvAssignment) -> Result<bool, EnvFileError>,
    ) -> Result<bool, EnvFileError> {
        let Some(text) = read_env_file(ws, path)? else {
            return Ok(false);
        };
        let text = text.into_editable(".env")?;
        let mut lines = BTreeSet::new();
        for a in parse_dot_env(&text).assignments {
            if pick(&a)? {
                lines.insert(a.start_line);
            }
        }
        let next = blank_dot_env(&text, |a| lines.contains(&a.start_line));
        if next == text {
            return Ok(false);
        }
        replace(path, next.as_bytes(), |a, b| fs::rename(a, b))?;
        Ok(true)
    }

    // ---- writing the values ----

    fn is_synced(&self, path: &str) -> bool {
        let env = SyncedPathEnv {
            env: &self.host.env,
            home: &self.host.home,
            platform: &self.host.platform,
        };
        is_synced_path(path, &env)
    }

    fn materialize(
        this: &Arc<Shared>,
        workspace: &Path,
        file: &str,
        time: Duration,
    ) -> Result<Materialized, EnvFileError> {
        let ws = real_workspace(workspace)?;
        let path = env_file_of(&ws, file)?;
        let git = this.git(&ws);
        let answer = git.is_inside().then(|| git.check_ignore(file)).flatten();
        let ignored = git.is_ignored(answer, file)?;
        let mut timers = this.timers();
        let current = read_env_file(&ws, &path)?;
        if this.is_synced(&ws) {
            return Err(failed(format!(
                "{file} was not written: this folder is synced by a cloud client, which would upload the plaintext file and keep versions of it even after it is blanked again"
            )));
        }
        if !ignored {
            return Err(failed(format!(
                "{file} is not git-ignored; add it to .gitignore first"
            )));
        }
        let env = this.workspace_secrets(Path::new(&ws));
        if env.is_empty() {
            return Err(failed(
                "this workspace has no workspace-scoped secrets to write",
            ));
        }
        let names: Vec<String> = env.keys().cloned().collect();
        let text = current.map_or(Ok(String::new()), |t| t.into_editable(file))?;
        let out = filled(&blank_dot_env(&text, |a| env.contains_key(&a.name)), &env);
        let assignments = parse_dot_env(&out).assignments;

        let until = now_ms() + u64::try_from(time.as_millis()).unwrap_or(0);
        let mut salt = [0; 16];
        this.crypto().random(&mut salt).map_err(failed)?;
        let salt = hex(&salt);
        let path_text = path.to_str().unwrap_or_default().to_owned();
        let mut now = Entry {
            path: path_text.clone(),
            names: names.clone(),
            until: js_number(until),
            digests: Vec::new(),
            rest: Map::new(),
        };
        for a in &assignments {
            if !a.value.is_empty() && env.contains_key(&a.name) {
                now.digests
                    .push(digest(this.crypto(), &salt, &a.name, &a.value)?);
            }
        }
        // The journal first: no value is in the file that a crash would leave without a record. It keeps what
        // earlier writes of this file put there, such as a name that left the vault since.
        let slot = key(&path_text);
        let mut journaled = this.read_journal()?.ours;
        journaled.retain(|e| key(&e.path) == slot);
        let earlier = timers.written.get(&slot).map(|w| w.0.clone());
        let mut entry = Entry::merge(journaled.into_iter().chain(earlier).chain([now]))
            .ok_or_else(|| failed("nothing to record"))?;
        this.journal_set(&path_text, Some(&entry))?;
        replace(&path, out.as_bytes(), this.rename)?;

        // Written: only what the file holds now is still of interest.
        let narrowed = (|| {
            let (mut names_held, mut digests) = (BTreeSet::new(), Vec::new());
            for a in &assignments {
                if let Some(d) = entry.digest_of(this.crypto(), a)? {
                    names_held.insert(a.name.clone());
                    digests.push(d.to_owned());
                }
            }
            entry.names = names_held.into_iter().collect();
            entry.digests = digests;
            this.journal_set(&path_text, Some(&entry))
        })();
        if let Err(why) = narrowed {
            crate::note(format_args!(
                "[vault-env] the journal keeps the earlier, wider record: {why}"
            ));
        }
        timers.next += 1;
        let id = timers.next;
        timers.written.insert(slot.clone(), (entry, id));
        // The thread that waited for an earlier write of this file ends.
        this.changed.notify_all();
        drop(timers);
        let deadline = Instant::now() + time;
        let shared = Arc::clone(this);
        let started = thread::Builder::new()
            .name("env-reblank".to_owned())
            .spawn(move || shared.reblank_at_deadline(&slot, id, deadline, until));
        if let Err(e) = started {
            // Nothing would end it: it is ended now.
            this.unmaterialize_path(&path_text)?;
            return Err(failed(e));
        }
        Ok(Materialized {
            path: file.to_owned(),
            names,
            until,
        })
    }

    /// Sleeps until the deadline or, by the wall clock, `until`, or until write number `id` of the file is no
    /// longer the current one.
    fn reblank_at_deadline(&self, slot: &str, id: u64, deadline: Instant, until: u64) {
        let mut timers = self.timers();
        loop {
            let Some((entry, _)) = timers.written.get(slot).filter(|w| w.1 == id) else {
                return;
            };
            let left = deadline.saturating_duration_since(Instant::now());
            let left = time_left(left, until, now_ms());
            if left.is_zero() {
                let path = entry.path.clone();
                drop(timers);
                if let Err(why) = self.unmaterialize_path(&path) {
                    crate::note(format_args!(
                        "[vault-env] a written .env could not be blanked again: {why}"
                    ));
                }
                return;
            }
            timers = self
                .changed
                .wait_timeout(timers, left.min(WAKE))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn unmaterialize_path(&self, path: &str) -> Result<Unmaterialized, EnvFileError> {
        let path = Path::new(path);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        self.unmaterialize(path.parent().unwrap_or(Path::new("")), name)
    }

    fn unmaterialize(&self, workspace: &Path, file: &str) -> Result<Unmaterialized, EnvFileError> {
        let ws = real_workspace(workspace)?;
        let path = env_file_of(&ws, file)?;
        let path_text = path.to_str().unwrap_or_default();
        let slot = key(path_text);
        let mut timers = self.timers();
        // One that cannot be read is reported below, where the record would go.
        let mut journaled = self.read_journal().unwrap_or_default().ours;
        journaled.retain(|e| key(&e.path) == slot);
        let written = timers.written.get(&slot).map(|w| w.0.clone());
        let exists = fs::symlink_metadata(&path).is_ok();
        let entry = Entry::merge(journaled.into_iter().chain(written));
        let (blanked, names) = if let Some(e) = entry {
            (self.reblank_at(&ws, &path, &e)?, e.names)
        } else {
            let secrets = self.workspace_secrets(Path::new(&ws));
            let blanked = Self::blank_where(&ws, &path, |a| Ok(secrets.contains_key(&a.name)))?;
            (blanked, secrets.into_keys().collect())
        };
        timers.written.remove(&slot);
        self.changed.notify_all();
        if let Err(why) = self.journal_set(path_text, None) {
            crate::note(format_args!(
                "[vault-env] the journal of written .env files was not updated: {why}"
            ));
        }
        Ok(Unmaterialized {
            blanked,
            names: if exists { names } else { Vec::new() },
        })
    }
}

/// `n` as `JSON.stringify` writes it.
fn number(n: f64) -> Value {
    crate::js::number(&n, serde_json::value::Serializer).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_over_by_whichever_clock_says_so_first() {
        let (minute, hour) = (Duration::from_secs(60), Duration::from_secs(3600));
        // The machine slept for an hour: one clock stood still.
        assert_eq!(time_left(minute, 1_000, 3_601_000), Duration::ZERO);
        // The clock was set back.
        assert_eq!(time_left(Duration::ZERO, 3_601_000, 1_000), Duration::ZERO);
        assert_eq!(time_left(hour, 61_000, 1_000), minute);
        assert_eq!(time_left(minute, 3_601_000, 1_000), minute);
    }
}
