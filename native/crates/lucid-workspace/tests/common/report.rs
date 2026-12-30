// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A report host and repositories for the collector's tests. Real git in temp repos, no network: the
//! "remote" is a local bare repo that a fake `ssh` serves.
#![allow(dead_code, reason = "shared helpers: each test crate uses a subset")]

use std::collections::BTreeMap;
use std::io;
#[cfg(unix)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lucid_workspace::repo_activity::RepoActivity;
use lucid_workspace::repo_collect::{
    CollectOptions, RepoSelection, ReportCollector, ReportHost, SecurityEvent,
};
use lucid_workspace::report_copy::ReportCopies;

use crate::common::Tmp;

pub(crate) fn s(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

pub(crate) fn git_env(cwd: &str, args: &[&str], env: &[(&str, &str)]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs(env.iter().copied())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}
pub(crate) fn git(cwd: &str, args: &[&str]) {
    git_env(cwd, args, &[]);
}

pub(crate) fn repo(t: &Tmp, name: &str) -> String {
    let dir = s(&t.path().join(name));
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.email", "t@t.test"]);
    git(&dir, &["config", "user.name", "Test"]);
    dir
}

pub(crate) fn commit(dir: &str, file: &str, lines: usize, message: &str, days_ago: u64) {
    let all: Vec<String> = (0..lines).map(|i| format!("line {i}")).collect();
    let body = format!("{}\n", all.join("\n"));
    std::fs::write(Path::new(dir).join(file), body).unwrap();
    git(dir, &["add", "-A"]);
    let at = SystemTime::now() - Duration::from_secs(days_ago * 86_400);
    let when = format!(
        "@{} +0000",
        at.duration_since(UNIX_EPOCH).unwrap().as_secs()
    );
    git_env(
        dir,
        &["commit", "-q", "-m", message],
        &[("GIT_AUTHOR_DATE", &when), ("GIT_COMMITTER_DATE", &when)],
    );
}

/// The address a report fetches the repository at `path` by: ssh, which [`Fake`] serves from this
/// machine.
pub(crate) fn address(path: &str) -> String {
    format!("ssh://example.invalid{path}")
}

/// A repo with one commit, pushed to a bare repository that is its `origin`.
pub(crate) fn with_origin(t: &Tmp) -> String {
    let bare = s(&t.path().join("bare"));
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let work = repo(t, "work");
    commit(&work, "a.txt", 1, "init", 0);
    git(&work, &["remote", "add", "origin", &bare]);
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["remote", "set-url", "origin", &address(&bare)]);
    work
}

/// An executable script, written by another process so no thread here holds it open for writing.
#[cfg(unix)]
pub(crate) fn script(path: &str, body: &str) {
    let mut child = Command::new("sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\"", path])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
        .unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success(), "script written");
}

pub(crate) fn git_path() -> Option<PathBuf> {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_absolute() && p.is_file())
}

/// The fake `ssh`: notes how it was run and serves the repository the command names.
pub(crate) const SSH: &str = r#"case " $* " in *" -G "*) exit 0 ;; esac
printf '%s\n' "$*" >> "$HOME/ssh.log"
env > "$HOME/ssh.env"
for last; do :; done
cd "$HOME" && exec env -i PATH="$PATH" HOME="$HOME" sh -c "$last""#;

/// A temp folder of the fake's own, the home folder of its git, with the fake `ssh` in `bin`, and
/// the report copies kept under it.
pub(crate) struct Scratch {
    tmp: Tmp,
    copies: ReportCopies,
}
impl Default for Scratch {
    fn default() -> Self {
        let tmp = Tmp::new("own");
        #[cfg(unix)]
        {
            std::fs::create_dir(tmp.path().join("bin")).unwrap();
            script(&s(&tmp.path().join("bin/ssh")), SSH);
        }
        let copies = ReportCopies::new(None, &tmp.path().join("own"));
        Scratch { tmp, copies }
    }
}
impl Scratch {
    pub(crate) fn path(&self) -> &Path {
        self.tmp.path()
    }
}

#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) scratch: Scratch,
    /// In place of the copies under `scratch`.
    pub(crate) copies: Option<ReportCopies>,
    pub(crate) workspace: String,
    pub(crate) recent: Vec<String>,
    pub(crate) tracked: Mutex<Vec<String>>,
    pub(crate) git: Option<PathBuf>,
    pub(crate) gh: Option<PathBuf>,
    pub(crate) clone: Option<Result<String, String>>,
    pub(crate) cloned: Mutex<Vec<String>>,
    pub(crate) events: Mutex<Vec<SecurityEvent>>,
    /// Added to the engine's environment.
    pub(crate) extra: Vec<(&'static str, String)>,
    /// `Err`: the provider names cannot be read.
    pub(crate) names: Option<Result<Vec<String>, String>>,
}

impl Fake {
    /// The home folder of the git it runs.
    pub(crate) fn home(&self) -> &Path {
        self.scratch.path()
    }
    /// Writes the user's global git settings.
    pub(crate) fn global(&self, text: &str) {
        std::fs::write(self.home().join(".gitconfig"), text).unwrap();
    }
    pub(crate) fn read_home(&self, name: &str) -> String {
        std::fs::read_to_string(self.home().join(name)).unwrap_or_default()
    }
}

impl ReportHost for Fake {
    fn git(&self) -> Option<PathBuf> {
        self.git.clone().or_else(git_path)
    }
    fn gh(&self) -> Option<PathBuf> {
        self.gh.clone()
    }
    fn current_workspace(&self) -> String {
        self.workspace.clone()
    }
    fn recent_workspaces(&self) -> Vec<String> {
        self.recent.clone()
    }
    fn report_repos(&self) -> Vec<String> {
        self.tracked.lock().unwrap().clone()
    }
    fn update_report_repos(&self, change: &mut dyn FnMut(&mut Vec<String>)) -> io::Result<()> {
        change(&mut self.tracked.lock().unwrap());
        Ok(())
    }
    fn copies(&self) -> &ReportCopies {
        self.copies.as_ref().unwrap_or(&self.scratch.copies)
    }
    fn data_root(&self) -> Option<PathBuf> {
        None
    }
    fn env(&self) -> BTreeMap<String, String> {
        let mut env: BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect();
        env.remove("XDG_CONFIG_HOME");
        env.insert("HOME".to_owned(), s(self.home()));
        env.insert(
            "GIT_SSH_COMMAND".to_owned(),
            s(&self.home().join("bin/ssh")),
        );
        for (k, v) in &self.extra {
            env.insert((*k).to_owned(), v.clone());
        }
        env
    }
    fn provider_names(&self) -> Result<Vec<String>, String> {
        self.names.clone().unwrap_or_else(|| Ok(Vec::new()))
    }
    fn clone_repo(&self, url: &str) -> Result<String, String> {
        self.cloned.lock().unwrap().push(url.to_owned());
        self.clone.clone().unwrap_or_else(|| Err(String::new()))
    }
    fn emit(&self, event: &SecurityEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

pub(crate) const WEEK: CollectOptions = CollectOptions {
    fetch: false,
    prs: false,
    since_days: 7.0,
};

/// What a report asks of a repo.
#[derive(Clone, Copy)]
#[cfg_attr(
    not(unix),
    expect(
        dead_code,
        reason = "the gh tests that ask for PRs alone run a shell script"
    )
)]
pub(crate) enum Want {
    /// Local history only.
    History,
    Fetch,
    Prs,
    Both,
}

pub(crate) fn select(path: &str, want: Want) -> RepoSelection {
    RepoSelection {
        path: path.to_owned(),
        fetch: Some(matches!(want, Want::Fetch | Want::Both)),
        prs: Some(matches!(want, Want::Prs | Want::Both)),
    }
}

pub(crate) fn collect(host: &Fake, path: &str, want: Want) -> RepoActivity {
    ReportCollector::default()
        .collect_repo_activity(host, &[select(path, want)], WEEK)
        .remove(0)
}

/// A `gh` that is signed in and lists one open and one merged PR.
#[cfg(unix)]
pub(crate) fn fake_gh(t: &Tmp, body: &str) -> PathBuf {
    let path = s(&t.path().join("gh"));
    script(&path, body);
    PathBuf::from(path)
}
