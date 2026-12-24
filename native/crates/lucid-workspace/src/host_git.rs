// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! LUCID's own git on a repository an agent can write (port of `desktop/host_git.ts` and
//! `desktop/child_env.ts`, ADR-0851).
//!
//! `run` finds the repository with a forced configuration, pins what was found in `GIT_DIR`,
//! `GIT_COMMON_DIR` and `GIT_WORK_TREE`, refuses a repository whose own settings name anything git
//! could start, and runs with hooks and the file-system monitor off, no transport but `https`, no
//! lazy download, and an environment without LUCID's tokens and provider keys. `own` is the same for
//! a repository LUCID made, whose settings LUCID wrote. The calls block.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use lucid_base::child::run_piped;
use regex::RegexSet;

use crate::git_broker::{BrokerEnvOpts, broker_env, forced_config, key_label, refused_config_key};
use crate::js::js_trim;
use crate::repo_fs::{git_dir_of, key_of};

/// How long one call may run.
const TIMEOUT: Duration = Duration::from_secs(60);
/// The most bytes of one stream.
const OUT_CAP: u64 = 64 * 1024 * 1024;
/// What a call that ran out of time says.
const LATE: &str = "git gave no answer in time";
/// ssh options that keep it from asking anything.
const ASK_NOTHING: &str = "-o BatchMode=yes -o ConnectTimeout=15";

/// Keys host git may read beyond the broker's allowlist: each is overridden by the forced settings
/// or never read by git to start anything.
static HOST_ALLOW: LazyLock<RegexSet> = LazyLock::new(|| {
    const ANY: &str = r"[^\n\r\x{2028}\x{2029}]";
    RegexSet::new([
        r"^core\.fsmonitor$".to_owned(),
        r"^submodule\.recurse$".to_owned(),
        r"^diff\.ignoresubmodules$".to_owned(),
        r"^fetch\.recursesubmodules$".to_owned(),
        r"^push\.recursesubmodules$".to_owned(),
        r"^branch\.autosetupmerge$".to_owned(),
        r"^gc\.autodetach$".to_owned(),
        r"^maintenance\.autodetach$".to_owned(),
        format!(r"^branch\.{ANY}+\.(vscode-merge-base|github-pr-owner-number)$"),
        format!(r"^remote\.{ANY}+\.gh-resolved$"),
        format!(r"^submodule\.{ANY}+\.(url|active|branch|shallow)$"),
        r"^submodule\.active$".to_owned(),
        r"^core\.editor$".to_owned(),
        r"^core\.worktree$".to_owned(),
        r"^extensions\.worktreeconfig$".to_owned(),
        r"^blame\.ignorerevsfile$".to_owned(),
        r"^core\.excludesfile$".to_owned(),
        r"^core\.compression$".to_owned(),
        r"^pack\.threads$".to_owned(),
        r"^merge\.renamelimit$".to_owned(),
        r"^http\.postbuffer$".to_owned(),
        r"^push\.gpgsign$".to_owned(),
        r"^difftool\.prompt$".to_owned(),
        format!(r"^gitflow\.{ANY}"),
        format!(r"^remote\.{ANY}+\.lfsurl$"),
        format!(r"^branch\.{ANY}+\.gh-merge-base$"),
    ])
    .expect("HOST_ALLOW compiles")
});

/// The first repository config key host git must not read, or `None`. `core.hooksPath` passes only
/// when no repository hook runs, since the forced empty hooks folder overrides it.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a flag of the source function"
)]
pub fn host_refused_config_key<'a>(keys: &[&'a str], repo_hooks: bool) -> Option<&'a str> {
    keys.iter().copied().find(|k| {
        let lower = k.to_ascii_lowercase();
        refused_config_key(&[k]).is_some()
            && !HOST_ALLOW.is_match(&lower)
            && (repo_hooks || lower != "core.hookspath")
    })
}

/// An ssh command that is told not to ask. The options of `ssh` and `plink` stand right after the
/// program, so they count before any later one; another command gets ssh's at its end.
pub fn batch_ssh(command: &str) -> String {
    let rest = command.trim_start_matches(crate::js::is_js_ws);
    let lead = command.len() - rest.len();
    let quoted = |q: char| {
        rest.strip_prefix(q)
            .and_then(|tail| tail.find(q))
            .map(|end| end + 2)
    };
    let word = quoted('"')
        .or_else(|| quoted('\''))
        .unwrap_or_else(|| rest.find(crate::js::is_js_ws).unwrap_or(rest.len()));
    let end = if word == 0 { 0 } else { lead + word };
    let (first, tail) = command.split_at(end);
    let name: String = first
        .chars()
        .filter(|&c| c != '"' && c != '\'' && !crate::js::is_js_ws(c))
        .collect();
    let name = name.rsplit(['\\', '/']).next().unwrap_or_default();
    let name = name.to_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "ssh" => format!("{first} {ASK_NOTHING}{tail}"),
        "plink" => format!("{first} -batch{tail}"),
        "tortoiseplink" => command.to_owned(),
        _ => format!("{command} {ASK_NOTHING}"),
    }
}

/// Whether a variable is shaped like a credential or belongs to LUCID or its agent runtime.
fn is_private_name(lower: &str) -> bool {
    const PREFIXES: [&str; 4] = ["lucid_", "omp_", "pi_", "asksage_"];
    const SHAPES: [&str; 7] = [
        "_api_key",
        "_token",
        "_secret",
        "_secret_key",
        "_password",
        "_access_key",
        "_access_key_id",
    ];
    PREFIXES.iter().any(|p| lower.starts_with(p))
        || SHAPES.iter().any(|s| lower.ends_with(s))
        || matches!(lower, "electron_run_as_node" | "electron_no_attach_console")
}

/// `src` without LUCID's variables, anything shaped like a credential and every name in
/// `provider_names` (any case). `keep` names variables that survive.
pub fn scrub_child_env(
    src: &BTreeMap<String, String>,
    provider_names: &[String],
    keep: &[&str],
) -> BTreeMap<String, String> {
    let provider: Vec<String> = provider_names.iter().map(|n| n.to_lowercase()).collect();
    src.iter()
        .filter(|(name, _)| {
            let lower = name.to_lowercase();
            keep.iter().any(|k| k.eq_ignore_ascii_case(name))
                || !(is_private_name(&lower) || provider.contains(&lower))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The variables git host logins are read from: kept for a network call, where only git and the
/// user's own login helper see them.
const HOST_TOKENS: [&str; 11] = [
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

fn base_env(
    env: &BTreeMap<String, String>,
    provider_names: &[String],
    keep: &[&str],
) -> BTreeMap<String, String> {
    let scrubbed = scrub_child_env(env, provider_names, keep);
    let mut out = broker_env(&scrubbed, BrokerEnvOpts::default());
    out.insert("GIT_NO_LAZY_FETCH".to_owned(), "1".to_owned());
    out
}

/// The forced `-c` set with `hooks_dir` as the hooks folder, plus `safe.directory=*`.
fn forced(hooks_dir: &str) -> Vec<String> {
    let mut args = vec!["-c".to_owned(), "safe.directory=*".to_owned()];
    args.extend(forced_config(hooks_dir, None));
    args
}

/// A hooks folder with no hook in it: the null device on Linux and macOS, and on Windows a folder in
/// `data_root` (else in the temporary folder), checked to be empty at every call.
///
/// # Errors
///
/// No empty folder can be made.
pub fn empty_hooks_dir(data_root: Option<&Path>) -> io::Result<String> {
    if !cfg!(windows) {
        return Ok("/dev/null".to_owned());
    }
    let is_empty = |dir: &Path| {
        std::fs::create_dir_all(dir).is_ok()
            && std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
    };
    let root = data_root.map_or_else(std::env::temp_dir, Path::to_path_buf);
    let mut dir = root.join("git-no-hooks");
    let mut tried = 0_u32;
    while !is_empty(&dir) {
        tried += 1;
        if tried > 100 {
            return Err(io::Error::other("no empty folder for git's hooks"));
        }
        dir = root.join(format!("git-no-hooks-{}-{tried}", std::process::id()));
    }
    dir.into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("the hooks folder's path is not text"))
}

/// What a call gave.
#[derive(Clone, Default, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct GitRun {
    /// Exit 0, or output cut at the cap.
    pub ok: bool,
    /// Exit code.
    pub code: i32,
    /// Stdout.
    pub out: String,
    /// Stderr, trimmed.
    pub err: String,
    /// Stdout passed the cap, so `out` is not the answer.
    pub capped: bool,
    /// Why LUCID did not run git on this repository. When set, `err` says the same.
    pub refused: Option<String>,
    /// The config key a refusal is about, when it is about one.
    pub refused_key: Option<String>,
}

/// Prints no output: it can hold an address with a login in it.
impl fmt::Debug for GitRun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitRun")
            .field("ok", &self.ok)
            .field("code", &self.code)
            .field("refused_key", &self.refused_key)
            .finish_non_exhaustive()
    }
}

impl GitRun {
    fn failed(code: i32, err: String) -> GitRun {
        GitRun {
            code,
            err,
            ..GitRun::default()
        }
    }

    fn refuse(why: String, key: Option<String>) -> GitRun {
        GitRun {
            code: 128,
            err: why.clone(),
            refused: Some(why),
            refused_key: key,
            ..GitRun::default()
        }
    }
}

/// How [`HostGit::run`] runs.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "options with a default")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the options of the source function"
)]
pub struct HostOptions<'a> {
    /// Instead of 60 seconds.
    pub timeout: Option<Duration>,
    /// Run hooks from the repository's own hooks folder instead of none.
    pub repo_hooks: bool,
    /// The call rewrites the repository config, so the config is not held open.
    pub writes_config: bool,
    /// The folder must be the top folder of the repository.
    pub top: bool,
    /// Let git download an object the repository lacks from its remote.
    pub lazy_fetch: bool,
    /// Written to git's stdin.
    pub stdin: Option<&'a str>,
    /// Extra environment, kept as given.
    pub env: &'a [(&'a str, &'a str)],
}

/// How [`HostGit::own`] runs.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::exhaustive_structs, reason = "options with a default")]
pub struct OwnOptions<'a> {
    /// Instead of 60 seconds.
    pub timeout: Option<Duration>,
    /// Written to git's stdin.
    pub stdin: Option<&'a str>,
    /// Another repository's `objects` folder, read for the objects this one does not have.
    pub objects: Option<&'a str>,
    /// A network call: ssh is allowed beside https, with this command of the user's ("" for none).
    /// ssh and login helpers are told not to ask, no redirect is followed, and no global or system
    /// config is read.
    pub network: Option<&'a str>,
    /// Extra environment, kept as given.
    pub env: &'a [(&'a str, &'a str)],
    /// No file git writes may pass this size (unix).
    pub max_file: Option<u64>,
}

/// The repository that holds a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "mirrors the TS record")]
pub struct RepoPaths {
    /// The git dir.
    pub git_dir: PathBuf,
    /// The common git dir.
    pub common_dir: PathBuf,
    /// The work tree.
    pub top: PathBuf,
}

/// What every host git call shares. `Debug` prints no environment.
#[derive(Clone)]
#[expect(clippy::exhaustive_structs, reason = "the engine fills it in")]
pub struct HostGit {
    /// The git executable, as a full path.
    pub git: PathBuf,
    /// The engine's environment, read at each collection.
    pub env: BTreeMap<String, String>,
    /// The env names Settings > Providers configures and the saved keys, scrubbed from git's
    /// environment. `Err`: they cannot be read, so no git runs.
    pub provider_names: Result<Vec<String>, String>,
    /// See [`empty_hooks_dir`].
    pub hooks_dir: String,
}

impl fmt::Debug for HostGit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostGit")
            .field("git", &self.git)
            .finish_non_exhaustive()
    }
}

fn unreadable_names(why: &str) -> String {
    format!(
        "LUCID could not read the provider key names to keep them out of git's environment, so it did not run git: {why}"
    )
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|&a| a.to_owned()).collect()
}

/// The arguments and the environment of a call on LUCID's own repository at `git_dir`.
pub fn own_call(
    env: &BTreeMap<String, String>,
    provider_names: &[String],
    hooks_dir: &str,
    git_dir: &str,
    args: &[&str],
    o: &OwnOptions<'_>,
) -> (Vec<String>, BTreeMap<String, String>) {
    let keep: &[&str] = if o.network.is_some() {
        &HOST_TOKENS
    } else {
        &[]
    };
    let mut out = base_env(env, provider_names, keep);
    for &(k, v) in o.env {
        out.insert(k.to_owned(), v.to_owned());
    }
    out.insert("GIT_DIR".to_owned(), git_dir.to_owned());
    if let Some(objects) = o.objects.filter(|p| !p.is_empty()) {
        // Quoted, so a ":" or ";" in the path does not end it.
        let slash = if cfg!(windows) { "/" } else { "\\\\" };
        let quoted = objects.replace('\\', slash).replace('"', "\\\"");
        out.insert(
            "GIT_ALTERNATE_OBJECT_DIRECTORIES".to_owned(),
            format!("\"{quoted}\""),
        );
    }
    let mut full = forced(hooks_dir);
    if let Some(user_ssh) = o.network {
        full.extend(owned(&[
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "http.followRedirects=false",
            "-c",
            "credential.interactive=false",
        ]));
        for (k, v) in env {
            let lower = k.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "http_proxy" | "https_proxy" | "all_proxy" | "no_proxy" | "git_ssh_variant"
            ) {
                out.insert(k.clone(), v.clone());
            }
        }
        let set = |name: &str| env.get(name).filter(|v| !v.is_empty());
        let program = set("GIT_SSH").map_or_else(
            || "ssh".to_owned(),
            |p| format!("'{}'", p.replace('\'', "'\\''")),
        );
        let ssh = set("GIT_SSH_COMMAND")
            .map(String::as_str)
            .or_else(|| Some(user_ssh).filter(|s| !s.is_empty()))
            .unwrap_or(&program);
        let seconds = o.timeout.unwrap_or(TIMEOUT).as_millis().div_ceil(1000) + 5;
        out.remove("SSH_ASKPASS");
        for (k, v) in [
            ("GIT_SSH_COMMAND", batch_ssh(ssh)),
            ("SSH_ASKPASS_REQUIRE", "never".to_owned()),
            ("GCM_INTERACTIVE", "never".to_owned()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".to_owned()),
            ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
            ("GIT_HTTP_LOW_SPEED_LIMIT", "1000".to_owned()),
            ("GIT_HTTP_LOW_SPEED_TIME", seconds.to_string()),
        ] {
            out.insert(k.to_owned(), v);
        }
    }
    full.extend(owned(args));
    (full, out)
}

/// The arguments and the environment of a call in `dir`, the repository found there being `found`.
pub fn user_call(
    env: &BTreeMap<String, String>,
    provider_names: &[String],
    hooks_dir: &str,
    dir: &str,
    found: (&str, &str, &str),
    args: &[&str],
    o: &HostOptions<'_>,
) -> (Vec<String>, BTreeMap<String, String>) {
    let (git_dir, common_dir, top) = found;
    let mut out = base_env(env, provider_names, &[]);
    if o.lazy_fetch {
        out.insert("GIT_NO_LAZY_FETCH".to_owned(), "0".to_owned());
    }
    for &(k, v) in o.env {
        out.insert(k.to_owned(), v.to_owned());
    }
    for (k, v) in [
        ("GIT_DIR", git_dir),
        ("GIT_COMMON_DIR", common_dir),
        ("GIT_WORK_TREE", top),
    ] {
        out.insert(k.to_owned(), v.to_owned());
    }
    let hooks: Cow<'_, str> = if o.repo_hooks {
        Path::new(common_dir)
            .join("hooks")
            .to_string_lossy()
            .into_owned()
            .into()
    } else {
        hooks_dir.into()
    };
    let mut full = forced(&hooks);
    full.extend(owned(&["-C", dir]));
    full.extend(owned(args));
    (full, out)
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| key_of(&p.components().collect::<PathBuf>().to_string_lossy());
    key(a) == key(b)
        || matches!(
            (std::fs::canonicalize(a), std::fs::canonicalize(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// Holds a folder against being renamed, or a file against being written, while git reads it.
#[cfg(windows)]
#[expect(clippy::fn_params_excessive_bools, reason = "a folder or a file")]
fn hold(path: &Path, folder: bool) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ: u32 = 1;
    const SHARE_WRITE: u32 = 2;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(if folder {
            SHARE_READ | SHARE_WRITE
        } else {
            SHARE_READ
        })
        .custom_flags(if folder {
            BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        } else {
            OPEN_REPARSE_POINT
        })
        .open(path)
}

/// No file `command` writes may pass `max` bytes: a fetch writes one pack.
#[cfg(unix)]
fn limit_files(command: &mut Command, max: u64) {
    use std::os::unix::process::CommandExt;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid, writable rlimit for the length of the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit) } != 0 {
        return;
    }
    limit.rlim_cur = max.min(limit.rlim_max);
    let set = move || {
        // SAFETY: setrlimit is async-signal-safe and only reads `limit`, which the closure owns.
        if unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    };
    // SAFETY: between fork and exec the closure makes one async-signal-safe call, allocates nothing
    // and takes no lock.
    unsafe { command.pre_exec(set) };
}

impl HostGit {
    fn exec(
        &self,
        (argv, env): (Vec<String>, BTreeMap<String, String>),
        stdin: Option<&str>,
        timeout: Option<Duration>,
        cap: u64,
        max_file: Option<u64>,
    ) -> GitRun {
        let mut command = Command::new(&self.git);
        command
            .args(argv)
            .current_dir(std::env::temp_dir())
            .env_clear()
            .envs(env);
        #[cfg(unix)]
        if let Some(max) = max_file {
            limit_files(&mut command, max);
        }
        #[cfg(not(unix))]
        let _ = max_file;
        match run_piped(command, stdin, timeout.unwrap_or(TIMEOUT), cap) {
            Ok(done) => {
                let code = done.code.unwrap_or(-1);
                GitRun {
                    ok: code == 0,
                    code,
                    out: text_of(done.stdout),
                    err: js_trim(&text_of(done.stderr)).to_owned(),
                    ..GitRun::default()
                }
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => GitRun::failed(-1, LATE.to_owned()),
            Err(e) if e.kind() == io::ErrorKind::FileTooLarge => GitRun {
                ok: true,
                capped: true,
                ..GitRun::default()
            },
            Err(e) => GitRun::failed(-1, e.to_string()),
        }
    }

    /// Where the repository holding `dir` keeps its files, as git finds them with the forced
    /// config.
    ///
    /// # Errors
    ///
    /// git's own answer for a folder outside any repository, or why git did not run.
    pub fn repo_paths(&self, dir: &str, timeout: Option<Duration>) -> Result<RepoPaths, String> {
        let names = self
            .provider_names
            .as_deref()
            .map_err(|why| unreadable_names(why))?;
        let mut argv = forced(&self.hooks_dir);
        argv.extend(owned(&[
            "-C",
            dir,
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ]));
        let env = base_env(&self.env, names, &[]);
        let r = self.exec((argv, env), None, timeout, 64 * 1024, None);
        let mut lines = r.out.lines().map(js_trim).filter(|l| !l.is_empty());
        let found = (lines.next(), lines.next(), lines.next());
        match found {
            (Some(git_dir), Some(common), Some(top)) if r.code == 0 && !r.capped => Ok(RepoPaths {
                git_dir: git_dir.into(),
                common_dir: common.into(),
                top: top.into(),
            }),
            _ if r.err.is_empty() => Err("not a git repository".to_owned()),
            _ => Err(r.err),
        }
    }

    /// Why git does not run on the repository whose config file is `config`, or `None`. `fixed`:
    /// the config may not turn on a second file, since there is none that could be held.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a flag of the source function"
    )]
    fn config_refusal(
        &self,
        config: &str,
        names: &[String],
        repo_hooks: bool,
        timeout: Option<Duration>,
        fixed: bool,
    ) -> Option<GitRun> {
        let argv = owned(&["config", "--file", config, "--list", "--name-only", "-z"]);
        let env = base_env(&self.env, names, &[]);
        let r = self.exec((argv, env), None, timeout, 1024 * 1024, None);
        if !r.ok || r.capped {
            let why = r.err.lines().last().unwrap_or("unknown error");
            return Some(GitRun::refuse(
                format!(
                    "LUCID could not read {config} to check it, so it does not run git on this repository: {why}"
                ),
                None,
            ));
        }
        let keys: Vec<&str> = r.out.split('\0').filter(|k| !k.is_empty()).collect();
        let bad = host_refused_config_key(&keys, repo_hooks).or_else(|| {
            keys.iter()
                .copied()
                .find(|k| fixed && k.eq_ignore_ascii_case("extensions.worktreeconfig"))
        })?;
        let key = key_label(bad);
        Some(GitRun::refuse(
            format!(
                "This repository's config ({config}) sets \"{key}\", which could make git run a program as you, so LUCID does not run git on it. Remove that setting or use your own git tool."
            ),
            Some(key.into_owned()),
        ))
    }

    /// Runs `git -C dir <args>` as the user under the rules of this module.
    pub fn run(&self, dir: &str, args: &[&str], o: &HostOptions<'_>) -> GitRun {
        let names = match &self.provider_names {
            Ok(names) => names,
            Err(why) => return GitRun::refuse(unreadable_names(why), None),
        };
        let found = match self.repo_paths(dir, o.timeout) {
            Ok(found) => found,
            Err(err) => return GitRun::failed(128, err),
        };
        if o.top && !same_folder(&found.top, Path::new(dir)) {
            return GitRun::failed(128, "not a git repository".to_owned());
        }
        // core.worktree can name any folder as the work tree; only the one whose own `.git` leads
        // here is used.
        if !git_dir_of(&found.top).is_some_and(|own| same_folder(&own, &found.git_dir)) {
            return GitRun::refuse(
                format!(
                    "The git settings of this repository (core.worktree) name {} as its folder, which is not where the repository is, so LUCID does not run git on it.",
                    found.top.display()
                ),
                Some("core.worktree".to_owned()),
            );
        }
        let tree_config = found.git_dir.join("config.worktree");
        let mut configs = vec![found.common_dir.join("config")];
        if tree_config.exists() {
            configs.push(tree_config);
        }
        let text = |p: &Path| p.to_str().map(str::to_owned);
        let (Some(git_dir), Some(common), Some(top)) = (
            text(&found.git_dir),
            text(&found.common_dir),
            text(&found.top),
        ) else {
            let why = "The repository's path is not text, so LUCID does not run git on it.";
            return GitRun::refuse(why.to_owned(), None);
        };
        // The config that is checked is the config git reads: on Windows it is held for the call.
        #[cfg(windows)]
        let _held = {
            let mut pins = vec![(found.common_dir.clone(), true)];
            if key_of(&git_dir) != key_of(&common) {
                pins.push((found.git_dir, true));
            }
            // A call that runs the repository's hooks does not hold the config: a hook can do
            // whatever a config could.
            if !o.writes_config && !o.repo_hooks {
                pins.extend(configs.iter().map(|c| (c.clone(), false)));
            }
            let mut held = Vec::new();
            for (path, folder) in pins {
                let Ok(file) = hold(&path, folder) else {
                    let why = format!(
                        "LUCID could not hold {} while git runs (another program has it open or it is gone), so it did not run git. Try again.",
                        path.display()
                    );
                    return GitRun::refuse(why, None);
                };
                held.push(file);
            }
            held
        };
        let fixed = cfg!(windows) && configs.len() == 1 && !o.writes_config && !o.repo_hooks;
        for config in &configs {
            let Some(config) = text(config) else {
                let why = "The repository's path is not text, so LUCID does not run git on it.";
                return GitRun::refuse(why.to_owned(), None);
            };
            let refusal = self.config_refusal(&config, names, o.repo_hooks, o.timeout, fixed);
            if let Some(refusal) = refusal {
                return refusal;
            }
        }
        let found = (git_dir.as_str(), common.as_str(), top.as_str());
        let call = user_call(&self.env, names, &self.hooks_dir, dir, found, args, o);
        self.exec(call, o.stdin, o.timeout, OUT_CAP, None)
    }

    /// Runs `git <args>` on `git_dir`, a bare repository LUCID made and only LUCID writes.
    pub fn own(&self, git_dir: &str, args: &[&str], o: &OwnOptions<'_>) -> GitRun {
        match &self.provider_names {
            Ok(names) => {
                let call = own_call(&self.env, names, &self.hooks_dir, git_dir, args, o);
                self.exec(call, o.stdin, o.timeout, OUT_CAP, o.max_file)
            }
            Err(why) => GitRun::refuse(unreadable_names(why), None),
        }
    }
}
