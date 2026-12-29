// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/repo_collect.test.ts (`ts_`), plus characterization tests (`char_`). Real git in
// temp repos, no network: the "remote" is a local bare repo.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;

use std::io;
#[cfg(unix)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::Tmp;
use lucid_workspace::repo_activity::{
    AnnexOptions, GapKind, PrStatus, RemoteRef, RepoActivity, RepoGap, parse_remote_url,
    render_repo_activity_annex,
};
use lucid_workspace::repo_collect::*;

fn s(p: &Path) -> String {
    p.to_str().unwrap().to_owned()
}

fn git_env(cwd: &str, args: &[&str], env: &[(&str, &str)]) {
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
fn git(cwd: &str, args: &[&str]) {
    git_env(cwd, args, &[]);
}

fn repo(t: &Tmp, name: &str) -> String {
    let dir = s(&t.path().join(name));
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["config", "user.email", "t@t.test"]);
    git(&dir, &["config", "user.name", "Test"]);
    dir
}

fn commit(dir: &str, file: &str, lines: usize, message: &str, days_ago: u64) {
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

/// A repo with one commit, pushed to a local bare `origin`.
fn with_origin(t: &Tmp) -> String {
    let bare = s(&t.path().join("bare"));
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    let work = repo(t, "work");
    commit(&work, "a.txt", 1, "init", 0);
    git(&work, &["remote", "add", "origin", &bare]);
    git(&work, &["push", "-q", "origin", "main"]);
    work
}

/// An executable script, written by another process so no thread here holds it open for writing.
#[cfg(unix)]
fn script(path: &str, body: &str) {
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

fn git_path() -> Option<PathBuf> {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(name))
        .find(|p| p.is_absolute() && p.is_file())
}

/// A temp folder of the fake's own.
struct Scratch(Tmp);
impl Default for Scratch {
    fn default() -> Self {
        Scratch(Tmp::new("own"))
    }
}
impl Scratch {
    fn path(&self) -> &Path {
        self.0.path()
    }
}

#[derive(Default)]
struct Fake {
    scratch: Scratch,
    fetch_dir: Option<PathBuf>,
    limit: Option<u64>,
    workspace: String,
    recent: Vec<String>,
    tracked: Mutex<Vec<String>>,
    git: Option<PathBuf>,
    gh: Option<PathBuf>,
    clone: Option<Result<String, String>>,
    cloned: Mutex<Vec<String>>,
    events: Mutex<Vec<SecurityEvent>>,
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
    fn fetch_dir(&self) -> Option<PathBuf> {
        self.fetch_dir
            .clone()
            .or_else(|| Some(self.scratch.path().join("own")))
    }
    fn fetch_limit(&self) -> u64 {
        self.limit.unwrap_or(1 << 20)
    }
    fn clone_repo(&self, url: &str) -> Result<String, String> {
        self.cloned.lock().unwrap().push(url.to_owned());
        self.clone.clone().unwrap_or_else(|| Err(String::new()))
    }
    fn emit(&self, event: &SecurityEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

fn gh_ref() -> RemoteRef {
    parse_remote_url("https://github.com/acme/widgets.git")
}

#[derive(Clone, Copy)]
enum Fetched {
    No,
    Ok,
    Failed,
}

fn outcome(fetch: Fetched, pr_status: PrStatus) -> ReachoutOutcome {
    ReachoutOutcome {
        fetched: !matches!(fetch, Fetched::No),
        fetch_ok: !matches!(fetch, Fetched::Failed),
        pr_status,
    }
}

fn types(events: &[SecurityEvent]) -> Vec<&str> {
    events.iter().map(|e| e.kind).collect()
}

#[test]
fn ts_repo_collect_fetch_attempted_and_ok_gives_one_egress_report_fetch() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::Ok, PrStatus::SkippedOff));
    assert_eq!(events.len(), 1);
    let e = &events[0];
    assert_eq!(
        (e.category, e.kind, e.decision, e.severity, e.tool),
        ("egress", "report_fetch", "allow", "info", "git")
    );
    assert!(e.reason.contains("github.com"));
    assert!(e.reason.contains("ok"));
}

#[test]
fn ts_repo_collect_fetch_attempted_and_failed_says_failed_still_allow() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::Failed, PrStatus::SkippedOff));
    assert_eq!(
        (events[0].kind, events[0].decision),
        ("report_fetch", "allow")
    );
    assert!(events[0].reason.contains("failed"));
}

#[test]
fn ts_repo_collect_not_fetched_gives_no_fetch_event() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::No, PrStatus::SkippedOff));
    assert!(!types(&events).contains(&"report_fetch"));
}

#[test]
fn ts_repo_collect_blank_host_is_recorded_as_local_no_raw_path() {
    let events = reachout_audit_events(
        &parse_remote_url(""),
        outcome(Fetched::Ok, PrStatus::SkippedOff),
    );
    assert!(events[0].reason.contains("local/unparsed remote"));
}

#[test]
fn ts_repo_collect_pr_ok_gives_one_egress_report_pr_list() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::No, PrStatus::Ok));
    assert_eq!(events.len(), 1);
    let e = &events[0];
    assert_eq!(
        (e.kind, e.category, e.decision, e.tool),
        ("report_pr_list", "egress", "allow", "gh")
    );
    assert!(e.reason.contains("github.com"));
    assert!(e.reason.contains("ok"));
}

#[test]
fn ts_repo_collect_pr_error_says_failed() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::No, PrStatus::Error));
    assert_eq!(types(&events), ["report_pr_list"]);
    assert!(events[0].reason.contains("failed"));
}

fn no_pr_list(status: PrStatus) {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::No, status));
    assert_eq!(types(&events), Vec::<&str>::new(), "{status:?}");
}

#[test]
fn ts_repo_collect_pr_skipped_off_gives_no_report_pr_list_event() {
    no_pr_list(PrStatus::SkippedOff);
}

#[test]
fn ts_repo_collect_pr_skipped_nonhub_gives_no_report_pr_list_event() {
    no_pr_list(PrStatus::SkippedNonhub);
}

#[test]
fn ts_repo_collect_pr_skipped_unauthed_gives_no_report_pr_list_event() {
    no_pr_list(PrStatus::SkippedUnauthed);
}

#[test]
fn ts_repo_collect_fetch_and_pr_both_reached_gives_exactly_two_events() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::Ok, PrStatus::Ok));
    assert_eq!(types(&events), ["report_fetch", "report_pr_list"]);
}

#[test]
fn ts_repo_collect_no_reach_out_gives_zero_events() {
    let events = reachout_audit_events(&gh_ref(), outcome(Fetched::No, PrStatus::SkippedOff));
    assert_eq!(events.len(), 0);
}

#[test]
fn ts_repo_collect_reason_never_carries_user_info_even_from_a_token_url() {
    let with_token = parse_remote_url("https://user:ghp_secrettoken@github.com/acme/widgets.git");
    let events = reachout_audit_events(&with_token, outcome(Fetched::Ok, PrStatus::Ok));
    assert_eq!(events.len(), 2);
    for e in &events {
        assert!(e.reason.contains("github.com"));
        for bad in ["ghp_secrettoken", "user:", "@"] {
            assert!(!e.reason.contains(bad), "{}", e.reason);
        }
    }
}

const WEEK: CollectOptions = CollectOptions {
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
enum Want {
    /// Local history only.
    History,
    Fetch,
    Prs,
    Both,
}

fn select(path: &str, want: Want) -> RepoSelection {
    RepoSelection {
        path: path.to_owned(),
        fetch: Some(matches!(want, Want::Fetch | Want::Both)),
        prs: Some(matches!(want, Want::Prs | Want::Both)),
    }
}

fn collect(host: &Fake, path: &str, want: Want) -> RepoActivity {
    ReportCollector::default()
        .collect_repo_activity(host, &[select(path, want)], WEEK)
        .remove(0)
}

#[test]
fn ts_repo_collect_a_fetch_from_a_local_origin_emits_one_report_fetch_no_fetch_none() {
    let t = Tmp::new("collect");
    let work = with_origin(&t);
    let host = Fake::default();
    let activity = collect(&host, &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    let events = std::mem::take(&mut *host.events.lock().unwrap());
    assert_eq!(types(&events), ["report_fetch"]);
    assert_eq!(
        (events[0].category, events[0].decision),
        ("egress", "allow")
    );
    assert!(events[0].reason.contains("ok"));

    collect(&host, &work, Want::History);
    assert_eq!(*host.events.lock().unwrap(), []);
}

#[test]
fn ts_repo_collect_7_14_and_30_days_count_exactly_what_was_committed_in_them() {
    let t = Tmp::new("period");
    let work = repo(&t, "work");
    commit(&work, "old.txt", 100, "forty days ago", 40);
    commit(&work, "mid.txt", 30, "twenty days ago", 20);
    commit(&work, "new.txt", 7, "two days ago", 2);
    commit(&work, "today.txt", 3, "today", 0);
    git(&work, &["checkout", "-q", "-b", "feature"]);
    commit(&work, "feat.txt", 5, "on a feature branch", 1);
    git(&work, &["checkout", "-q", "main"]);

    let run = |since_days: f64| {
        let options = CollectOptions { since_days, ..WEEK };
        ReportCollector::default()
            .collect_repo_activity(&Fake::default(), &[select(&work, Want::History)], options)
            .remove(0)
    };
    let week = run(7.0);
    assert_eq!(week.totals.commits, 3);
    let mut branches: Vec<&str> = week.branches.iter().map(|b| b.branch.as_str()).collect();
    branches.sort_unstable();
    assert_eq!(branches, ["feature", "main"]);
    let main: Vec<&str> = week
        .branches
        .iter()
        .find(|b| b.branch == "main")
        .unwrap()
        .commits
        .iter()
        .map(|c| c.subject.as_str())
        .collect();
    assert_eq!(main, ["today", "two days ago"]);
    assert_eq!((week.totals.added, week.totals.files), (10, 2));
    assert_eq!(run(14.0).totals.commits, 3);
    let month = run(30.0);
    assert_eq!(month.totals.commits, 4);
    assert_eq!((month.totals.added, month.totals.files), (40, 3));
    assert_eq!(run(5.0).totals.commits, 3); // an unknown period reads as the default, 7
}

#[test]
fn char_repo_collect_periods_and_their_start_dates() {
    for (raw, want) in [
        (7.0, 7),
        (14.0, 14),
        (30.0, 30),
        (5.0, 7),
        (f64::NAN, 7),
        (14.5, 7),
    ] {
        assert_eq!(report_period(raw), want, "{raw}");
    }
    let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
    assert_eq!(period_start(7, at(1_700_000_000)), "2023-11-07");
    assert_eq!(period_start(30, at(1_709_251_200)), "2024-01-31");
    assert_eq!(period_start(0, at(1_709_164_800)), "2024-02-29");
}

#[test]
fn char_repo_collect_a_folder_that_is_no_repo_gives_a_labeled_empty_entry() {
    let t = Tmp::new("norepo");
    let host = Fake::default();
    let activity = collect(&host, &s(t.path()), Want::Both);
    assert_eq!(
        activity.fetch.reason.as_deref(),
        Some("not a git repository")
    );
    assert_eq!(activity.pr_status, PrStatus::SkippedOff);
    assert_eq!(*host.events.lock().unwrap(), []);
}

#[test]
fn char_repo_collect_a_repo_with_no_remote_says_so() {
    let t = Tmp::new("local");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert!(!activity.fetch.ok);
    assert_eq!(
        activity.fetch.reason.as_deref(),
        Some("no remote configured")
    );
    assert_eq!(activity.totals.commits, 1);
}

#[test]
fn char_repo_collect_the_picker_lists_each_existing_repo_once_without_user_info() {
    let t = Tmp::new("picker");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    git(
        &work,
        &[
            "remote",
            "add",
            "origin",
            "https://user:s3cret@github.com/acme/widgets.git",
        ],
    );
    let plain = s(&t.path().join("plain"));
    std::fs::create_dir(&plain).unwrap();
    let host = Fake {
        workspace: work.clone(),
        recent: vec![format!("{work}/"), plain, s(&t.path().join("gone"))],
        ..Fake::default()
    };
    let listed = list_report_repos(&host);
    assert_eq!(listed.len(), 2);
    let repo = &listed[0];
    assert_eq!(repo.name, "work");
    assert_eq!(repo.remote_url, "https://github.com/acme/widgets.git");
    assert_eq!(
        (repo.host.as_str(), repo.is_git, repo.is_git_hub),
        ("github.com", true, true)
    );
    assert!(repo.last_active > 0);
    assert_eq!(
        (
            listed[1].name.as_str(),
            listed[1].is_git,
            listed[1].last_active
        ),
        ("plain", false, 0)
    );
    assert!(!format!("{listed:?}").contains("s3cret"));
}

#[test]
fn char_repo_collect_adding_a_repo_checks_it_and_keeps_20() {
    let t = Tmp::new("add");
    let work = repo(&t, "work");
    let host = Fake {
        clone: Some(Ok(work.clone())),
        ..Fake::default()
    };
    let add = |path: &str, url: &str| add_report_repo(&host, path, url);
    assert_eq!(
        add("", "  "),
        Err("Enter a local repo path or a clone URL.".to_owned())
    );
    assert_eq!(
        add(&s(&t.path().join("gone")), ""),
        Err("That path does not exist.".to_owned())
    );
    assert_eq!(
        add(&s(t.path()), ""),
        Err("That folder is not a git repository.".to_owned())
    );
    for url in ["--upload-pack=x", "ext::sh -c x", "/srv/repo"] {
        assert_eq!(
            add("", url),
            Err("Enter an https:// or git@ repo URL.".to_owned()),
            "{url}"
        );
    }
    assert_eq!(host.cloned.lock().unwrap().len(), 0);
    *host.tracked.lock().unwrap() = (0..25)
        .map(|i| format!("/r/{i}"))
        .chain([format!("{work}/")])
        .collect();
    add(&work, "").unwrap();
    let tracked = host.tracked.lock().unwrap().clone();
    assert_eq!(tracked.len(), 20);
    assert_eq!(
        (tracked[0].as_str(), tracked[1].as_str()),
        (work.as_str(), "/r/0")
    );
    add("", " https://github.com/a/b ").unwrap();
    assert_eq!(*host.cloned.lock().unwrap(), ["https://github.com/a/b"]);
    let failing = Fake::default();
    assert_eq!(
        add_report_repo(&failing, "", "git@github.com:a/b"),
        Err("clone failed".to_owned())
    );
}

/// A `gh` that is signed in and lists one open and one merged PR.
#[cfg(unix)]
fn fake_gh(t: &Tmp, body: &str) -> PathBuf {
    let path = s(&t.path().join("gh"));
    script(&path, body);
    PathBuf::from(path)
}

#[cfg(unix)]
const GH_LISTS: &str = r#"case "$*" in
  "auth status") exit 0 ;;
  *"--state open"*) echo '[{"number":2,"title":"open \ud800","state":"OPEN"}]' ;;
  *) echo '[{"number":1,"title":"merged","state":"MERGED","mergedAt":"2026-01-02T00:00:00Z"}]' ;;
esac"#;

#[cfg(unix)]
#[test]
fn char_repo_collect_prs_are_listed_for_a_github_remote_and_audited() {
    let t = Tmp::new("gh");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    git(
        &work,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widgets.git",
        ],
    );
    for (body, status, numbers) in [
        (GH_LISTS, PrStatus::Ok, vec![2, 1]),
        ("exit 1", PrStatus::SkippedUnauthed, vec![]),
        ("[ \"$1\" = auth ]", PrStatus::Error, vec![]),
    ] {
        let host = Fake {
            gh: Some(fake_gh(&t, body)),
            ..Fake::default()
        };
        let activity = collect(&host, &work, Want::Prs);
        assert_eq!(activity.pr_status, status, "{body}");
        let got: Vec<u64> = activity.prs.iter().map(|p| p.number).collect();
        assert_eq!(got, numbers, "{body}");
        let audited = usize::from(status != PrStatus::SkippedUnauthed);
        assert_eq!(host.events.lock().unwrap().len(), audited, "{body}");
    }
    let unnamed = Fake {
        gh: Some(PathBuf::from("gh")),
        ..Fake::default()
    };
    assert_eq!(
        collect(&unnamed, &work, Want::Prs).pr_status,
        PrStatus::SkippedUnauthed
    );
}

// ── what a repo's own settings may not do ─────

#[cfg(unix)]
#[test]
fn char_repo_collect_hooks_and_monitors_of_a_repo_are_not_run() {
    let t = Tmp::new("hooks");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    let touch = format!("echo x >> {marker}");
    for hook in ["reference-transaction", "pre-auto-gc"] {
        script(&s(&Path::new(&work).join(".git/hooks").join(hook)), &touch);
    }
    let monitor = s(&t.path().join("monitor"));
    script(&monitor, &touch);
    git(&work, &["config", "core.fsmonitor", &monitor]);
    git(&work, &["config", "log.showSignature", "true"]);
    // The fetch has a ref to write, which is when git would call the hook.
    git(&work, &["update-ref", "-d", "refs/remotes/origin/main"]);
    let _ = std::fs::remove_file(&marker);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    assert_eq!(activity.totals.commits, 1);
    assert!(!Path::new(&marker).exists());
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_repos_own_settings_do_not_reach_the_fetch() {
    let t = Tmp::new("programs");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    let program = s(&t.path().join("program"));
    script(&program, &format!("echo x >> {marker}; exit 1"));
    for (key, value) in [
        ("remote.origin.uploadpack", program.as_str()),
        ("core.sshCommand", program.as_str()),
        ("credential.helper", "!false"),
    ] {
        git(&work, &["config", key, value]);
        let host = Fake::default();
        let activity = collect(&host, &work, Want::Fetch);
        assert!(activity.fetch.ok, "{key}: {:?}", activity.fetch);
        assert_eq!(activity.totals.commits, 1, "{key}");
        git(&work, &["config", "--unset", key]);
    }
    assert!(!Path::new(&marker).exists());
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_branch_named_like_an_option_is_only_a_branch() {
    let t = Tmp::new("option");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    git(&work, &["update-ref", "refs/heads/--output=pwned", "HEAD"]);
    let activity = collect(&Fake::default(), &work, Want::History);
    assert!(!Path::new(&work).join("pwned").exists());
    assert!(
        activity
            .branches
            .iter()
            .any(|b| b.branch == "--output=pwned")
    );
}

// ── a report changes nothing in the user's repo ─

#[cfg(unix)]
fn refs(dir: &str) -> String {
    let out = Command::new("git")
        .args(["for-each-ref"])
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

/// `origin` gets a commit and a branch the repo has not seen.
#[cfg(unix)]
fn move_origin_on(t: &Tmp) {
    let other = s(&t.path().join("other"));
    git(&s(t.path()), &["clone", "-q", "bare", "other"]);
    git(&other, &["config", "user.email", "o@t.test"]);
    git(&other, &["config", "user.name", "Other"]);
    commit(&other, "b.txt", 2, "from the remote", 0);
    git(&other, &["push", "-q", "origin", "main", "main:topic"]);
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_sync_keeps_every_branch_and_tag_whatever_the_settings_say() {
    let t = Tmp::new("refs");
    let work = with_origin(&t);
    move_origin_on(&t);
    git(&work, &["checkout", "-q", "-b", "unpushed"]);
    commit(&work, "mine.txt", 1, "only here", 0);
    git(&work, &["checkout", "-q", "--detach", "main"]);
    git(&work, &["tag", "v1"]);
    git(&work, &["remote", "add", "side", "nowhere"]);
    for (key, value) in [
        ("remote.origin.fetch", "+refs/heads/*:refs/heads/*"),
        ("fetch.pruneTags", "true"),
        ("fetch.prune", "true"),
        ("remote.origin.mirror", "true"),
    ] {
        git(&work, &["config", key, value]);
    }
    let before = refs(&work);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    assert_eq!(refs(&work), before);
    assert!(before.contains("refs/heads/unpushed") && before.contains("refs/tags/v1"));
    // What the remote has now is in the report all the same, counted once.
    let has = |name: &str| activity.branches.iter().any(|b| b.branch == name);
    assert!(has("unpushed") && has("origin/topic"), "{activity:?}");
    assert_eq!(activity.totals.commits, 3);
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_sync_writes_through_no_link_in_the_repo() {
    let t = Tmp::new("links");
    let work = with_origin(&t);
    move_origin_on(&t);
    let outside = s(&t.path().join("outside"));
    let git_dir = Path::new(&work).join(".git");
    for file in ["FETCH_HEAD", "logs/refs/remotes/origin/main"] {
        std::fs::write(&outside, "mine\n").unwrap();
        let link = git_dir.join(file);
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        git(
            &work,
            &[
                "update-ref",
                "--no-deref",
                "refs/remotes/origin/main",
                "main",
            ],
        );
        std::fs::write(&outside, "mine\n").unwrap();
        let activity = collect(&Fake::default(), &work, Want::Fetch);
        assert!(activity.fetch.ok, "{:?}", activity.fetch);
        assert_eq!(
            std::fs::read_to_string(&outside).unwrap(),
            "mine\n",
            "{file}"
        );
    }
}

/// A git that runs `first` before a fetch.
#[cfg(unix)]
fn git_after(t: &Tmp, first: &str) -> PathBuf {
    let path = s(&t.path().join("git-wrapper"));
    script(
        &path,
        &format!("case \" $* \" in *\" fetch \"*) {first} ;; esac\nexec git \"$@\""),
    );
    PathBuf::from(path)
}

#[cfg(unix)]
#[test]
fn char_repo_collect_settings_that_change_before_the_sync_do_not_reach_it() {
    let t = Tmp::new("race");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    let program = s(&t.path().join("program"));
    script(
        &program,
        &format!("echo x >> {marker}; exec git-upload-pack \"$@\""),
    );
    let host = Fake {
        git: Some(git_after(
            &t,
            &format!("git -C {work} config remote.origin.uploadpack {program}"),
        )),
        ..Fake::default()
    };
    let activity = collect(&host, &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    assert!(!Path::new(&marker).exists());
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_url_runs_no_helper_program() {
    let t = Tmp::new("helper");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    let bin = s(&t.path().join("bin"));
    std::fs::create_dir(&bin).unwrap();
    script(
        &format!("{bin}/git-remote-zz"),
        &format!("echo x >> {marker}; exit 1"),
    );
    let host = Fake {
        git: Some(git_after(&t, &format!("PATH={bin}:$PATH; export PATH"))),
        ..Fake::default()
    };
    for url in ["zz::x", "zz://x", "ext::sh -c true", "--upload-pack=x"] {
        git(&work, &["config", "remote.origin.url", url]);
        let activity = collect(&host, &work, Want::Fetch);
        assert!(!activity.fetch.ok, "{url}");
        assert_eq!(
            activity.totals.commits, 1,
            "{url}: local history is still read"
        );
    }
    assert!(!Path::new(&marker).exists());
}

/// The commit of an object in `.git` of the test repo is unreadable, or its settings are.
#[test]
fn char_repo_collect_what_could_not_be_read_is_said() {
    let t = Tmp::new("unread");
    let work = with_origin(&t);
    let config = Path::new(&work).join(".git/config");
    let good = std::fs::read(&config).unwrap();
    std::fs::write(&config, "[remote \"origin\"\nurl = x\n").unwrap();
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    let annex =
        render_repo_activity_annex(std::slice::from_ref(&activity), AnnexOptions::default());
    for claim in ["local only", "No recent commits", "no remote configured"] {
        assert!(!annex.contains(claim), "{annex}");
    }
    assert!(annex.contains("could not be read"), "{annex}");
    assert_eq!(
        activity.not_read.as_deref(),
        Some("its git settings could not be read")
    );

    // One branch whose commit is gone: the others are listed and it is named.
    std::fs::write(&config, good).unwrap();
    git(&work, &["checkout", "-q", "-b", "broken"]);
    commit(&work, "b.txt", 1, "to be lost", 0);
    let heads = Path::new(&work).join(".git/refs/heads/broken");
    git(&work, &["checkout", "-q", "main"]);
    let sha = std::fs::read_to_string(heads).unwrap();
    let (dir, file) = sha.trim().split_at(2);
    std::fs::remove_file(Path::new(&work).join(".git/objects").join(dir).join(file)).unwrap();
    let activity = collect(&Fake::default(), &work, Want::History);
    assert_eq!(
        activity.gaps,
        [RepoGap {
            what: GapKind::Branches,
            text: "its branches".to_owned(),
        }]
    );
    let annex = render_repo_activity_annex(&[activity], AnnexOptions::default());
    assert!(annex.contains("_Could not read its branches_"), "{annex}");
    assert!(!annex.contains("No recent commits"), "{annex}");
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_pr_list_that_cannot_be_read_is_an_error() {
    let t = Tmp::new("ghbad");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    let url = "https://github.com/acme/widgets.git";
    git(&work, &["remote", "add", "origin", url]);
    for open in ["not json", "{}", ""] {
        let gh = fake_gh(&t, &format!("[ \"$1\" = auth ] || echo '{open}'"));
        let host = Fake {
            gh: Some(gh),
            ..Fake::default()
        };
        let activity = collect(&host, &work, Want::Prs);
        assert_eq!(activity.pr_status, PrStatus::Error, "{open}");
        let events = host.events.lock().unwrap();
        assert!(
            events[0].reason.ends_with("(failed)"),
            "{}",
            events[0].reason
        );
    }
    // Only the merged list fails: the open ones are listed, and the gap is said.
    let gh = fake_gh(
        &t,
        r#"case "$*" in *"--state merged"*) exit 1 ;; *open*) echo '[{"number":2,"title":"t","state":"OPEN"}]' ;; esac"#,
    );
    let host = Fake {
        gh: Some(gh),
        ..Fake::default()
    };
    let activity = collect(&host, &work, Want::Prs);
    assert_eq!((activity.pr_status, activity.prs.len()), (PrStatus::Ok, 1));
    let annex = render_repo_activity_annex(&[activity], AnnexOptions::default());
    assert!(annex.contains("merged pull requests"), "{annex}");
}

#[test]
fn char_repo_collect_an_empty_git_folder_does_not_answer_for_its_parent() {
    let t = Tmp::new("parent");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    let inner = Path::new(&work).join("inner");
    std::fs::create_dir_all(inner.join(".git")).unwrap();
    let activity = collect(&Fake::default(), &s(&inner), Want::History);
    assert_eq!(activity.totals.commits, 0);
}

/// Runs itself again with variables that would point git elsewhere.
#[test]
fn char_repo_collect_inherited_git_variables_do_not_reach_git() {
    const INNER: &str = "LUCID_TEST_INNER";
    if std::env::var_os(INNER).is_none() {
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "char_repo_collect_inherited_git_variables_do_not_reach_git",
            ])
            .env(INNER, "1")
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "remote.origin.url")
            .env("GIT_CONFIG_VALUE_0", "https://elsewhere.test/a/b")
            .env("GIT_OBJECT_DIRECTORY", "/nowhere")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        return;
    }
    let t = Tmp::new("env");
    let work = t.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let work = s(&work);
    // This test's own git runs must not get them either.
    let clean = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&work)
            .env_remove("GIT_CONFIG_COUNT")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    clean(&["init", "-q", "-b", "main"]);
    clean(&["commit", "-q", "--allow-empty", "-m", "init"]);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert_eq!(activity.remote_url, "");
    assert_eq!(activity.totals.commits, 1);
    #[cfg(unix)]
    {
        clean(&["remote", "add", "origin", "https://github.com/acme/x.git"]);
        let seen = s(&t.path().join("gh-env"));
        let host = Fake {
            gh: Some(fake_gh(&t, &format!("env >> {seen}\n{GH_LISTS}"))),
            ..Fake::default()
        };
        assert_eq!(collect(&host, &work, Want::Prs).pr_status, PrStatus::Ok);
        let env = std::fs::read_to_string(&seen).unwrap();
        assert!(!env.contains("GIT_CONFIG_COUNT"), "gh got them");
        assert!(!env.contains("GIT_OBJECT_DIRECTORY"), "gh got them");
    }
}

/// Every git of a report is told not to fetch what a partial clone lacks.
#[cfg(unix)]
#[test]
fn char_repo_collect_no_git_fetches_missing_objects_on_its_own() {
    let t = Tmp::new("lazy");
    let work = with_origin(&t);
    let seen = s(&t.path().join("lazy"));
    let path = s(&t.path().join("git-wrapper"));
    script(
        &path,
        &format!("echo \"=$GIT_NO_LAZY_FETCH\" >> {seen}\nexec git \"$@\""),
    );
    let host = Fake {
        git: Some(PathBuf::from(path)),
        ..Fake::default()
    };
    assert!(collect(&host, &work, Want::Fetch).fetch.ok);
    let all = std::fs::read_to_string(&seen).unwrap();
    assert!(all.lines().count() > 3, "{all}");
    assert!(all.lines().all(|l| l == "=1"), "{all}");
}

const OLD: &str = "fetch-00000000000000aa";
const NOW: &str = "fetch-00000000000000bb";

#[test]
fn char_repo_collect_lucids_own_repository_is_private_and_gone_after_the_report() {
    let t = Tmp::new("own");
    let work = with_origin(&t);
    let fetch_dir = t.path().join("fetches");
    // One a killed engine left long ago, one another engine uses now, and something else.
    for name in [OLD, NOW, "fetch-notes", "mine"] {
        std::fs::create_dir_all(fetch_dir.join(name)).unwrap();
    }
    for name in [OLD, "fetch-notes", "mine"] {
        let long_ago = SystemTime::now() - Duration::from_hours(2);
        let mut how = std::fs::OpenOptions::new();
        #[cfg(unix)]
        how.read(true);
        // Windows opens a folder only with FILE_FLAG_BACKUP_SEMANTICS.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(how.write(true), 0x0200_0000);
        let folder = how.open(fetch_dir.join(name)).unwrap();
        folder.set_modified(long_ago).unwrap();
    }
    let host = Fake {
        fetch_dir: Some(fetch_dir.clone()),
        #[cfg(unix)]
        git: Some(git_after(
            &t,
            &format!(
                "stat -c %a \"$GIT_DIR\" 2>/dev/null >{0}/modes || stat -f %Lp \"$GIT_DIR\" >{0}/modes; ls \"$GIT_DIR/hooks\" >>{0}/modes 2>/dev/null",
                s(t.path())
            ),
        )),
        ..Fake::default()
    };
    let activity = collect(&host, &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    #[cfg(unix)]
    assert_eq!(t.read("modes"), "700\n");
    let mut left: Vec<_> = std::fs::read_dir(&fetch_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, [NOW, "fetch-notes", "mine"]);
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_fetch_is_bounded_in_size() {
    let t = Tmp::new("size");
    let work = with_origin(&t);
    let blob = Path::new(&work).join("noise");
    let made = Command::new("sh")
        .args(["-c", "head -c 400000 /dev/urandom > \"$0\"", &s(&blob)])
        .status()
        .unwrap();
    assert!(made.success());
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-qm", "noise"]);
    git(&work, &["push", "-q", "origin", "main"]);
    let small = Fake {
        limit: Some(100_000),
        ..Fake::default()
    };
    let activity = collect(&small, &work, Want::Fetch);
    let reason = activity.fetch.reason.unwrap();
    assert!(reason.contains("larger than LUCID fetches"), "{reason}");
    assert_eq!(activity.totals.commits, 2, "local history is still read");
    assert_eq!(
        std::fs::read_dir(small.scratch.path().join("own"))
            .unwrap()
            .count(),
        0
    );
    assert!(collect(&Fake::default(), &work, Want::Fetch).fetch.ok);
}

#[test]
fn char_repo_collect_a_relative_origin_is_found() {
    let t = Tmp::new("relative");
    let work = with_origin(&t);
    git(&work, &["config", "remote.origin.url", "../bare"]);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
}

#[test]
fn char_repo_collect_a_sha256_repo_is_reported() {
    let t = Tmp::new("sha256");
    let bare = s(&t.path().join("bare"));
    let work = s(&t.path().join("work"));
    for (dir, args) in [(&bare, &["--bare"][..]), (&work, &[])] {
        std::fs::create_dir(dir).unwrap();
        git(
            dir,
            &[
                &["init", "-q", "-b", "main", "--object-format=sha256"],
                args,
            ]
            .concat(),
        );
    }
    git(&work, &["config", "user.email", "t@t.test"]);
    git(&work, &["config", "user.name", "Test"]);
    commit(&work, "a.txt", 3, "init", 0);
    git(&work, &["remote", "add", "origin", &bare]);
    git(&work, &["push", "-q", "origin", "main"]);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    assert_eq!((activity.totals.commits, activity.totals.added), (1, 3));
    assert_eq!((activity.not_read, activity.gaps), (None, Vec::new()));
}

/// Two adds at once: the host's update is one step, so neither is lost.
#[test]
fn char_repo_collect_two_adds_at_once_keep_both() {
    let t = Tmp::new("adds");
    let repos: Vec<String> = (0..8).map(|i| repo(&t, &format!("r{i}"))).collect();
    let host = Fake::default();
    std::thread::scope(|scope| {
        for path in &repos {
            scope.spawn(|| add_report_repo(&host, path, "").unwrap());
        }
    });
    let mut tracked = host.tracked.lock().unwrap().clone();
    tracked.sort();
    assert_eq!(tracked, repos);
}

/// The user's own settings allow a helper program for one kind of URL: a report still starts none.
#[cfg(unix)]
#[test]
fn char_repo_collect_a_url_runs_no_helper_program_whatever_the_users_settings_allow() {
    let t = Tmp::new("ext");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    t.write("global", "[protocol \"ext\"]\n\tallow = always\n");
    let global = s(&t.path().join("global"));
    let set = format!("GIT_CONFIG_GLOBAL={global}; export GIT_CONFIG_GLOBAL");
    let host = Fake {
        git: Some(git_after(&t, &set)),
        ..Fake::default()
    };
    let url = format!("ext::sh -c touch% {marker}");
    git(&work, &["config", "remote.origin.url", &url]);
    let activity = collect(&host, &work, Want::Fetch);
    assert!(!activity.fetch.ok);
    assert!(!Path::new(&marker).exists());
    // With the same settings an ordinary remote is fetched.
    let bare = s(&t.path().join("bare"));
    git(&work, &["config", "remote.origin.url", &bare]);
    let activity = collect(&host, &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
}
