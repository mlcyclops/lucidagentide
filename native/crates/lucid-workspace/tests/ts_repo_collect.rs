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
use lucid_workspace::repo_activity::{PrStatus, RemoteRef, RepoActivity, parse_remote_url};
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

#[derive(Default)]
struct Fake {
    workspace: String,
    recent: Vec<String>,
    tracked: Mutex<Vec<String>>,
    gh: Option<PathBuf>,
    clone: Option<Result<String, String>>,
    cloned: Mutex<Vec<String>>,
    events: Mutex<Vec<SecurityEvent>>,
}

impl ReportHost for Fake {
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
    fn save_report_repos(&self, repos: &[String]) -> io::Result<()> {
        *self.tracked.lock().unwrap() = repos.to_vec();
        Ok(())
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

// ── stricter than the original: what a repo's own settings may not do ─────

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
fn char_repo_collect_a_repo_whose_settings_name_a_program_is_not_fetched() {
    let t = Tmp::new("programs");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    let program = s(&t.path().join("program"));
    script(&program, &format!("echo x >> {marker}; exit 1"));
    for (key, value) in [
        ("remote.origin.uploadpack", program.as_str()),
        ("core.sshCommand", program.as_str()),
        ("credential.helper", "!false"),
        ("url.https://user:s3cret@host/.insteadOf", "x:"),
    ] {
        git(&work, &["config", key, value]);
        let host = Fake::default();
        let activity = collect(&host, &work, Want::Fetch);
        assert!(!activity.fetch.ok, "{key}");
        let reason = activity.fetch.reason.unwrap();
        assert!(reason.starts_with("not fetched"), "{reason}");
        assert!(!reason.contains("s3cret"), "{reason}");
        assert_eq!(*host.events.lock().unwrap(), [], "{key}");
        assert_eq!(
            activity.totals.commits, 1,
            "{key}: local history is still read"
        );
        git(&work, &["config", "--unset", key]);
    }
    // Settings tools add on their own do not block the fetch.
    for (key, value) in [
        ("remote.origin.gh-resolved", "base"),
        ("branch.main.vscode-merge-base", "origin/main"),
        ("core.hooksPath", ".husky"),
        ("submodule.x.url", "https://example.test/x"),
    ] {
        git(&work, &["config", key, value]);
    }
    assert!(collect(&Fake::default(), &work, Want::Fetch).fetch.ok);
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
