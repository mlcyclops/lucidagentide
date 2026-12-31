// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a session in a Windows container is given besides its workspace (`appContainerRuntimeGrants` and what it reads,
//! in `harness/runs/sandbox_exec.ts`). A container reads nothing it was not given.

use std::cmp::Ordering;

use lucid_base::exe_path::{env_value, is_fully_qualified};

use super::win_paths::{basename, below, dirname, join, key};
use crate::repo::Env;
use crate::start_folder::is_absolute;

/// Folders and variables of a start in a Windows container (`grantRx`, `grantRw`, `tmpDir` and `env` of `SandboxCtx`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "built field by field by callers and tests"
)]
pub struct WindowsGrants {
    /// Folders to read and run programs from.
    pub rx: Vec<String>,
    /// Folders to read and write.
    pub rw: Vec<String>,
    /// The folder of temporary files: the user's own is not given.
    pub tmp_dir: Option<String>,
    /// Variables of the session, over what its container gives it.
    pub env: Vec<(String, String)>,
}

/// The `shellPath` the user pinned in omp's `config.yml` (`parseOmpShellPath`).
pub(super) fn omp_shell_path(yml: &str) -> Option<String> {
    let line = yml
        .split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .find_map(|l| l.strip_prefix("shellPath:").filter(|v| !v.is_empty()))?
        .trim_matches([' ', '\t']);
    let quoted = |q: char| {
        line.strip_prefix(q)
            .and_then(|rest| rest.strip_suffix(q))
            .map(str::to_owned)
    };
    let value = if let Some(inner) = quoted('"') {
        inner.replace("\\\\", "\\")
    } else if let Some(inner) = quoted('\'') {
        inner.replace("''", "'")
    } else {
        // A plain value may carry a comment after a space.
        let comment = line
            .match_indices('#')
            .find(|(i, _)| line[..*i].ends_with(char::is_whitespace));
        comment.map_or(line, |(i, _)| &line[..i]).to_owned()
    };
    let value = value.trim();
    (!value.is_empty() && !value.starts_with('#')).then(|| value.to_owned())
}

/// The folder a known shell is installed in, or `None` for anything a session must not be given (`shellGrantRoot`): the
/// session can write omp's settings, so the path there is a request.
pub(super) fn shell_root(shell: &str, home: &str) -> Option<String> {
    const SHELLS: [&str; 9] = [
        "bash.exe",
        "sh.exe",
        "zsh.exe",
        "fish.exe",
        "dash.exe",
        "pwsh.exe",
        "powershell.exe",
        "nu.exe",
        "cmd.exe",
    ];
    let name = basename(shell).to_lowercase();
    if !is_absolute("win32", shell) || !SHELLS.contains(&name.as_str()) {
        return None;
    }
    let mut root = dirname(shell);
    for part in ["bin", "usr"] {
        if basename(root).eq_ignore_ascii_case(part) {
            root = dirname(root);
        }
    }
    let at = key(root);
    // A drive (`c:`), the root of a share, no drive at all.
    let share = at
        .strip_prefix("\\\\")
        .is_some_and(|rest| rest.split('\\').count() <= 2);
    let drive = at.len() <= 2;
    (!drive && !share && at != key(home) && !below(home, root)).then(|| root.to_owned())
}

/// Where git is commonly installed, in the order to look (`gitRootCandidates`). A `*` ends the name of a version folder.
pub(super) fn git_candidates(env: &Env) -> Vec<String> {
    let full = |name: &str| {
        env_value(env, name)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let mut out = Vec::new();
    for dir in full("PATH").unwrap_or_default().split(';') {
        if !is_fully_qualified(dir, "win32") {
            continue;
        }
        let dir = join(&[dir]);
        if !["cmd", "bin"].contains(&basename(&dir).to_lowercase().as_str()) {
            continue;
        }
        let mut root = dirname(&dir);
        if basename(root).eq_ignore_ascii_case("mingw64") {
            root = dirname(root);
        }
        out.push(root.to_owned());
    }
    let below_user = |rest: &str| full("USERPROFILE").map(|u| join(&[&u, rest]));
    let local = full("LOCALAPPDATA").or_else(|| below_user(r"AppData\Local"));
    let scoop = full("SCOOP").or_else(|| below_user("scoop"));
    let choco = full("ChocolateyInstall")
        .or_else(|| full("ProgramData").map(|d| join(&[&d, "chocolatey"])));
    let places = [
        (full("ProgramW6432").or_else(|| full("ProgramFiles")), "Git"),
        (full("ProgramFiles(x86)"), "Git"),
        (local.clone(), r"Programs\Git"),
        (local.clone(), r"Programs\MinGit"),
        (scoop.clone(), r"apps\git\current"),
        (scoop, r"apps\mingit\current"),
        (choco.clone(), r"lib\git.portable\tools"),
        (choco, r"lib\mingit\tools"),
        (local.clone(), r"Microsoft\WinGet\Packages\Git.MinGit_*"),
        (local, r"GitHubDesktop\app-*\resources\app\git"),
    ];
    out.extend(
        places
            .into_iter()
            .filter_map(|(base, rest)| Some(join(&[&base?, rest]))),
    );
    out
}

/// Two names with the numbers in them compared as numbers, so `app-3.10` is newer than `app-3.9`.
fn by_number(a: &str, b: &str) -> Ordering {
    // Each number, with the text before it.
    let parts = |name: &str| {
        let mut out = vec![(String::new(), None::<u64>)];
        for c in name.to_lowercase().chars() {
            let digit = c.to_digit(10).map(u64::from);
            match (digit, out.last_mut()) {
                (Some(d), Some((_, n))) => {
                    *n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d));
                }
                (None, Some((text, None))) => text.push(c),
                _ => out.push((c.to_string(), digit)),
            }
        }
        out
    };
    parts(a).cmp(&parts(b))
}

/// The first folder of [`git_candidates`] that holds `cmd\git.exe` (`discoverGitRoot`). `exists` says whether a file is
/// there, `list` gives the names in a folder.
pub(super) fn git_root(
    env: &Env,
    exists: &dyn Fn(&str) -> bool,
    list: &dyn Fn(&str) -> Vec<String>,
) -> Option<String> {
    git_candidates(env).into_iter().find_map(|candidate| {
        let roots = match candidate.split_once('*') {
            None => vec![candidate],
            Some((before, after)) => {
                let (folder, prefix) = before.rsplit_once('\\').unwrap_or_default();
                let prefix = prefix.to_lowercase();
                let mut names = list(folder);
                names.retain(|n| n.to_lowercase().starts_with(&prefix));
                names.sort_by(|a, b| by_number(b, a));
                let whole = |n: &String| join(&[folder, &format!("{n}{after}")]);
                names.iter().map(whole).collect()
            }
        };
        roots
            .into_iter()
            .find(|root| exists(&join(&[root, "cmd", "git.exe"])))
    })
}

/// A folder of Windows that every container can read, and whose access list a user cannot change (`osReadable`).
fn read_by_all(path: &str) -> bool {
    let path = path.replace('/', "\\").to_lowercase();
    let Some((drive, rest)) = path.split_once(":\\") else {
        return false;
    };
    let top = rest.split('\\').next().unwrap_or(rest);
    drive.len() == 1 && ["windows", "program files", "program files (x86)"].contains(&top)
}

/// The part of a session's environment that LUCID put there (`carriedAgentEnv`): the executor starts a container with
/// the user's default environment, which has none of it. `TERM` and its like are new here: this session draws in a
/// terminal, the TypeScript's never does.
pub(super) fn carried_env(env: &Env) -> Vec<(String, String)> {
    const OURS: [&str; 4] = ["LUCID_", "PI_", "OMP_", "ASKSAGE_"];
    const TERMINAL: [&str; 5] = [
        "TERM",
        "COLORTERM",
        "TERM_PROGRAM",
        "WT_SESSION",
        "NO_COLOR",
    ];
    let vault = env
        .get("LUCID_VAULT_REDACT_NAMES")
        .map_or("", String::as_str);
    let carried = |name: &str| {
        OURS.iter().any(|p| name.starts_with(p))
            || name == "SCANNER_PYTHON"
            || TERMINAL.contains(&name)
            || vault.split(',').any(|v| !v.is_empty() && v == name)
    };
    let mut out: Vec<(String, String)> = env
        .iter()
        .filter(|(name, _)| carried(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    out.sort();
    out
}

/// What [`runtime_grants`] is told about this machine.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Runtime<'a> {
    pub(super) repo: &'a str,
    pub(super) home: &'a str,
    /// The Bun omp runs on.
    pub(super) bun: Option<&'a str>,
    /// The omp that is started: a program, or the script Bun runs.
    pub(super) omp: Option<&'a str>,
    /// The shell omp's settings name.
    pub(super) shell: Option<&'a str>,
    /// Where git is installed.
    pub(super) git: Option<&'a str>,
}

/// The folders omp itself needs (`appContainerRuntimeGrants`), without variables.
pub(super) fn runtime_grants(i: &Runtime<'_>) -> WindowsGrants {
    const MODULES: &str = "\\node_modules";
    let absolute = |p: &&str| is_absolute("win32", p);
    let mut rx = vec![i.repo.to_owned()];
    rx.extend(i.bun.filter(absolute).map(|b| dirname(b).to_owned()));
    if let Some(omp) = i.omp.filter(absolute).filter(|o| !below(o, i.repo)) {
        let lower = omp.to_ascii_lowercase();
        let script = [".js", ".cjs", ".mjs"].iter().any(|e| lower.ends_with(e));
        let modules = lower
            .find("\\node_modules\\")
            .filter(|&at| at > 0 && script);
        // A script by the folder of its packages, a program by the folder above its `bin`.
        let folder = modules.and_then(|at| omp.get(..at + MODULES.len()));
        rx.push(folder.unwrap_or_else(|| dirname(dirname(omp))).to_owned());
    }
    rx.extend(i.shell.and_then(|s| shell_root(s, i.home)));
    rx.extend(i.git.filter(absolute).map(str::to_owned));
    let mut seen = Vec::new();
    rx.retain(|folder| {
        let new = !read_by_all(folder) && !seen.contains(&key(folder));
        seen.push(key(folder));
        new
    });
    let omp_home = join(&[i.home, ".omp"]);
    WindowsGrants {
        rx,
        tmp_dir: Some(join(&[&omp_home, "lucid-sandbox-tmp"])),
        rw: vec![omp_home],
        env: Vec::new(),
    }
}

/// `path` with the folder `first` in front, unless it is on it already (`prependPathOverlay`).
pub(super) fn path_with(path: &str, first: &str) -> String {
    let mut parts = path.split(';').filter(|p| !p.is_empty());
    if parts.any(|p| key(p) == key(first)) {
        path.to_owned()
    } else if path.is_empty() {
        first.to_owned()
    } else {
        format!("{first};{path}")
    }
}
