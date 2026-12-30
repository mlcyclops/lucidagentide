// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/repo_collect.test.ts (`ts_`), plus characterization tests (`char_`). Real git in
// temp repos, no network: the "remote" is a local bare repo (common/report.rs).
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;
#[path = "common/report.rs"]
mod report;

use std::path::Path;
#[cfg(unix)]
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use common::Tmp;
use lucid_workspace::repo_activity::{
    AnnexOptions, PrStatus, RemoteRef, parse_remote_url, remote_address, render_repo_activity_annex,
};
use lucid_workspace::repo_collect::*;
#[cfg(unix)]
use lucid_workspace::report_copy::ReportCopies;
use report::*;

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
    assert_eq!(activity.not_read.as_deref(), Some("not a git repository"));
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
    for url in ["ext::sh -c x", "/srv/repo"] {
        assert_eq!(
            add("", url),
            Err("Enter an https:// or git@ repo URL.".to_owned()),
            "{url}"
        );
    }
    assert_eq!(
        add("", "--upload-pack=x"),
        Err("A repository address or host cannot start with \"-\".".to_owned())
    );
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
    for (key, value, named) in [
        (
            "remote.origin.uploadpack",
            program.as_str(),
            "remote.<...>.uploadpack",
        ),
        ("core.sshCommand", program.as_str(), "core.sshcommand"),
        ("credential.helper", "!false", "credential.helper"),
    ] {
        git(&work, &["config", key, value]);
        let activity = collect(&Fake::default(), &work, Want::Fetch);
        let named = format!("its git settings name {named}");
        assert_eq!(activity.not_read, Some(named), "{key}");
        assert_eq!(activity.totals.commits, 0, "{key}");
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
            &format!("env -u GIT_DIR git -C {work} config remote.origin.uploadpack {program}"),
        )),
        ..Fake::default()
    };
    let activity = collect(&host, &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    // What comes after the fetch reads the repository again, and no longer does.
    assert!(!activity.gaps.is_empty(), "{activity:?}");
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
    assert!(annex.contains("_not read: "), "{annex}");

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
    let annex = render_repo_activity_annex(&[activity], AnnexOptions::default());
    assert!(
        annex.contains("Could not read the branch broken"),
        "{annex}"
    );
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
    // Only the merged list fails: no list is claimed.
    let gh = fake_gh(
        &t,
        r#"case "$*" in *"--state merged"*) exit 1 ;; *open*) echo '[{"number":2,"title":"t","state":"OPEN"}]' ;; esac"#,
    );
    let host = Fake {
        gh: Some(gh),
        ..Fake::default()
    };
    let activity = collect(&host, &work, Want::Prs);
    assert_eq!(
        (activity.pr_status, activity.prs.len()),
        (PrStatus::Error, 0)
    );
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

/// Every git of a report is told not to fetch what a partial clone lacks, and the reads of the user's
/// repository may use no transport at all.
#[cfg(unix)]
#[test]
fn char_repo_collect_no_git_fetches_missing_objects_on_its_own() {
    let t = Tmp::new("lazy");
    let work = with_origin(&t);
    let seen = s(&t.path().join("lazy"));
    let path = s(&t.path().join("git-wrapper"));
    script(
        &path,
        &format!(
            "echo \"$GIT_NO_LAZY_FETCH|$GIT_ALLOW_PROTOCOL|$GIT_DIR|$*\" >> {seen}\nexec git \"$@\""
        ),
    );
    let host = Fake {
        git: Some(PathBuf::from(path)),
        ..Fake::default()
    };
    assert!(collect(&host, &work, Want::Fetch).fetch.ok);
    let all = std::fs::read_to_string(&seen).unwrap();
    assert!(all.lines().all(|l| l.starts_with("1|")), "{all}");
    let mut reads = 0;
    for line in all.lines() {
        let mut fields = line.splitn(4, '|').skip(1);
        let (Some(protocols), Some(git_dir), Some(args)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // The calls on the repository that was found; the user's settings are listed apart.
        let on_theirs = git_dir.ends_with("/work/.git") && !args.contains(" config ");
        if on_theirs {
            reads += 1;
            assert_eq!(protocols, "none", "{line}");
        }
    }
    assert!(reads > 3, "{all}");
}

/// After a fetch the origin's branches are read from LUCID's copy, so one the user's repository lost
/// is no gap; a local one still is.
#[cfg(unix)]
#[test]
fn char_repo_collect_after_a_fetch_only_local_lost_branches_are_named() {
    let t = Tmp::new("lost-origin");
    let work = with_origin(&t);
    let refs = Path::new(&work).join(".git/refs");
    let mut lost = Vec::new();
    for name in ["heads/gone", "remotes/origin/gone"] {
        git(&work, &["checkout", "-q", "-b", "side", "main"]);
        commit(&work, "s.txt", lost.len() + 1, name, 0);
        git(&work, &["update-ref", &format!("refs/{name}"), "side"]);
        lost.push(std::fs::read_to_string(refs.join("heads/side")).unwrap());
        git(&work, &["checkout", "-q", "main"]);
        git(&work, &["branch", "-q", "-D", "side"]);
    }
    for id in lost {
        let (folder, file) = id.trim().split_at(2);
        std::fs::remove_file(
            Path::new(&work)
                .join(".git/objects")
                .join(folder)
                .join(file),
        )
        .unwrap();
    }
    let named = |want| {
        let gaps = collect(&Fake::default(), &work, want).gaps;
        gaps.into_iter().map(|g| g.text).collect::<Vec<_>>()
    };
    let local = "the branch gone: its newest commit is missing";
    assert_eq!(named(Want::Fetch), [local]);
    assert_eq!(
        named(Want::History),
        [
            local,
            "the branch origin/gone: its newest commit is missing"
        ]
    );
}

/// A ref the files cannot give is said, never left out as if the repository had no such branch.
#[cfg(unix)]
#[test]
fn char_repo_collect_refs_that_cannot_be_read_are_said() {
    let t = Tmp::new("unread-refs");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    let main = Path::new(&work).join(".git/refs/heads/main");
    let kept = t.path().join("main");
    std::fs::rename(&main, &kept).unwrap();
    std::os::unix::fs::symlink(&kept, &main).unwrap();
    let host = Fake {
        workspace: work.clone(),
        ..Fake::default()
    };
    let activity = collect(&host, &work, Want::History);
    let annex =
        render_repo_activity_annex(std::slice::from_ref(&activity), AnnexOptions::default());
    assert!(annex.contains("_Could not read its branches_"), "{annex}");
    assert!(!annex.contains("No recent commits"), "{annex}");
    // The picker has no date for it.
    assert_eq!(list_report_repos(&host)[0].last_active, 0);
}

/// A partial clone lacks objects itself, so the reads of LUCID's copy borrow none of its.
#[cfg(unix)]
#[test]
fn char_repo_collect_a_partial_clone_lends_its_copy_no_objects() {
    let t = Tmp::new("partial");
    let work = with_origin(&t);
    let seen = s(&t.path().join("seen"));
    let path = s(&t.path().join("git-wrapper"));
    script(
        &path,
        &format!(
            "echo \"$GIT_DIR|$GIT_ALTERNATE_OBJECT_DIRECTORIES|$*\" >> {seen}\nexec git \"$@\""
        ),
    );
    let host = Fake {
        git: Some(PathBuf::from(path)),
        ..Fake::default()
    };
    for partial in [false, true] {
        if partial {
            git(&work, &["config", "remote.origin.promisor", "true"]);
        }
        let _ = std::fs::remove_file(&seen);
        let activity = collect(&host, &work, Want::Fetch);
        assert!(activity.fetch.ok, "{:?}", activity.fetch);
        let all = std::fs::read_to_string(&seen).unwrap();
        let reads: Vec<bool> = all
            .lines()
            .filter(|l| l.contains("/report-copies/") && l.contains(" for-each-ref "))
            .map(|l| l.split('|').nth(1) == Some(""))
            .collect();
        assert!(!reads.is_empty(), "{all}");
        assert!(
            reads.iter().all(|&none| none == partial),
            "{partial}: {all}"
        );
    }
}

/// The repositories in the copies' folder `folder`, sorted: the copies and the empty one.
#[cfg(unix)]
fn repositories_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| Path::new(name).extension().is_some_and(|e| e == "git"))
        .collect();
    names.sort();
    names
}

/// A copy stays for the next report, private, with nothing of the user's login or settings in it, and
/// goes when its repository is no longer listed or picked.
#[cfg(unix)]
#[test]
fn char_repo_collect_copies_are_kept_for_listed_and_picked_repos_only() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new("kept");
    let listed = with_origin(&t);
    let other = Tmp::new("kept-other");
    let picked = with_origin(&other);
    let host = Fake {
        tracked: vec![listed.clone()].into(),
        ..Fake::default()
    };
    host.global("[http]\n\textraHeader = Authorization: Basic s3cret\n");
    let collector = ReportCollector::default();
    let run = |paths: &[&str]| {
        let picks: Vec<_> = paths.iter().map(|p| select(p, Want::Fetch)).collect();
        let acts = collector.collect_repo_activity(&host, &picks, WEEK);
        assert!(acts.iter().all(|a| a.fetch.ok), "{acts:?}");
    };
    run(&[&listed, &picked]);
    let copies = host.home().join("own/report-copies");
    let both = repositories_in(&copies);
    assert_eq!(both.len(), 2, "{both:?}");
    for copy in &both {
        let dir = copies.join(copy);
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        let config = std::fs::read_to_string(dir.join("config")).unwrap();
        assert!(
            !config.contains("s3cret") && !config.contains("url"),
            "{config}"
        );
    }
    run(&[&listed]);
    assert_eq!(repositories_in(&copies).len(), 1);
}

/// The picker and a report keep what they make in the copies' folder and nowhere else.
#[cfg(unix)]
#[test]
fn char_repo_collect_nothing_is_kept_in_the_home_folder() {
    let t = Tmp::new("data");
    let work = with_origin(&t);
    let data = t.path().join("data");
    let host = Fake {
        workspace: work.clone(),
        copies: Some(ReportCopies::new(Some(&data), &t.path().join("personal"))),
        ..Fake::default()
    };
    assert!(collect(&host, &work, Want::Fetch).fetch.ok);
    assert!(list_report_repos(&host)[0].last_active > 0);
    let left = repositories_in(&data.join("report-copies"));
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&"empty.git".to_owned()), "{left:?}");
    assert!(!host.home().join(".omp").exists());
    assert!(!t.path().join("personal").exists());
}

#[cfg(unix)]
#[test]
fn char_repo_collect_a_path_origin_is_not_fetched() {
    let t = Tmp::new("relative");
    let work = with_origin(&t);
    git(&work, &["config", "remote.origin.url", "../bare"]);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert_eq!(
        activity.fetch.reason.as_deref(),
        Some("only https and ssh addresses are fetched, without % in the login or host")
    );
    assert_eq!(activity.totals.commits, 1, "local history is still read");
}

/// Text after the host that can hold a login is neither shown nor fetched.
#[test]
fn char_repo_collect_an_address_with_a_login_after_its_host_is_not_shown_or_fetched() {
    let t = Tmp::new("after-host");
    let work = repo(&t, "work");
    commit(&work, "a", 1, "init", 0);
    git(&work, &["remote", "add", "origin", "x"]);
    let host = Fake {
        workspace: work.clone(),
        ..Fake::default()
    };
    for url in [
        "usr:pw-1@example.com/a.git",
        "usr:pw-1@example.com:a.git",
        "u@example.com:pw-1@x/a",
        "git@example.com:a/b?token=pw-1",
        "example.com:a/b#pw-1",
        "ssh://git@h/a?token=pw-1",
        "ssh://git@h/a#pw-1",
        "ssh://usr:12/pw-1@example.com/a",
        "https://usr:12/pw-1@example.com/a.git",
        "https://pw-1/x@example.com/a.git",
        "https://usr:12/a?pw-1@example.com/a.git",
        "http://usr:12/pw-1@example.com/a",
    ] {
        git(&work, &["config", "remote.origin.url", url]);
        let at = remote_address(url);
        assert_eq!(
            (at.shown.as_str(), at.address),
            ("(address not shown)", None),
            "{url}"
        );
        let activity = collect(&host, &work, Want::Both);
        assert!(!activity.fetch.ok, "{url}");
        let listed = list_report_repos(&host);
        let all = format!("{activity:?}{listed:?}{:?}", host.events.lock().unwrap());
        assert!(!all.contains("pw-1"), "{url}: {all}");
    }
    assert_eq!(host.read_home("ssh.log"), "");
}

#[cfg(unix)]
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
    git(&work, &["remote", "set-url", "origin", &address(&bare)]);
    let activity = collect(&Fake::default(), &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
    assert_eq!((activity.totals.commits, activity.totals.added), (1, 3));
    assert_eq!(activity.gaps, []);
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
    let host = Fake::default();
    host.global("[protocol \"ext\"]\n\tallow = always\n");
    let url = format!("ext::sh -c touch% {marker}");
    git(&work, &["config", "remote.origin.url", &url]);
    let activity = collect(&host, &work, Want::Fetch);
    assert!(!activity.fetch.ok);
    assert!(!Path::new(&marker).exists());
    // With the same settings an ordinary remote is fetched.
    let bare = s(&t.path().join("bare"));
    git(&work, &["config", "remote.origin.url", &address(&bare)]);
    let activity = collect(&host, &work, Want::Fetch);
    assert!(activity.fetch.ok, "{:?}", activity.fetch);
}

#[test]
fn ts_report_copy_the_login_of_an_insteadof_is_for_its_own_host() {
    for (part, address, other) in [
        (
            "https://u:p@example.com",
            "https://u:p@example.com:443/r",
            false,
        ),
        (
            "https://u:p@example.com:443/",
            "https://u:p@example.com/r",
            false,
        ),
        ("https://u:p@[::1]:8443/", "https://u:p@[::1]:8443/r", false),
        (
            "https://u:p@Example.com/",
            "https://u:p@example.com/r",
            false,
        ),
        ("https://example.com/", "https://example.com/r@1", false),
        ("https://", "https://me@example.com/r", false),
        (
            "https://u:p@example.com",
            "https://u:p@example.com:8443/r",
            true,
        ),
        ("https://u:p@example", "https://u:p@example.org/r", true),
        ("https://u:p", "https://u:p@example.org/r", true),
        ("https://u:8443", "https://u:8443@example.org/r", true),
        ("https://p", "https://p@example.org/r", true),
        (
            "https://u:p@example.com",
            "https://u:p@example.com@example.org/r",
            true,
        ),
    ] {
        assert_eq!(
            login_for_other_host(part, address),
            other,
            "{part} {address}"
        );
    }
}
