// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! LUCID's own host git on a repository an agent can write (port of `desktop/host_git.ts`, with
//! `scrubChildEnv` of `desktop/child_env.ts` and `hold` and `emptyHooksDir` of
//! `desktop/git_broker.ts`).
//!
//! An agent can write a repository's `.git/config`, `.git/hooks` and `.git/info/attributes`, so a
//! plain git run as the user would start what they name. Every call of `HostGit::run`:
//!
//! - **find**: `git rev-parse`, under the forced `-c` set, names the git dir, the common dir and the
//!   work tree. A folder outside any repository gets git's own answer (`refused` is `None`).
//! - **pin**: `GIT_DIR`, `GIT_COMMON_DIR` and `GIT_WORK_TREE` name what was found. On Windows the
//!   common dir and the git dir are held against rename, and the config files and the list of
//!   borrowed objects against any write, for the whole call. The work tree must be the folder whose
//!   own `.git` leads there.
//! - **check**: the common dir's `config`, and the git dir's `config.worktree` when there is one, may
//!   hold only the keys of `host_refused_config_key`'s allowlist and the values of
//!   `refused_config_value`. A config that cannot be read refuses the call. Objects borrowed through
//!   `objects/info/alternates` must lie in the repository.
//! - **forced**: the broker's `-c` set and environment (`forced_config`, `broker_env`), with
//!   LUCID's tokens and every provider key scrubbed out first (`scrub_child_env`). Provider names
//!   that cannot be read refuse the call. `Hooks::Repository` runs hooks from
//!   `<common dir>/hooks`, named on the command line.
//! - **offline**: an object a partial clone lacks is not downloaded, except with `lazy_fetch`, and
//!   such a download asks for no password.
//! - **end**: a call that runs out of time while git runs ends git and its process group. A program
//!   git leaves behind after its own end is not ended: the call stops reading its output at the time
//!   limit and returns.
//!
//! `HostGit::own_git` runs the same forced settings on a repository of LUCID's own. Diff-like
//! callers add `--no-textconv --no-ext-diff`, so a driver the user defined globally never runs on
//! agent-written files either. The calls block; run them off the UI thread.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use regex::RegexSet;

use crate::fsread::read_bytes;
use crate::git_broker::{
    BrokerEnvOpts, broker_env, forced_config, key_label, refused_config_key, refused_config_value,
};
use crate::js::{is_js_ws, js_trim};
use crate::repo_fs::{git_dir_of, key_of, resolve, text_of};

/// The time a call gets when its caller names none.
pub const HOST_GIT_TIMEOUT: Duration = Duration::from_secs(60);
/// The output bytes a call keeps when its caller names no cap.
pub const HOST_GIT_CAP: usize = 64 * 1024 * 1024;

const LATE: &str = "git gave no answer in time";
/// The largest answer of a config check, and the largest list of borrowed objects read.
const MAX_CHECKED: usize = 1024 * 1024;

/// Where the repository holding a folder keeps its files.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct HostRepoPaths {
    /// The git dir.
    pub git_dir: PathBuf,
    /// The common git dir (config, objects, branches).
    pub common_dir: PathBuf,
    /// The top folder of the work tree.
    pub top: PathBuf,
}

/// Which hooks a call runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "a repository's hooks run or do not"
)]
pub enum Hooks {
    /// None.
    #[default]
    Off,
    /// The repository's own, from `<common dir>/hooks` (the commit panel's Commit).
    Repository,
}

/// The settings of one [`HostGit::run`] call.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS options record")]
pub struct HostGitOptions<'a> {
    /// When git is stopped.
    pub timeout: Duration,
    /// Stdout bytes kept; past it git is stopped and the result is ok and `capped`.
    pub cap: usize,
    /// Which hooks run.
    pub hooks: Hooks,
    /// The call rewrites the repository config (`branch -d`), so the config is checked but not held
    /// open. Such a call runs nothing from config.
    pub writes_config: bool,
    /// The folder must be the top folder of the repository.
    pub top: bool,
    /// Let git download an object the repository lacks from its remote (a partial clone).
    pub lazy_fetch: bool,
    /// Written to git's stdin.
    pub stdin: Option<&'a str>,
    /// Extra environment, kept as given. `GIT_DIR`, `GIT_COMMON_DIR` and `GIT_WORK_TREE` are always
    /// the ones found.
    pub env: &'a [(&'a str, &'a str)],
}

impl Default for HostGitOptions<'_> {
    fn default() -> Self {
        Self {
            timeout: HOST_GIT_TIMEOUT,
            cap: HOST_GIT_CAP,
            hooks: Hooks::Off,
            writes_config: false,
            top: false,
            lazy_fetch: false,
            stdin: None,
            env: &[],
        }
    }
}

/// The settings of one [`HostGit::own_git`] call.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS options record")]
pub struct OwnGitOptions<'a> {
    /// When git is stopped.
    pub timeout: Duration,
    /// Written to git's stdin.
    pub stdin: Option<&'a str>,
    /// Another repository's `objects` folder, read for the objects this one does not have.
    pub objects: Option<&'a Path>,
    /// A network call: ssh is allowed beside https, with this command (the user's own
    /// `core.sshCommand`, "" for none). ssh and the login helper are told not to ask. The user's
    /// proxy, ssh and git host token variables apply, no global or system config is read and no
    /// redirect is followed.
    pub network: Option<&'a str>,
    /// Extra environment, kept as given.
    pub env: &'a [(&'a str, &'a str)],
}

impl Default for OwnGitOptions<'_> {
    fn default() -> Self {
        Self {
            timeout: HOST_GIT_TIMEOUT,
            stdin: None,
            objects: None,
            network: None,
            env: &[],
        }
    }
}

/// What a call gave. `Debug` prints no output of git.
#[derive(Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct HostGitResult {
    /// Exit 0, or output cut at the cap (the caller reads what it got).
    pub ok: bool,
    /// Git's exit code; 128 plus the signal that ended it, -1 when it did not start.
    pub code: i32,
    /// Stdout.
    pub out: String,
    /// Stderr, or why git did not run.
    pub err: String,
    /// The output was cut at the cap.
    pub capped: bool,
    /// Why LUCID did not run git on this repository; `err` then says the same.
    pub refused: Option<String>,
    /// The config key a refusal is about, its subsection left out.
    pub refused_key: Option<String>,
}

impl fmt::Debug for HostGitResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostGitResult")
            .field("ok", &self.ok)
            .field("code", &self.code)
            .field("capped", &self.capped)
            .field("refused_key", &self.refused_key)
            .finish_non_exhaustive()
    }
}

impl HostGitResult {
    /// Git did not run, and no setting of a repository is the reason.
    fn stopped(err: String) -> Self {
        Self {
            ok: false,
            code: 128,
            out: String::new(),
            err,
            capped: false,
            refused: None,
            refused_key: None,
        }
    }

    fn refusal(why: String, key: Option<String>) -> Self {
        Self {
            refused: Some(why.clone()),
            refused_key: key,
            ..Self::stopped(why)
        }
    }

    fn ran(ran: Ran) -> Self {
        Self {
            ok: ran.ok,
            code: ran.code,
            out: text_of(ran.out),
            err: ran.err,
            capped: ran.capped,
            refused: None,
            refused_key: None,
        }
    }
}

/// What host git needs from the engine. `Debug` prints no environment.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "the caller fills every input")]
pub struct HostGit {
    /// git, by its absolute path.
    pub git: PathBuf,
    /// The engine's own environment, unscrubbed.
    pub env: BTreeMap<String, String>,
    /// The env names Settings > Providers configures and the keys the user saved, or why they could
    /// not be read: then no call runs.
    pub provider_names: Result<Vec<String>, String>,
    /// The engine's data folder, for the empty hooks folder on Windows.
    pub data_root: Option<PathBuf>,
}

impl fmt::Debug for HostGit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostGit")
            .field("git", &self.git)
            .finish_non_exhaustive()
    }
}

/// What `rev-parse` says about a folder.
enum Located {
    Found(HostRepoPaths),
    /// Git's own answer: no repository, or git did not run.
    Not(String),
    /// An answer LUCID does not act on.
    Refused(String),
}

impl HostGit {
    fn names(&self) -> Result<&[String], String> {
        self.provider_names.as_deref().map_err(|e| {
            format!("LUCID could not read the provider key names to keep them out of git's environment, so it did not run git: {e}")
        })
    }

    /// The engine's environment minus LUCID's tokens and every provider key, minus every `GIT_*` and
    /// proxy variable, plus the broker's.
    fn base_env(&self, names: &[String], keep: &[&str]) -> BTreeMap<String, String> {
        let scrubbed = scrub_child_env(&self.env, names, keep);
        let mut env = broker_env(&scrubbed, BrokerEnvOpts::default());
        env.insert("GIT_NO_LAZY_FETCH".into(), "1".into());
        env
    }

    fn command(&self, env: &BTreeMap<String, String>) -> Command {
        let mut command = Command::new(&self.git);
        command.current_dir(std::env::temp_dir());
        command.env_clear().envs(env);
        command
    }

    fn var(&self, name: &str) -> Option<&str> {
        if cfg!(windows) {
            self.env
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        } else {
            self.env.get(name).map(String::as_str)
        }
    }

    fn locate(&self, dir: &Path, names: &[String], timeout: Duration) -> Located {
        let hooks = match empty_hooks_dir(self.data_root.as_deref()) {
            Ok(hooks) => hooks,
            Err(e) => return Located::Not(e.to_string()),
        };
        let mut command = self.command(&self.base_env(names, &[]));
        force(&mut command, &hooks);
        command.arg("-C").arg(dir).args([
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ]);
        let ran = bounded(command, timeout, 64 * 1024, None);
        let not_one = |err: String| {
            Located::Not(if err.is_empty() {
                "not a git repository".into()
            } else {
                err
            })
        };
        if ran.code != 0 {
            return not_one(ran.err);
        }
        let Ok(out) = std::str::from_utf8(&ran.out) else {
            return Located::Refused("git answered with a path that is not UTF-8 text, so LUCID does not run git on this repository.".into());
        };
        // One path a line, as git prints it: a name may begin or end with a blank.
        let mut lines = out
            .split_terminator('\n')
            .map(|l| l.strip_suffix('\r').filter(|_| cfg!(windows)).unwrap_or(l));
        match (lines.next(), lines.next(), lines.next(), lines.next()) {
            (Some(git_dir), Some(common_dir), Some(top), None)
                if !git_dir.is_empty() && !common_dir.is_empty() && !top.is_empty() =>
            {
                Located::Found(HostRepoPaths {
                    git_dir: resolve(Path::new(git_dir), ""),
                    common_dir: resolve(Path::new(common_dir), ""),
                    top: resolve(Path::new(top), ""),
                })
            }
            (.., Some(_)) => Located::Refused("git answered with more than three paths (a folder name with a line break), so LUCID does not run git on this repository.".into()),
            _ => not_one(ran.err),
        }
    }

    /// Where the repository holding `dir` keeps its files, as git finds them under the forced config
    /// (`rev-parse` runs no hook, filter or fsmonitor).
    ///
    /// # Errors
    ///
    /// Git's own answer for a folder outside any repository, or why git did not run.
    pub fn repo_paths(&self, dir: &Path, timeout: Duration) -> Result<HostRepoPaths, String> {
        match self.locate(dir, self.names()?, timeout) {
            Located::Found(found) => Ok(found),
            Located::Not(err) | Located::Refused(err) => Err(err),
        }
    }

    /// Runs `git -C dir <args>` as the user under the rules in the module header.
    pub fn run(&self, dir: &Path, args: &[&str], o: &HostGitOptions<'_>) -> HostGitResult {
        let names = match self.names() {
            Ok(names) => names,
            Err(why) => return HostGitResult::refusal(why, None),
        };
        let found = match self.locate(dir, names, o.timeout) {
            Located::Found(found) => found,
            Located::Not(err) => return HostGitResult::stopped(err),
            Located::Refused(why) => return HostGitResult::refusal(why, None),
        };
        if o.top && !same_folder(&found.top, dir) {
            return HostGitResult::stopped("not a git repository".into());
        }
        // `core.worktree` can name any folder as the work tree; only the one whose own `.git` leads
        // here is used.
        if !git_dir_of(&found.top).is_some_and(|own| same_folder(&own, &found.git_dir)) {
            return HostGitResult::refusal(
                format!(
                    "The git settings of this repository (core.worktree) name {} as its folder, which is not where the repository is, so LUCID does not run git on it.",
                    found.top.display()
                ),
                Some("core.worktree".into()),
            );
        }
        // git writes no `commondir` into a work tree's own `.git` folder.
        let dot_git = found.top.join(".git");
        let redirect = dot_git.join("commondir");
        // The common dir git named is checked too: the file may be gone again by now.
        if dot_git.is_dir()
            && (!same_folder(&found.common_dir, &found.git_dir)
                || !matches!(redirect.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound))
        {
            return HostGitResult::refusal(
                format!(
                    "This repository takes its files from another folder ({}), so LUCID does not run git on it. Remove that file or use your own git tool.",
                    redirect.display()
                ),
                None,
            );
        }
        let config = found.common_dir.join("config");
        let tree_config = found.git_dir.join("config.worktree");
        let configs = if tree_config.exists() {
            vec![config, tree_config]
        } else {
            vec![config]
        };
        let mut files = configs.clone();
        let borrowed = alternates_list(&found.common_dir.join("objects"));
        if borrowed.exists() {
            files.push(borrowed);
        }
        // Held until git has ended.
        let held = match pins(&found, &files, o) {
            Ok(held) => held,
            Err(path) => {
                return HostGitResult::refusal(
                    format!(
                        "LUCID could not hold {} while git runs (another program has it open or it is gone), so it did not run git. Try again.",
                        path.display()
                    ),
                    None,
                );
            }
        };
        // With the config held, it may not turn on a second file, since there is none to hold.
        let fixed =
            !held.is_empty() && configs.len() == 1 && !o.writes_config && o.hooks == Hooks::Off;
        let second = fixed.then_some("extensions.worktreeconfig");
        let base = self.base_env(names, &[]);
        for config in &configs {
            if let Some(refusal) = self.config_refusal(config, &base, o, second) {
                return refusal;
            }
        }
        let own = [found.top.as_path(), repository_folder(&found.common_dir)];
        if let Some(list) = borrows_outside(&found.common_dir.join("objects"), &own) {
            return borrowing(&list);
        }
        let hooks = match o.hooks {
            Hooks::Repository => found.common_dir.join("hooks"),
            Hooks::Off => match empty_hooks_dir(self.data_root.as_deref()) {
                Ok(hooks) => hooks,
                Err(e) => return HostGitResult::stopped(e.to_string()),
            },
        };
        let mut command = self.command(&base);
        if o.lazy_fetch {
            command
                .env("GIT_NO_LAZY_FETCH", "0")
                .env_remove("SSH_ASKPASS")
                .env("SSH_ASKPASS_REQUIRE", "never");
        }
        command
            .envs(o.env.iter().copied())
            .env("GIT_DIR", &found.git_dir)
            .env("GIT_COMMON_DIR", &found.common_dir)
            .env("GIT_WORK_TREE", &found.top);
        force(&mut command, &hooks);
        if o.lazy_fetch {
            command.args(["-c", "credential.interactive=false"]);
        }
        command.arg("-C").arg(dir).args(args);
        HostGitResult::ran(bounded(command, o.timeout, o.cap, o.stdin))
    }

    /// `git config --file <config> <args>`, or the refusal for a config that cannot be read.
    fn read_config(
        &self,
        config: &Path,
        env: &BTreeMap<String, String>,
        timeout: Duration,
        args: &[&str],
    ) -> Result<String, HostGitResult> {
        let mut command = self.command(env);
        // The answer is about this file alone, not a repository around the folder git starts in.
        command.env("GIT_DIR", NULL_DEVICE);
        command.args([
            OsStr::new("config"),
            OsStr::new("--file"),
            config.as_os_str(),
        ]);
        command.args(args);
        let ran = bounded(command, timeout, MAX_CHECKED, None);
        if ran.ok && !ran.capped {
            return Ok(text_of(ran.out));
        }
        let last = ran.err.rsplit('\n').next().filter(|l| !l.is_empty());
        Err(HostGitResult::refusal(
            format!(
                "LUCID could not read {} to check it, so it does not run git on this repository: {}",
                config.display(),
                last.unwrap_or("unknown error")
            ),
            None,
        ))
    }

    /// `None` when the config file holds only what host git may read; else the refusal. `also` is a
    /// key this call refuses beside [`host_refused_config_key`]'s.
    fn config_refusal(
        &self,
        config: &Path,
        env: &BTreeMap<String, String>,
        o: &HostGitOptions<'_>,
        also: Option<&str>,
    ) -> Option<HostGitResult> {
        let out = match self.read_config(config, env, o.timeout, &["--list", "--name-only", "-z"]) {
            Ok(out) => out,
            Err(refusal) => return Some(refusal),
        };
        let keys: Vec<&str> = out.split('\0').filter(|k| !k.is_empty()).collect();
        let refuse = |key: &str, why: &str| {
            let label = key_label(key).into_owned();
            HostGitResult::refusal(
                format!(
                    "This repository's config ({}) sets \"{label}\"{why}, so LUCID does not run git on it. Remove that setting or use your own git tool.",
                    config.display()
                ),
                Some(label),
            )
        };
        let bad = host_refused_config_key(&keys, o.hooks).or_else(|| {
            keys.iter()
                .copied()
                .find(|k| also.is_some_and(|a| k.eq_ignore_ascii_case(a)))
        });
        if let Some(bad) = bad {
            return Some(refuse(bad, ", which could make git run a program as you"));
        }
        // The one key whose value decides, read only where it is set.
        let key = "extensions.refstorage";
        if !keys.iter().any(|k| k.eq_ignore_ascii_case(key)) {
            return None;
        }
        match self.read_config(config, env, o.timeout, &["-z", "--get-all", key]) {
            Ok(values) => values
                .split_terminator('\0')
                .any(|v| refused_config_value(key, Some(v)))
                .then(|| refuse(key, " to a value LUCID does not read")),
            Err(refusal) => Some(refusal),
        }
    }

    /// Runs `git <args>` on `git_dir`, a bare repository LUCID made and only LUCID writes.
    pub fn own_git(&self, git_dir: &Path, args: &[&str], o: &OwnGitOptions<'_>) -> HostGitResult {
        let names = match self.names() {
            Ok(names) => names,
            Err(why) => return HostGitResult::refusal(why, None),
        };
        // Another repository's objects folder may borrow only from that repository.
        if let Some(objects) = o.objects {
            let folder = repository_folder(objects.parent().unwrap_or(objects));
            if let Some(list) = borrows_outside(objects, &[folder]) {
                return borrowing(&list);
            }
        }
        let hooks = match empty_hooks_dir(self.data_root.as_deref()) {
            Ok(hooks) => hooks,
            Err(e) => return HostGitResult::stopped(e.to_string()),
        };
        let keep: &[&str] = if o.network.is_some() {
            HOST_TOKENS
        } else {
            &[]
        };
        let mut env = self.base_env(names, keep);
        env.extend(o.env.iter().map(|&(k, v)| (k.to_owned(), v.to_owned())));
        if let Some(ssh) = o.network {
            self.network_env(&mut env, ssh, o.timeout);
        }
        let mut command = self.command(&env);
        command.env("GIT_DIR", git_dir);
        if let Some(objects) = o.objects {
            command.env("GIT_ALTERNATE_OBJECT_DIRECTORIES", alternates(objects));
        }
        force(&mut command, &hooks);
        if o.network.is_some() {
            command.args(["-c", "protocol.ssh.allow=always"]);
            command.args(["-c", "http.followRedirects=false"]);
            command.args(["-c", "credential.interactive=false"]);
        }
        command.args(args);
        HostGitResult::ran(bounded(command, o.timeout, HOST_GIT_CAP, o.stdin))
    }

    /// What a network call adds: the user's proxy and ssh variables, and nothing that asks.
    fn network_env(&self, env: &mut BTreeMap<String, String>, ssh: &str, timeout: Duration) {
        const PASSED: [&str; 5] = [
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
            "GIT_SSH_VARIANT",
        ];
        for (k, v) in &self.env {
            if PASSED.iter().any(|p| k.eq_ignore_ascii_case(p)) {
                env.insert(k.clone(), v.clone());
            }
        }
        if cfg!(windows) {
            env.retain(|k, _| !k.eq_ignore_ascii_case("SSH_ASKPASS"));
        } else {
            env.remove("SSH_ASKPASS");
        }
        let program = self
            .var("GIT_SSH")
            .filter(|p| !p.is_empty())
            .map(|p| format!("'{}'", p.replace('\'', "'\\''")));
        let command = [self.var("GIT_SSH_COMMAND"), Some(ssh), program.as_deref()]
            .into_iter()
            .flatten()
            .find(|c| !c.is_empty())
            .unwrap_or("ssh");
        let seconds = timeout.as_millis().div_ceil(1000) + 5;
        for (k, v) in [
            ("GIT_SSH_COMMAND", batch_ssh(command)),
            ("SSH_ASKPASS_REQUIRE", "never".into()),
            ("GCM_INTERACTIVE", "never".into()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_HTTP_LOW_SPEED_LIMIT", "1000".into()),
            ("GIT_HTTP_LOW_SPEED_TIME", seconds.to_string()),
        ] {
            env.insert(k.into(), v);
        }
    }
}

/// The variables git host logins are read from (gh, glab, tea, the AWS `CodeCommit` helper): kept
/// for a network call, where only git and the user's own login helper see them.
const HOST_TOKENS: &[&str] = &[
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
    "GITLAB_TOKEN",
    "GITLAB_ACCESS_TOKEN",
    "OAUTH_TOKEN",
    "GITEA_TOKEN",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
];

/// The broker's forced `-c` set with `hooks` as the hooks folder, plus `safe.directory=*` (a
/// repository on a share owned by another account is still the user's to read).
fn force(command: &mut Command, hooks: &Path) {
    command
        .args(["-c", "safe.directory=*"])
        .args(forced_config(&hooks.to_string_lossy(), None));
}

/// `GIT_ALTERNATE_OBJECT_DIRECTORIES` for one folder, quoted so a `:` or `;` in it does not end it.
fn alternates(objects: &Path) -> String {
    let separators = if cfg!(windows) { "/" } else { "\\\\" };
    let path = objects
        .to_string_lossy()
        .replace('\\', separators)
        .replace('"', "\\\"");
    format!("\"{path}\"")
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| key_of(&resolve(p, "").to_string_lossy());
    key(a) == key(b)
        || matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

const NULL_DEVICE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

/// Where an objects folder lists the folders it borrows objects from.
fn alternates_list(objects: &Path) -> PathBuf {
    objects.join("info").join("alternates")
}

/// The folder a common git dir belongs to: the one that holds it when it is a `.git`, else itself.
fn repository_folder(common_dir: &Path) -> &Path {
    match (common_dir.file_name(), common_dir.parent()) {
        (Some(name), Some(folder)) if key_of(&name.to_string_lossy()) == ".git" => folder,
        _ => common_dir,
    }
}

/// The refusal for a list of borrowed objects that leads out of its repository.
fn borrowing(list: &Path) -> HostGitResult {
    HostGitResult::refusal(
        format!(
            "This repository borrows objects from outside itself ({}), so LUCID does not run git on it. Use your own git tool.",
            list.display()
        ),
        None,
    )
}

/// Whether a path's text names another machine or a device (`\\server\share`, `//?/C:`).
fn names_a_share(path: &str) -> bool {
    let mut start = path.chars();
    matches!(start.next(), Some('\\' | '/')) && matches!(start.next(), Some('\\' | '/'))
}

/// The first list of borrowed objects, from the one in `objects` on, that names a folder outside
/// `inside`, one that cannot be resolved, or cannot be read. A borrowed folder's own list counts too.
fn borrows_outside(objects: &Path, inside: &[&Path]) -> Option<PathBuf> {
    let roots: Vec<PathBuf> = inside
        .iter()
        .filter_map(|p| fs::canonicalize(p).ok())
        .collect();
    let most = u64::try_from(MAX_CHECKED).unwrap_or(u64::MAX);
    let mut folders = vec![objects.to_path_buf()];
    let mut seen = BTreeSet::new();
    while let Some(objects) = folders.pop() {
        let list = alternates_list(&objects);
        let text = match read_bytes(&list, most) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Some(list),
        };
        for line in text.split(|&b| b == b'\n') {
            // git takes a line as it is, blanks included; one that starts with `"` it unquotes.
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            // On Windows, resolving a share's name would already connect to it.
            let Some(path) = std::str::from_utf8(line)
                .ok()
                .filter(|p| !(p.starts_with('"') || cfg!(windows) && names_a_share(p)))
            else {
                return Some(list);
            };
            // Both readings of a `..` must stay inside.
            let inside = |p: PathBuf| {
                fs::canonicalize(p)
                    .ok()
                    .filter(|real| roots.iter().any(|root| real.starts_with(root)))
            };
            let (Some(real), Some(_)) =
                (inside(objects.join(path)), inside(resolve(&objects, path)))
            else {
                return Some(list);
            };
            if seen.insert(real.clone()) {
                folders.push(real);
            }
        }
    }
    None
}

/// `HOST_ALLOW`, lowercased (keys are ASCII-lowered before the match). `ANY` is JS `.`.
static HOST_ALLOW: LazyLock<RegexSet> = LazyLock::new(|| {
    const ANY: &str = r"[^\n\r\x{2028}\x{2029}]";
    RegexSet::new([
        // Forced on every call (fsmonitor off, no submodule recursion, no auto setup, no detached gc).
        r"^core\.fsmonitor$".to_string(),
        r"^submodule\.recurse$".to_string(),
        r"^diff\.ignoresubmodules$".to_string(),
        r"^fetch\.recursesubmodules$".to_string(),
        r"^push\.recursesubmodules$".to_string(),
        r"^branch\.autosetupmerge$".to_string(),
        r"^gc\.autodetach$".to_string(),
        r"^maintenance\.autodetach$".to_string(),
        // Inert keys tools write: VS Code's merge base, the GitHub PR extension's link, gh's remote.
        format!(r"^branch\.{ANY}+\.(vscode-merge-base|github-pr-owner-number)$"),
        format!(r"^remote\.{ANY}+\.gh-resolved$"),
        // An initialized submodule's registration. Recursion is forced off, and `update` (which may
        // name a command) is not listed.
        format!(r"^submodule\.{ANY}+\.(url|active|branch|shallow)$"),
        r"^submodule\.active$".to_string(),
        r"^core\.editor$".to_string(), // unused: the environment sets GIT_EDITOR
        r"^core\.worktree$".to_string(), // pinned: GIT_WORK_TREE, on the folder whose own .git this is
        r"^extensions\.worktreeconfig$".to_string(), // checked: config.worktree has the same rules
        r"^blame\.ignorerevsfile$".to_string(), // lists: commit ids, file patterns
        r"^core\.excludesfile$".to_string(),
        r"^core\.compression$".to_string(), // numbers
        r"^pack\.threads$".to_string(),
        r"^merge\.renamelimit$".to_string(),
        r"^http\.postbuffer$".to_string(),
        r"^push\.gpgsign$".to_string(), // switches
        r"^difftool\.prompt$".to_string(),
        format!(r"^gitflow\.{ANY}"), // foreign: git-flow, git-lfs and gh read them
        format!(r"^remote\.{ANY}+\.lfsurl$"),
        format!(r"^branch\.{ANY}+\.gh-merge-base$"),
    ])
    .expect("HOST_ALLOW compiles")
});

/// The first repository config key host git must not read, or `None`.
///
/// Allowed are the broker's keys ([`refused_config_key`]), the keys the forced `-c` set or the
/// environment override on every call, and keys git never reads to run anything. With
/// [`Hooks::Off`] `core.hooksPath` is allowed too, since the forced one overrides it; with
/// [`Hooks::Repository`] the repository asked for hooks somewhere LUCID would not run them from.
pub fn host_refused_config_key<'a>(keys: &[&'a str], hooks: Hooks) -> Option<&'a str> {
    keys.iter().copied().find(|k| {
        refused_config_key(&[k]).is_some()
            && !HOST_ALLOW.is_match(&k.to_ascii_lowercase())
            && (hooks == Hooks::Repository || !k.eq_ignore_ascii_case("core.hookspath"))
    })
}

/// `env` minus LUCID's and its agent runtime's prefixes, the switches of the engine's own process,
/// anything shaped like a credential and every name in `provider_names` (any case). `keep` names
/// variables the caller set on purpose and that survive.
pub fn scrub_child_env<N: AsRef<str>>(
    env: &BTreeMap<String, String>,
    provider_names: &[N],
    keep: &[&str],
) -> BTreeMap<String, String> {
    const PREFIXES: [&str; 4] = ["lucid_", "omp_", "pi_", "asksage_"];
    const EXACT: [&str; 2] = ["electron_run_as_node", "electron_no_attach_console"];
    // An API key and any token, secret, password or access key, listed provider or not.
    const KEY_SHAPES: [&str; 7] = [
        "_api_key",
        "_token",
        "_secret",
        "_secret_key",
        "_password",
        "_access_key",
        "_access_key_id",
    ];
    let lower = |n: &str| n.to_lowercase();
    let drop: BTreeSet<String> = provider_names.iter().map(|n| lower(n.as_ref())).collect();
    let kept: BTreeSet<String> = keep.iter().map(|n| lower(n)).collect();
    env.iter()
        .filter(|(k, _)| {
            let ascii = k.to_ascii_lowercase();
            let name = lower(k);
            kept.contains(&name)
                || !(PREFIXES.iter().any(|p| ascii.starts_with(p))
                    || EXACT.contains(&name.as_str())
                    || KEY_SHAPES.iter().any(|s| ascii.ends_with(s))
                    || drop.contains(&name))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// An ssh command that is told not to ask. The options of `ssh` and `PuTTY`'s plink stand right
/// after the program, so they count before any later one; another command gets ssh's at its end. git
/// itself tells `TortoisePlink` not to ask.
pub fn batch_ssh(command: &str) -> String {
    const ASK_NOTHING: &str = "-o BatchMode=yes -o ConnectTimeout=15";
    let first = first_word(command);
    let after = |options: &str| {
        format!(
            "{first} {options}{}",
            command.get(first.len()..).unwrap_or("")
        )
    };
    let bare: String = first
        .chars()
        .filter(|&c| !is_js_ws(c) && c != '"' && c != '\'')
        .collect();
    let mut name = bare.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    if let Some(stem) = name.strip_suffix(".exe").map(str::len) {
        name.truncate(stem);
    }
    match name.as_str() {
        "ssh" => after(ASK_NOTHING),
        "plink" => after("-batch"),
        "tortoiseplink" => command.to_owned(),
        _ => format!("{command} {ASK_NOTHING}"),
    }
}

/// The program of a command line, with the blanks before it: a quoted string, else a run of
/// non-blanks. "" for a line of blanks.
fn first_word(command: &str) -> &str {
    let rest = command.trim_start_matches(is_js_ws);
    if rest.is_empty() {
        return "";
    }
    let quoted = ['"', '\'']
        .into_iter()
        .find_map(|q| rest.strip_prefix(q)?.find(q).map(|close| close + 2));
    let end = quoted.unwrap_or_else(|| rest.find(is_js_ws).unwrap_or(rest.len()));
    command
        .get(..command.len() - rest.len() + end)
        .unwrap_or(command)
}

/// A hooks folder with no hook in it: the null device on Linux and macOS, and on Windows a folder in
/// the engine's data folder `data_root` (the temporary folder for an engine that has none), checked
/// to be empty at every call.
///
/// # Errors
///
/// The folder cannot be made or listed (Windows).
pub fn empty_hooks_dir(data_root: Option<&Path>) -> io::Result<PathBuf> {
    if cfg!(windows) {
        made_hooks_dir(data_root)
    } else {
        Ok(PathBuf::from("/dev/null"))
    }
}

fn is_empty_dir(dir: &Path) -> io::Result<bool> {
    Ok(fs::read_dir(dir)?.next().is_none())
}

fn made_hooks_dir(data_root: Option<&Path>) -> io::Result<PathBuf> {
    static MADE: Mutex<Option<PathBuf>> = Mutex::new(None);
    // Every value left behind by a panic is checked again below.
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(dir) = made.as_ref()
        && is_empty_dir(dir).is_ok_and(|empty| empty)
    {
        return Ok(dir.clone());
    }
    if let Some(root) = data_root {
        let dir = root.join("git-no-hooks");
        fs::create_dir_all(&dir)?;
        if is_empty_dir(&dir)? {
            return Ok(made.insert(dir).clone());
        }
    }
    let parent = data_root.map_or_else(std::env::temp_dir, Path::to_path_buf);
    let id = RandomState::new().build_hasher().finish();
    let dir = parent.join(format!("git-no-hooks-{id:016x}"));
    // ponytail: the folder stays after the engine ends; it is empty.
    fs::create_dir(&dir)?;
    Ok(made.insert(dir).clone())
}

/// What [`hold`] holds.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the three ways a path is opened")]
pub enum Hold {
    /// A folder: git can still create entries in it.
    Dir,
    /// A file that is there.
    File,
    /// A file that is not there yet: it is created.
    NewFile,
}

/// Opens `path` so nobody else can write, rename or delete it until the handle is dropped (a folder
/// also shares write). A link is held itself, never what it leads to. `None` when it cannot be held.
#[cfg(windows)]
pub fn hold(path: &Path, what: Hold) -> Option<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_LIST_DIRECTORY: u32 = 0x1;
    const SHARE_READ: u32 = 0x1;
    const SHARE_WRITE: u32 = 0x2;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let (access, share, flags) = match what {
        Hold::Dir => (
            FILE_LIST_DIRECTORY,
            SHARE_READ | SHARE_WRITE,
            BACKUP_SEMANTICS | OPEN_REPARSE_POINT,
        ),
        Hold::File | Hold::NewFile => (GENERIC_READ, SHARE_READ, OPEN_REPARSE_POINT),
    };
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    if what == Hold::NewFile {
        options.write(true).create_new(true);
    }
    options
        .access_mode(access)
        .share_mode(share)
        .custom_flags(flags)
        .open(path)
        .ok()
}

/// Holds the repository's folders and `files`, what git is about to read, and returns the handles, or
/// the path that could not be held. Only Windows can hold a file; elsewhere there are none.
#[cfg_attr(
    not(windows),
    expect(clippy::unnecessary_wraps, reason = "holding fails only on Windows")
)]
fn pins<'a>(
    found: &'a HostRepoPaths,
    files: &'a [PathBuf],
    o: &HostGitOptions<'_>,
) -> Result<Vec<File>, &'a Path> {
    #[cfg(windows)]
    {
        let mut pins = vec![(found.common_dir.as_path(), Hold::Dir)];
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        if lower(&found.git_dir) != lower(&found.common_dir) {
            pins.push((&found.git_dir, Hold::Dir));
        }
        // A call that runs the repository's hooks runs code that can do anything a config could, so
        // a config hold would only block a hook's own `git config`. The config is still checked.
        if !o.writes_config && o.hooks == Hooks::Off {
            pins.extend(files.iter().map(|f| (f.as_path(), Hold::File)));
        }
        pins.into_iter()
            .map(|(path, what)| hold(path, what).ok_or(path))
            .collect()
    }
    #[cfg(not(windows))]
    {
        let _ = (found, files, o);
        Ok(Vec::new())
    }
}

/// What one git process left.
struct Ran {
    ok: bool,
    code: i32,
    out: Vec<u8>,
    err: String,
    capped: bool,
}

#[derive(Clone, Copy)]
enum Stream {
    Out,
    Err,
}

type Chunks = Receiver<(Stream, io::Result<Vec<u8>>)>;

/// Runs `command` (git) to its end with stdout kept up to `cap` bytes and the time bounded.
fn bounded(command: Command, timeout: Duration, cap: usize, stdin: Option<&str>) -> Ran {
    try_bounded(command, timeout, cap, stdin).unwrap_or_else(|e| Ran {
        ok: false,
        code: -1,
        out: Vec::new(),
        err: e.to_string(),
        capped: false,
    })
}

fn try_bounded(
    mut command: Command,
    timeout: Duration,
    cap: usize,
    stdin: Option<&str>,
) -> io::Result<Ran> {
    // A bare or relative name could start a program from the folder git runs in.
    if !Path::new(command.get_program()).is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "git was not given by its absolute path",
        ));
    }
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or(io::ErrorKind::InvalidInput)?;
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Its own process group, so `end_all` reaches a transport helper too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // CREATE_NO_WINDOW.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let mut child = lucid_base::open_files::give_back(&mut command).spawn()?;
    let result = watch(&mut child, deadline, cap, stdin);
    if result.is_err() {
        // Fails only when the child is already gone.
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

/// Reads both pipes side by side, so a chatty stderr cannot stall git, and waits for the exit.
fn watch(child: &mut Child, deadline: Instant, cap: usize, stdin: Option<&str>) -> io::Result<Ran> {
    if let (Some(mut pipe), Some(text)) = (child.stdin.take(), stdin) {
        let text = text.to_owned();
        // A thread, so a git that never reads cannot block the deadline.
        std::thread::Builder::new().spawn(move || {
            // Git closing stdin early is its business: the exit code tells.
            let _ = pipe.write_all(text.as_bytes());
        })?;
    }
    // Bounded, so a fast writer waits for this loop instead of filling memory.
    let (tx, rx) = mpsc::sync_channel(16);
    pump(child.stdout.take(), Stream::Out, tx.clone())?;
    pump(child.stderr.take(), Stream::Err, tx)?;

    let (mut out, mut err) = (Vec::new(), Vec::new());
    let (mut capped, mut late) = (false, false);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let read = if left.is_zero() {
            Err(RecvTimeoutError::Timeout)
        } else {
            rx.recv_timeout(left)
        };
        match read {
            Ok((stream, chunk)) => {
                let chunk = chunk?;
                let (buffer, max) = match stream {
                    Stream::Out => (&mut out, cap),
                    Stream::Err => (&mut err, HOST_GIT_CAP),
                };
                let room = max - buffer.len();
                if let Some(kept) = chunk.get(..room).filter(|_| chunk.len() > room) {
                    buffer.extend_from_slice(kept);
                    capped = matches!(stream, Stream::Out);
                    end_all(child, &rx)?;
                    break;
                }
                buffer.extend_from_slice(&chunk);
            }
            Err(RecvTimeoutError::Timeout) => {
                // Nothing waits for a pipe a process git started still holds.
                late = child.try_wait()?.is_none();
                end_all(child, &rx)?;
                break;
            }
            Err(RecvTimeoutError::Disconnected) => {
                while child.try_wait()?.is_none() {
                    if Instant::now() >= deadline {
                        late = true;
                        end_all(child, &rx)?;
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                break;
            }
        }
    }
    let status = child.wait()?;
    #[cfg(unix)]
    let code = status.code().unwrap_or_else(|| {
        128 + std::os::unix::process::ExitStatusExt::signal(&status).unwrap_or(0)
    });
    #[cfg(not(unix))]
    let code = status.code().unwrap_or(128);
    Ok(Ran {
        ok: !late && (capped || code == 0),
        code,
        out,
        err: if late {
            LATE.to_owned()
        } else {
            js_trim(&String::from_utf8_lossy(&err)).to_owned()
        },
        capped,
    })
}

/// Reads a pipe on its own thread, so the caller can stop waiting for it. The thread ends at end of
/// file, at a read error, or at the first chunk after the caller has gone.
// ponytail: a thread blocked on a silent pipe that a grandchild holds ends only when it closes;
// std has no portable read timeout on a pipe.
fn pump(
    pipe: Option<impl Read + Send + 'static>,
    stream: Stream,
    tx: SyncSender<(Stream, io::Result<Vec<u8>>)>,
) -> io::Result<()> {
    let Some(mut pipe) = pipe else { return Ok(()) };
    std::thread::Builder::new().spawn(move || {
        let mut chunk = [0; 8192];
        loop {
            let read = match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => Ok(chunk.get(..n).unwrap_or_default().to_vec()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => Err(e),
            };
            let failed = read.is_err();
            if tx.send((stream, read)).is_err() || failed {
                break;
            }
        }
    })?;
    Ok(())
}

/// The time git gets to end itself before it is killed.
const END_GRACE: Duration = Duration::from_secs(1);

/// Ends a running git with its process group. SIGTERM first lets git remove its lock files.
#[cfg(unix)]
fn end_all(child: &mut Child, chunks: &Chunks) -> io::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    let Some(leader) = i32::try_from(child.id()).ok().filter(|&p| p > 1) else {
        return child.kill();
    };
    // SAFETY: kill takes no pointers; a negative pid names the group this child leads.
    unsafe { libc::kill(-leader, libc::SIGTERM) };
    let until = Instant::now() + END_GRACE;
    // The pipes close when every process of the group has ended.
    while chunks
        .recv_timeout(until.saturating_duration_since(Instant::now()))
        .is_ok()
        && Instant::now() < until
    {}
    while child.try_wait()?.is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(2));
    }
    // SAFETY: as above. A group keeps its number while it has a member, and ESRCH is fine.
    unsafe { libc::kill(-leader, libc::SIGKILL) };
    Ok(())
}

/// Ends a running git with its process tree.
#[cfg(windows)]
fn end_all(child: &mut Child, _chunks: &Chunks) -> io::Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    let root: std::collections::HashMap<String, String> = std::env::var("SystemRoot")
        .ok()
        .map(|root| ("SystemRoot".to_owned(), root))
        .into_iter()
        .collect();
    let mut taskkill = Command::new(lucid_base::exe_path::system32_exe("taskkill.exe", &root));
    taskkill
        .args(["/PID", &child.id().to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    std::os::windows::process::CommandExt::creation_flags(&mut taskkill, 0x0800_0000);
    // When it cannot start, git alone is killed below.
    let _ = taskkill.status();
    let until = Instant::now() + END_GRACE;
    while child.try_wait()?.is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(2));
    }
    child.kill()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_host_git_a_made_hooks_folder_is_in_the_data_folder_and_stays_empty() {
        let root = std::env::temp_dir().join(format!("lw-hooks-{}", std::process::id()));
        fs::create_dir_all(&root).expect("temp root");
        let first = made_hooks_dir(Some(&root)).expect("made");
        assert_eq!(first, root.join("git-no-hooks"));
        assert_eq!(made_hooks_dir(Some(&root)).expect("again"), first);
        fs::write(first.join("pre-commit"), "").expect("a planted hook");
        let second = made_hooks_dir(Some(&root)).expect("another");
        assert_ne!(second, first);
        assert!(second.starts_with(&root) && is_empty_dir(&second).expect("listed"));
        fs::remove_dir_all(&root).expect("removed");
    }

    #[test]
    fn char_host_git_a_share_or_device_path_is_known_by_its_text() {
        for path in [
            r"\\server\share\objects",
            "//server/share",
            r"\\?\C:\x",
            r"/\host\x",
        ] {
            assert!(names_a_share(path), "{path}");
        }
        for path in ["../objects", r"C:\repo\objects", "/repo/objects", "", r"\"] {
            assert!(!names_a_share(path), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn char_host_git_a_held_file_cannot_be_written_or_renamed() {
        let file = std::env::temp_dir().join(format!("lw-held-{}", std::process::id()));
        fs::write(&file, "a").expect("made");
        let held = hold(&file, Hold::File).expect("held");
        assert!(fs::write(&file, "b").is_err());
        assert!(fs::rename(&file, file.with_extension("moved")).is_err());
        assert_eq!(fs::read(&file).expect("read"), b"a");
        drop(held);
        fs::write(&file, "b").expect("written after the hold");
        assert!(hold(&file, Hold::NewFile).is_none());
        fs::remove_file(&file).expect("removed");
    }
}
