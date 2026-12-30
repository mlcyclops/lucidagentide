// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/report_host_git.test.ts` (`ts_report_host_git_`) and of the tests of
//! `desktop/report_copy.test.ts` about the collector and the picker (`ts_report_copy_`). The rest of
//! that file is in `ts_report_copy.rs`; `PORTING.md` names what is left. Real git on temp
//! repositories; the remote is served by a fake `ssh` (`common/report.rs`) or by the https server of
//! `native/fixtures/lucid-workspace/report_copy_server.ts` (needs `bun` and `openssl`).
#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;
#[path = "common/report.rs"]
mod report;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::Tmp;
use lucid_workspace::repo_activity::{
    AnnexOptions, EngineeringUpdate, GapKind, PrStatus, RepoActivity, fold_activity,
    render_repo_activity_annex,
};
use lucid_workspace::repo_collect::*;
use lucid_workspace::report_copy::ReportCopies;
use report::*;

const HISTORY: Want = Want::History;

fn annex(a: &RepoActivity) -> String {
    render_repo_activity_annex(std::slice::from_ref(a), AnnexOptions::default())
}

fn subjects<'a>(a: &'a RepoActivity, branch: &str) -> Vec<&'a str> {
    a.branches
        .iter()
        .find(|b| b.branch == branch)
        .map(|b| b.commits.iter().map(|c| c.subject.as_str()).collect())
        .unwrap_or_default()
}

fn output(dir: &str, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// A local repository with one commit.
fn local(t: &Tmp, name: &str) -> String {
    let dir = repo(t, name);
    commit(&dir, "a.txt", 1, "add a.txt", 0);
    dir
}

fn remove_object(dir: &str, id: &str) {
    let (folder, file) = id.split_at(2);
    std::fs::remove_file(Path::new(dir).join(".git/objects").join(folder).join(file)).unwrap();
}

/// `origin` gets one more commit on `main`.
fn advance(t: &Tmp) {
    let other = s(&t.path().join("pusher"));
    if !Path::new(&other).exists() {
        git(&s(t.path()), &["clone", "-q", "bare", "pusher"]);
        git(&other, &["config", "user.email", "o@t.test"]);
        git(&other, &["config", "user.name", "Other"]);
    }
    let n = output(&other, &["rev-list", "--count", "HEAD"]);
    commit(&other, &format!("n{n}.txt"), 1, "change on the remote", 0);
    git(&other, &["push", "-q", "origin", "main"]);
}

fn set_origin(dir: &str, url: &str) {
    git(dir, &["config", "remote.origin.url", url]);
}

fn mkfifo(path: &str) {
    let _ = std::fs::remove_file(path);
    let made = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(made.success(), "{path}");
}

/// A fake that leaves the choice of ssh command to the user's settings, with the fake `ssh` first
/// on `PATH`.
fn users_ssh() -> Fake {
    let mut host = Fake::default();
    let path = format!(
        "{}:{}",
        s(&host.home().join("bin")),
        std::env::var("PATH").unwrap()
    );
    host.extra = vec![("GIT_SSH_COMMAND", String::new()), ("PATH", path)];
    host
}

/// The https server of the TypeScript tests on `<t>/srv/w.git`: `/auth/` asks for u:pw-1, `/moved/`
/// redirects to a second server, which notes what reaches it in `<t>/asked.log`, and `/gone/` is not
/// there.
struct Https {
    server: Child,
    /// `https://127.0.0.1:<port>`.
    base: String,
    cert: String,
}

impl Https {
    fn start(t: &Tmp) -> Https {
        let bare = s(&t.path().join("srv/w.git"));
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "-q", "--bare", "-b", "main"]);
        git(&local(t, "seed"), &["push", "-q", &bare, "main"]);
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/lucid-workspace/report_copy_server.ts");
        let mut server = Command::new("bun")
            .arg(script)
            .arg(t.path())
            .env("HOME", t.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("bun is on PATH (CI installs it)");
        let mut ready = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        let port = ready.strip_prefix("READY ").expect("the server started");
        Https {
            server,
            base: format!("https://127.0.0.1:{}", port.trim()),
            cert: s(&t.path().join("cert.pem")),
        }
    }

    /// A host whose user trusts the server's certificate, with `more` in their global settings.
    fn host(&self, more: &str) -> Fake {
        let host = Fake::default();
        host.global(&format!("[http]\n\tsslCAInfo = {}\n{more}", self.cert));
        host
    }
}

impl Drop for Https {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

/// A repository with one commit whose `origin` is `url`.
fn origin_at(t: &Tmp, url: &str) -> String {
    let dir = local(t, "work");
    git(&dir, &["remote", "add", "origin", url]);
    dir
}

// ── report_host_git.test.ts ─────────────────────────────────────────────────────────────────────

#[test]
fn ts_report_host_git_a_fetch_emits_one_report_fetch_that_says_ok_no_fetch_emits_nothing() {
    let t = Tmp::new("rhg-audit");
    let work = with_origin(&t);
    advance(&t);
    let host = Fake::default();
    let a = collect(&host, &work, Want::Fetch);
    assert!(a.fetch.ok, "{:?}", a.fetch);
    let events = std::mem::take(&mut *host.events.lock().unwrap());
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].category, events[0].kind, events[0].decision),
        ("egress", "report_fetch", "allow")
    );
    assert!(events[0].reason.contains("ok"));
    collect(&host, &work, HISTORY);
    assert_eq!(*host.events.lock().unwrap(), []);
}

#[test]
fn ts_report_host_git_runs_no_repository_hook() {
    let t = Tmp::new("rhg-hook");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    script(
        &format!("{work}/.git/hooks/reference-transaction"),
        &format!("touch '{marker}'"),
    );
    advance(&t);
    assert!(collect(&Fake::default(), &work, Want::Fetch).fetch.ok);
    assert!(!Path::new(&marker).exists());
}

#[test]
fn ts_report_host_git_reads_the_fetched_branches_whatever_refspec_the_repository_sets() {
    let t = Tmp::new("rhg-refspec");
    let work = with_origin(&t);
    git(
        &work,
        &[
            "config",
            "--replace-all",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/x/*",
        ],
    );
    advance(&t);
    let a = collect(&Fake::default(), &work, Want::Fetch);
    assert!(a.fetch.ok, "{:?}", a.fetch);
    assert_eq!(output(&work, &["for-each-ref", "refs/heads/x"]), "");
    assert_eq!(subjects(&a, "origin/main")[0], "change on the remote");
}

/// Every entry under `dir` with its kind, mode and content.
fn snapshot(dir: &Path, under: &Path, out: &mut Vec<String>) {
    use std::os::unix::fs::PermissionsExt;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.strip_prefix(under).unwrap().display().to_string();
        let meta = path.symlink_metadata().unwrap();
        let mode = meta.permissions().mode();
        if meta.is_symlink() {
            let to = std::fs::read_link(&path).unwrap();
            out.push(format!("{name} link {}", to.display()));
        } else if meta.is_dir() {
            out.push(format!("{name} dir {mode:o}"));
            snapshot(&path, under, out);
        } else {
            out.push(format!(
                "{name} file {mode:o} {:?}",
                std::fs::read(&path).unwrap()
            ));
        }
    }
}

#[test]
fn ts_report_host_git_leaves_the_whole_git_folder_byte_for_byte_as_it_was() {
    let t = Tmp::new("rhg-bytes");
    let work = with_origin(&t);
    git(&work, &["branch", "feature"]);
    git(&work, &["tag", "v1"]);
    git(&work, &["checkout", "-q", "--detach"]);
    for (key, value) in [
        ("remote.origin.fetch", "+refs/heads/*:refs/heads/*"),
        ("fetch.writeCommitGraph", "true"),
        ("gc.auto", "1"),
    ] {
        git(&work, &["config", "--replace-all", key, value]);
    }
    let dot_git = Path::new(&work).join(".git");
    std::os::unix::fs::symlink(t.path().join("outside"), dot_git.join("info/outside-link"))
        .unwrap();
    git(&work, &["pack-refs", "--all"]);
    advance(&t);
    let take = || {
        let mut all = Vec::new();
        snapshot(&dot_git, &dot_git, &mut all);
        all.sort();
        all
    };
    let before = take();
    let a = collect(&Fake::default(), &work, Want::Fetch);
    assert_eq!(take(), before);
    assert!(a.fetch.ok, "{:?}", a.fetch);
    assert_eq!(subjects(&a, "origin/main")[0], "change on the remote");
}

#[test]
fn ts_report_host_git_a_helper_address_is_never_fetched() {
    let t = Tmp::new("rhg-helper");
    let work = with_origin(&t);
    let marker = s(&t.path().join("ran"));
    let host = users_ssh();
    script(
        &s(&host.home().join("bin/git-remote-probe")),
        &format!("touch '{marker}'; exit 1"),
    );
    set_origin(&work, "probe::https://example.com/r.git");
    let a = collect(&host, &work, Want::Fetch);
    assert!(!a.fetch.ok);
    assert!(!Path::new(&marker).exists());
}

#[test]
fn ts_report_host_git_a_branch_that_cannot_be_read_is_reported_with_its_name() {
    let t = Tmp::new("rhg-broken");
    let work = local(&t, "work");
    git(&work, &["checkout", "-q", "-b", "side"]);
    commit(&work, "s.txt", 1, "on side", 0);
    let tip = output(&work, &["rev-parse", "HEAD"]);
    git(&work, &["checkout", "-q", "main"]);
    remove_object(&work, &tip);
    let text = annex(&collect(&Fake::default(), &work, HISTORY)).to_lowercase();
    assert!(text.contains("could not read"), "{text}");
    assert!(text.contains("side"), "{text}");
}

#[test]
fn ts_report_host_git_a_folder_whose_git_is_empty_is_not_answered_for_by_the_one_around_it() {
    let t = Tmp::new("rhg-empty");
    let outer = local(&t, "outer");
    let inner = Path::new(&outer).join("inner");
    std::fs::create_dir_all(inner.join(".git")).unwrap();
    let a = collect(&Fake::default(), &s(&inner), HISTORY);
    assert!(a.branches.is_empty(), "{a:?}");
}

#[test]
fn ts_report_host_git_origin_user_info_never_reaches_activity_report_events_or_picker() {
    let t = Tmp::new("rhg-user");
    let server = Https::start(&t);
    let at = server.base.strip_prefix("https://").unwrap();
    let work = origin_at(&t, &format!("https://u:tok-123@{at}/w.git"));
    let host = Fake {
        workspace: work.clone(),
        ..server.host("")
    };
    let a = collect(&host, &work, Want::Fetch);
    assert!(a.fetch.ok, "{:?}", a.fetch);
    assert_eq!(a.host, "127.0.0.1");
    let listed = list_report_repos(&host);
    assert_eq!(listed[0].host, "127.0.0.1");
    assert!(!listed[0].remote_url.contains('@'));
    let all = format!(
        "{a:?}{}{:?}{listed:?}",
        annex(&a),
        host.events.lock().unwrap()
    );
    assert!(!all.contains("tok-123"), "{all}");
}

#[test]
fn ts_report_host_git_a_repository_whose_settings_are_not_read_is_named_and_the_others_covered() {
    let t = Tmp::new("rhg-refused");
    let refused = local(&t, "refused");
    let marker = s(&t.path().join("ran"));
    let gpg = s(&t.path().join("gpg"));
    script(&gpg, &format!("touch '{marker}'; exit 1"));
    git(&refused, &["config", "log.showSignature", "true"]);
    git(&refused, &["config", "gpg.program", &gpg]);
    let plain = local(&t, "plain");
    let acts = ReportCollector::default().collect_repo_activity(
        &Fake::default(),
        &[select(&refused, HISTORY), select(&plain, HISTORY)],
        WEEK,
    );
    assert!(!Path::new(&marker).exists());
    let text = render_repo_activity_annex(&acts, AnnexOptions::default()).to_lowercase();
    assert!(
        text.contains("not read: its git settings name log.showsignature"),
        "{text}"
    );
    assert_eq!(subjects(&acts[1], "main"), ["add a.txt"]);
}

#[test]
fn ts_report_host_git_a_branch_called_like_an_option_is_read_as_a_branch() {
    let t = Tmp::new("rhg-option");
    let work = local(&t, "work");
    git(&work, &["update-ref", "refs/heads/--output=x", "HEAD"]);
    git(&work, &["checkout", "-q", "--detach"]);
    git(&work, &["branch", "-q", "-D", "main"]);
    let a = collect(&Fake::default(), &work, HISTORY);
    assert!(!Path::new(&work).join("x").exists());
    assert!(!std::env::temp_dir().join("x").is_file());
    assert_eq!(subjects(&a, "--output=x"), ["add a.txt"]);
}

#[test]
fn ts_report_host_git_gh_runs_in_a_neutral_folder_on_the_parsed_origin() {
    let t = Tmp::new("rhg-gh");
    let work = local(&t, "work");
    git(
        &work,
        &[
            "remote",
            "add",
            "origin",
            "https://u:tok-9@github.com/acme/widgets.git",
        ],
    );
    let log = s(&t.path().join("gh.log"));
    let gh = fake_gh(
        &t,
        &format!("echo \"$PWD|$*\" >> '{log}'; [ \"$1\" = pr ] && echo '[]'; exit 0"),
    );
    let host = Fake {
        gh: Some(gh),
        ..Fake::default()
    };
    assert_eq!(collect(&host, &work, Want::Prs).pr_status, PrStatus::Ok);
    let all = t.read("gh.log");
    let calls: Vec<&str> = all.lines().filter(|l| l.contains("|pr ")).collect();
    assert_eq!(calls.len(), 2);
    for line in calls {
        let (cwd, args) = line.split_once('|').unwrap();
        assert!(!cwd.starts_with(&work), "{cwd}");
        assert!(args.contains(" -R github.com/acme/widgets "), "{args}");
        assert!(!args.contains("tok-9"), "{args}");
    }
}

#[test]
fn ts_report_host_git_fetch_over_ssh_uses_ssh_in_batch_mode_on_the_origins_host() {
    let t = Tmp::new("rhg-ssh");
    let work = local(&t, "work");
    git(
        &work,
        &[
            "remote",
            "add",
            "origin",
            "ssh://git@127.0.0.1:2222/acme/widget.git",
        ],
    );
    let host = users_ssh();
    script(
        &s(&host.home().join("bin/ssh")),
        "printf '%s\\n' \"$*\" >> \"$HOME/ssh.log\"; exit 255",
    );
    assert!(!collect(&host, &work, Want::Fetch).fetch.ok);
    let calls = host.read_home("ssh.log");
    assert_ne!(calls, "");
    for call in calls.lines() {
        assert!(
            call.contains("BatchMode=yes") && call.contains("127.0.0.1"),
            "{call}"
        );
    }
}

// ── report_copy.test.ts ─────────────────────────────────────────────────────────────────────────

#[test]
fn ts_report_copy_is_not_made_through_a_link() {
    let t = Tmp::new("copy-link");
    let work = with_origin(&t);
    let outside = t.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("config"), "mine\n").unwrap();
    let data = t.path().join("data");
    std::fs::create_dir(&data).unwrap();
    std::os::unix::fs::symlink(&outside, data.join("report-copies")).unwrap();
    let host = Fake {
        workspace: work.clone(),
        copies: Some(ReportCopies::new(Some(&data), &t.path().join("personal"))),
        ..Fake::default()
    };
    let a = collect(&host, &work, Want::Fetch);
    assert_eq!(
        a.fetch.reason.as_deref(),
        Some("LUCID could not keep its copy: report-copies is a link, not a folder")
    );
    assert_ne!(subjects(&a, "main"), Vec::<String>::new());
    assert_eq!(list_report_repos(&host)[0].path, work);
    // Asked for and failed, so it is audited as a failed fetch.
    assert!(
        host.events.lock().unwrap()[0].reason.ends_with("(failed)"),
        "{:?}",
        host.events
    );
    let kept: Vec<_> = std::fs::read_dir(&outside).unwrap().collect();
    assert_eq!(kept.len(), 1);
}

#[test]
fn ts_report_copy_one_branchs_log_the_branch_and_reason_are_named_the_others_listed() {
    let t = Tmp::new("copy-log");
    let dir = local(&t, "work");
    let first = output(&dir, &["rev-parse", "HEAD"]);
    git(&dir, &["checkout", "-q", "-b", "topic"]);
    commit(&dir, "t.txt", 1, "add t.txt", 0);
    git(&dir, &["checkout", "-q", "--orphan", "other"]);
    commit(&dir, "o.txt", 1, "add o.txt", 0);
    git(&dir, &["update-ref", "-d", "refs/heads/main"]);
    remove_object(&dir, &first);
    let a = collect(&Fake::default(), &dir, HISTORY);
    let kinds: Vec<GapKind> = a.gaps.iter().map(|g| g.what).collect();
    assert_eq!(kinds, [GapKind::Log], "{a:?}");
    let text = annex(&a);
    assert!(
        text.contains("_Could not read the log of topic: "),
        "{text}"
    );
    assert!(text.contains("add o.txt"), "{text}");
    let update = fold_activity(&EngineeringUpdate::default(), &[a], 7, 12);
    let line = &update.activity.unwrap()[0];
    assert!(
        line.gap
            .as_deref()
            .unwrap()
            .starts_with("the log of topic: ")
    );
}

#[test]
fn ts_report_copy_the_only_branch_is_named_and_the_repository_not_reported_empty() {
    let t = Tmp::new("copy-only");
    let dir = local(&t, "work");
    remove_object(&dir, &output(&dir, &["rev-parse", "HEAD"]));
    let text = annex(&collect(&Fake::default(), &dir, HISTORY));
    assert!(text.contains("_Could not read the branch main: "), "{text}");
    assert!(!text.contains("No recent commits"), "{text}");
}

#[test]
fn ts_report_copy_the_diff_no_line_totals_are_claimed() {
    let t = Tmp::new("copy-diff");
    let dir = local(&t, "work");
    remove_object(&dir, &output(&dir, &["rev-parse", "HEAD^{tree}"]));
    let a = collect(&Fake::default(), &dir, HISTORY);
    let kinds: Vec<GapKind> = a.gaps.iter().map(|g| g.what).collect();
    assert_eq!(kinds, [GapKind::Diff], "{a:?}");
    let text = annex(&a);
    assert!(text.contains("_Could not read the line totals: "), "{text}");
    assert!(!text.contains("+0 / -0"), "{text}");
    assert!(text.contains("add a.txt"), "{text}");
}

#[test]
fn ts_report_copy_ghs_answer_that_is_not_a_list_is_an_error() {
    let t = Tmp::new("copy-gh");
    let dir = local(&t, "work");
    git(
        &dir,
        &["remote", "add", "origin", "git@github.com:acme/widgets.git"],
    );
    let gh = fake_gh(&t, "[ \"$1\" = pr ] && echo 'not a list'; exit 0");
    let host = Fake {
        gh: Some(gh),
        ..Fake::default()
    };
    let a = collect(&host, &dir, Want::Prs);
    assert_eq!(a.pr_status, PrStatus::Error);
    assert!(!annex(&a).contains("No open or recently-merged"));
}

#[test]
fn ts_report_copy_a_repository_with_no_commit_yet_is_empty_with_nothing_unread() {
    let t = Tmp::new("copy-unborn");
    let dir = repo(&t, "unborn");
    let a = collect(&Fake::default(), &dir, HISTORY);
    assert_eq!((a.not_read, a.gaps), (None, Vec::new()));
}

#[test]
fn ts_report_copy_the_brief_names_a_repository_whose_settings_are_not_read() {
    let t = Tmp::new("copy-brief");
    let dir = local(&t, "work");
    git(&dir, &["config", "core.pager", "cat"]);
    let a = collect(&Fake::default(), &dir, HISTORY);
    let update = fold_activity(&EngineeringUpdate::default(), &[a], 7, 12);
    assert_eq!(
        update.activity.unwrap()[0].not_read.as_deref(),
        Some("its git settings name core.pager")
    );
}

#[test]
fn ts_report_copy_the_picker_dates_every_kind_of_repository_as_git_does() {
    let t = Tmp::new("copy-picker");
    let plain = local(&t, "plain");
    let packed = local(&t, "packed");
    git(&packed, &["pack-refs", "--all"]);
    let remote_only = with_origin(&t);
    git(&remote_only, &["checkout", "-q", "--detach"]);
    git(&remote_only, &["branch", "-q", "-D", "main"]);
    let tree = s(&t.path().join("tree"));
    git(&plain, &["worktree", "add", "-q", "-b", "wt", &tree]);
    commit(&tree, "w.txt", 1, "add w", 1);
    let refused = local(&t, "refused");
    git(&refused, &["config", "core.pager", "cat"]);
    let sha256 = s(&t.path().join("sha256"));
    std::fs::create_dir(&sha256).unwrap();
    git(
        &sha256,
        &["init", "-q", "-b", "main", "--object-format=sha256"],
    );
    git(&sha256, &["config", "user.email", "t@t.test"]);
    git(&sha256, &["config", "user.name", "Test"]);
    commit(&sha256, "s.txt", 1, "add s", 0);
    let repos = vec![plain, packed, remote_only, tree, refused, sha256];
    let host = Fake {
        recent: repos.clone(),
        ..Fake::default()
    };
    let listed = list_report_repos(&host);
    for dir in &repos {
        let newest = output(
            dir,
            &[
                "for-each-ref",
                "--sort=-committerdate",
                "--count=1",
                "--format=%(committerdate:unix)",
                "refs/heads",
                "refs/remotes",
            ],
        );
        let got = listed
            .iter()
            .find(|l| &l.path == dir)
            .map(|l| l.last_active);
        assert_eq!(got, newest.parse().ok(), "{dir}");
    }
}

#[test]
fn ts_report_copy_the_picker_applies_the_users_insteadof_not_the_repositorys() {
    let t = Tmp::new("copy-alias");
    let dir = local(&t, "work");
    git(&dir, &["remote", "add", "origin", "work:acme/widgets.git"]);
    git(
        &dir,
        &["config", "url.https://example.org/.insteadOf", "work:"],
    );
    let host = Fake {
        workspace: dir,
        ..Fake::default()
    };
    host.global("[url \"https://github.com/\"]\n\tinsteadOf = work:\n");
    assert_eq!(
        list_report_repos(&host)[0].remote_url,
        "https://github.com/acme/widgets.git"
    );
}

#[test]
fn ts_report_copy_a_reason_names_a_setting_without_its_middle_part() {
    let t = Tmp::new("copy-middle");
    let dir = local(&t, "work");
    git(
        &dir,
        &[
            "config",
            "url.https://u:tok-31@example.com/.insteadOf",
            "https://example.com/",
        ],
    );
    let a = collect(&Fake::default(), &dir, Want::Fetch);
    assert_eq!(
        a.not_read.as_deref(),
        Some("its git settings name url.<...>.insteadof")
    );
    assert!(!format!("{a:?}").contains("tok-31"));
}

#[test]
fn ts_report_copy_a_reason_carries_the_shown_address_never_query_or_user_info() {
    let t = Tmp::new("copy-shown");
    let server = Https::start(&t);
    let at = server.base.strip_prefix("https://").unwrap();
    let dir = origin_at(&t, &format!("https://u:tok-32@{at}/gone/r.git?key='tok-33"));
    let a = collect(&server.host(""), &dir, Want::Fetch);
    assert!(!a.fetch.ok);
    let reason = a.fetch.reason.as_deref().unwrap();
    assert!(
        reason.contains(&format!("{}/gone/r.git", server.base)),
        "{reason}"
    );
    let all = format!("{a:?}");
    assert!(!all.contains("tok-32") && !all.contains("tok-33"), "{all}");
}

#[test]
fn ts_report_copy_a_reason_is_what_ssh_said_not_its_closing_advice() {
    let t = Tmp::new("copy-said");
    let dir = local(&t, "work");
    git(
        &dir,
        &["remote", "add", "origin", "git@example.com:acme/w.git"],
    );
    let host = users_ssh();
    script(
        &s(&host.home().join("bin/ssh")),
        "echo 'git@example.com: Permission denied (publickey).' >&2; exit 255",
    );
    let a = collect(&host, &dir, Want::Fetch);
    assert_eq!(
        a.fetch.reason.as_deref(),
        Some("example.com: Permission denied (publickey).")
    );
}

#[test]
fn ts_report_copy_a_reason_says_that_an_address_redirects_and_the_other_is_not_asked() {
    let t = Tmp::new("copy-moved");
    let server = Https::start(&t);
    let dir = origin_at(&t, &format!("{}/moved/w.git", server.base));
    let a = collect(&server.host(""), &dir, Want::Fetch);
    assert_eq!(
        a.fetch.reason.as_deref(),
        Some("the address redirects to another one, which LUCID does not follow")
    );
    assert!(!t.exists("asked.log"), "the other address was asked");
}

#[test]
fn ts_report_copy_a_pipe_in_one_repository_keeps_neither_picker_nor_other_entries() {
    let t = Tmp::new("copy-pipe");
    let repos: Vec<String> = ["plain", "config", "packed"]
        .iter()
        .map(|name| local(&t, name))
        .collect();
    mkfifo(&format!("{}/.git/config", repos[1]));
    mkfifo(&format!("{}/.git/packed-refs", repos[2]));
    let host = Fake {
        recent: repos,
        ..Fake::default()
    };
    let started = Instant::now();
    let dated: Vec<bool> = list_report_repos(&host)
        .iter()
        .map(|l| l.last_active > 0)
        .collect();
    // A difference: unreadable ref files give no date, where the TypeScript dates the loose ones.
    assert_eq!(dated, [true, false, false]);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn ts_report_copy_an_address_of_theirs_for_this_folder_is_the_one_shown_and_fetched() {
    let t = Tmp::new("copy-theirs");
    let work = with_origin(&t);
    let root = s(t.path());
    set_origin(&work, "work:bare");
    t.write(
        "inc",
        &format!("[url \"{}/\"]\n\tinsteadOf = work:\n", address(&root)),
    );
    let host = Fake::default();
    // git compares with the real path: the temporary folder of a Mac is reached through a link.
    let real = s(&std::fs::canonicalize(&work).unwrap());
    host.global(&format!(
        "[includeIf \"gitdir:{real}/\"]\n\tpath = {root}/inc\n"
    ));
    let a = collect(&host, &work, Want::Fetch);
    assert_eq!(
        (a.fetch.ok, a.remote_url),
        (true, format!("ssh://example.invalid{root}/bare"))
    );
}

#[test]
fn ts_report_copy_no_answer_about_the_users_settings_fetches_nothing() {
    let t = Tmp::new("copy-no-settings");
    let work = with_origin(&t);
    advance(&t);
    let git = s(&t.path().join("git-wrapper"));
    let real = s(&git_path().unwrap());
    script(
        &git,
        &format!("case \"$*\" in *--show-scope*) exit 1;; esac\nexec '{real}' \"$@\""),
    );
    let host = Fake {
        git: Some(PathBuf::from(git)),
        ..Fake::default()
    };
    let a = collect(&host, &work, Want::Fetch);
    assert!(!a.fetch.ok);
    assert_eq!(
        a.fetch.reason.as_deref(),
        Some("not fetched: git gave no answer about your own git settings")
    );
    // Nothing reached the origin.
    assert_eq!(host.read_home("ssh.log"), "");
}

#[test]
fn ts_report_copy_an_insteadof_that_adds_a_login_is_used_for_its_own_host_only() {
    let t = Tmp::new("copy-login");
    let server = Https::start(&t);
    let at = server.base.strip_prefix("https://").unwrap();
    let guarded = format!("{}/auth/w.git", server.base);
    let dir = origin_at(&t, &guarded);
    let alias = |to: &str| format!("[url \"https://u:pw-1@{to}\"]\n\tinsteadOf = https://{to}\n");
    let a = collect(&server.host(&alias(at)), &dir, Want::Fetch);
    assert_eq!((a.fetch.ok, a.fetch.reason), (true, None));
    assert_eq!(a.remote_url, guarded);
    let half = "[url \"https://u:pw-1\"]\n\tinsteadOf = https://me\n".to_owned();
    for (text, origin) in [
        (alias("127.0.0"), guarded.clone()),
        (alias("127.0.0.1"), guarded.clone()),
        (alias(""), guarded.clone()),
        (half, format!("https://me@{at}/auth/w.git")),
    ] {
        git(&dir, &["remote", "set-url", "origin", &origin]);
        let a = collect(&server.host(&text), &dir, Want::Fetch);
        assert_eq!(
            a.fetch.reason.as_deref(),
            Some("the login your insteadOf setting adds is not for this host"),
            "{text}"
        );
        assert_eq!(a.remote_url, guarded);
        assert!(!format!("{a:?}").contains("pw-1"));
    }
}

#[test]
fn ts_report_copy_a_file_named_head_does_not_hide_the_line_totals() {
    let t = Tmp::new("copy-head");
    let dir = local(&t, "work");
    commit(&dir, "HEAD", 1, "add HEAD", 0);
    let a = collect(&Fake::default(), &dir, HISTORY);
    assert_eq!((a.gaps.len(), a.totals.files), (0, 2));
}

#[test]
fn char_report_git_provider_names_that_cannot_be_read_run_no_git() {
    let t = Tmp::new("names");
    let dir = local(&t, "work");
    let marker: PathBuf = t.path().join("ran");
    let git = s(&t.path().join("git-wrapper"));
    script(&git, &format!("touch '{}'; exit 1", s(&marker)));
    let host = Fake {
        git: Some(PathBuf::from(git)),
        names: Some(Err("settings unreadable".to_owned())),
        ..Fake::default()
    };
    let a = collect(&host, &dir, Want::Both);
    assert!(a.not_read.is_some(), "{a:?}");
    assert!(!marker.exists());
}
