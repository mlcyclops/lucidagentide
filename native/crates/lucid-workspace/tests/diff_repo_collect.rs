// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The collector beside the original `desktop/repo_collect.ts` (`bun` live with
//! `native/fixtures/lucid-workspace/repo_collect_ts.ts`) over one set of generated repositories, with
//! a fake `ssh` as their remote and a stand-in `gh`: the same activities, audit events and picker, and
//! `gh` run in the same folder with the same arguments.
//! Each side keeps its report copies in a folder of its own.
#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;
#[path = "common/report.rs"]
mod report;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Tmp, jeq};
use lucid_workspace::repo_collect::*;
use report::*;
use serde_json::{Value, json};

/// `SplitMix64`, so every run makes the same repositories.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((z ^ (z >> 31)) % u64::try_from(n).unwrap()).unwrap()
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

const SUBJECTS: [&str; 9] = [
    "fix the totals",
    "a|b and <b>bold</b>",
    "![picture](http://example.com/p.png)",
    "`tick` and ```fence",
    "Merge pull request #3 from a/b",
    "caf\u{e9} \u{1f600}",
    "P-SHARE.RELAY1: a thing",
    "  padded  ",
    "a long subject that goes on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on and on",
];
const AUTHORS: [&str; 4] = ["Ada", "Grace H.", "x|y", "[link](z)"];
/// Days before now, none near the start of a 7, 14 or 30 day period.
const AGES: [u64; 10] = [0, 1, 2, 3, 5, 10, 12, 20, 25, 40];

struct World {
    t: Tmp,
    rng: Rng,
    files: usize,
}

impl World {
    /// Commits on the checked-out branch of `dir`, by random authors on random days.
    fn history(&mut self, dir: &str, commits: usize) {
        for _ in 0..commits {
            self.files += 1;
            let author = self.rng.pick(&AUTHORS);
            git(dir, &["config", "user.name", author]);
            let subject = format!("{} {}", self.rng.pick(&SUBJECTS), self.files);
            let file = format!("f{}.txt", self.rng.below(5));
            let lines = 1 + self.rng.below(30);
            let age = AGES[self.rng.below(AGES.len())];
            commit(dir, &file, lines + self.files, &subject, age);
        }
    }

    /// A repository with a few branches.
    fn local(&mut self, name: &str, branches: usize) -> String {
        let dir = repo(&self.t, name);
        self.history(&dir, 1);
        let commits = self.rng.below(3);
        self.history(&dir, commits);
        for n in 0..branches {
            git(
                &dir,
                &["checkout", "-q", "-b", &format!("topic/{n}"), "main"],
            );
            let commits = 1 + self.rng.below(2);
            self.history(&dir, commits);
        }
        git(&dir, &["checkout", "-q", "main"]);
        dir
    }

    /// The bare repository gets commits on `main` and on a branch nobody has fetched.
    fn advance(&mut self, bare: &Path) {
        self.files += 1;
        let name = format!("pusher-{}", self.files);
        git(&s(self.t.path()), &["clone", "-q", &s(bare), &name]);
        let dir = s(&self.t.path().join(name));
        git(&dir, &["config", "user.email", "o@t.test"]);
        self.history(&dir, 2);
        let topic = format!("HEAD:refs/heads/new/{}", self.files);
        git(&dir, &["push", "-q", "origin", "HEAD:main", &topic]);
    }
}

fn remove_object(dir: &str, rev: &str) {
    let out = Command::new("git")
        .args(["rev-parse", rev])
        .current_dir(dir)
        .output()
        .unwrap();
    let id = String::from_utf8(out.stdout).unwrap();
    let (folder, file) = id.trim().split_at(2);
    std::fs::remove_file(Path::new(dir).join(".git/objects").join(folder).join(file)).unwrap();
}

/// A bare repository at `bare` holding what `dir` has, set as its `origin` by `url`, with the
/// remote-tracking branches a fetch would have left.
fn serve(dir: &str, bare: &Path, url: &str) {
    let bare = s(bare);
    std::fs::create_dir_all(&bare).unwrap();
    git(&bare, &["init", "-q", "--bare", "-b", "main"]);
    git(dir, &["remote", "add", "origin", &bare]);
    git(dir, &["push", "-q", "origin", "refs/heads/*:refs/heads/*"]);
    git(dir, &["fetch", "-q", "origin"]);
    git(dir, &["remote", "set-url", "origin", url]);
}

/// The stand-in `gh`, after the line that notes its folder and arguments.
const GH: &str = r#"case "$*" in "auth status") exit 0 ;; esac
case "$*" in
  *"-R github.com/acme/broken"*) echo 'not a list' ;;
  *"--state open"*) echo '[{"number":7,"title":"Add <b>x</b> | ![i](http://e)","author":{"login":"ada"},"state":"OPEN","url":"https://github.com/acme/widgets/pull/7","updatedAt":"2026-07-05T09:00:00Z","mergedAt":null},{"number":0,"title":"dropped"}]' ;;
  *) echo '[{"number":6,"title":"P-SHARE.RELAY1: merged","author":{"login":"grace"},"state":"MERGED","url":"https://github.com/acme/widgets/pull/6","updatedAt":"2026-07-04T09:00:00Z","mergedAt":"2026-07-03T09:00:00Z"}]' ;;
esac"#;

/// The repositories of the report, and the bare ones a later round advances.
fn repositories(w: &mut World, home: &Path) -> (Vec<String>, Vec<PathBuf>) {
    let srv = w.t.path().join("srv");
    let mut repos = vec![w.local("plain", 3)];
    let mut served = Vec::new();

    // Ahead of, behind and beside its origin, with more branches than a report lists.
    for (name, branches) in [("synced", 11), ("small", 2)] {
        let dir = w.local(name, branches);
        let bare = srv.join(name);
        serve(&dir, &bare, &address(&s(&bare)));
        w.history(&dir, 1);
        w.advance(&bare);
        git(&dir, &["tag", "v1"]);
        served.push(bare);
        repos.push(dir);
    }
    let dir = w.local("alias", 1);
    let bare = srv.join("alias");
    serve(&dir, &bare, "work:alias");
    served.push(bare);
    git(&dir, &["checkout", "-q", "--detach"]);
    repos.push(dir);

    for (name, url) in [
        ("widgets", "git@github.com:acme/widgets.git"),
        ("broken", "git@github.com:acme/broken.git"),
    ] {
        let dir = w.local(name, 1);
        let bare = home.join("acme").join(format!("{name}.git"));
        if name == "widgets" {
            serve(&dir, &bare, url);
            served.push(bare);
        } else {
            git(&dir, &["remote", "add", "origin", url]);
        }
        repos.push(dir);
    }
    // GitHub's other names for itself, and names `gh` is not asked about.
    for (name, url) in [
        ("over-443", "git@ssh.github.com:acme/widgets.git".to_owned()),
        ("www", "git@www.github.com:acme/widgets.git".to_owned()),
        ("odd-repo", "git@github.com:acme/wid~gets.git".to_owned()),
        ("odd-owner", "git@github.com:ac~me/widgets.git".to_owned()),
        ("gone", address(&s(&srv.join("missing")))),
        ("path", "../srv/small".to_owned()),
        ("login", "https://example.org/a/b.git".to_owned()),
        ("helper", "probe::x".to_owned()),
    ] {
        let dir = w.local(name, 1);
        git(&dir, &["remote", "add", "origin", &url]);
        repos.push(dir);
    }

    let refused = w.local("refused", 0);
    git(&refused, &["config", "core.pager", "cat"]);
    repos.push(refused);

    // Branches whose newest commit is missing, more than are named one by one.
    let lost = w.local("lost", 10);
    for n in 0..10 {
        remove_object(&lost, &format!("topic/{n}"));
    }
    repos.push(lost);
    let tree = w.local("tree", 0);
    remove_object(&tree, "HEAD^{tree}");
    repos.push(tree);
    // The only branch has a parent that is missing: its log cannot be read.
    let parent = repo(&w.t, "parent");
    commit(&parent, "a", 1, "first", 1);
    commit(&parent, "b", 1, "second", 0);
    remove_object(&parent, "HEAD~1");
    repos.push(parent);

    let empty = w.t.path().join("empty-git");
    std::fs::create_dir_all(empty.join(".git")).unwrap();
    repos.push(s(&empty));
    repos.push(repo(&w.t, "unborn"));
    let folder = w.t.path().join("folder");
    std::fs::create_dir(&folder).unwrap();
    repos.push(s(&folder));

    let sha256 = s(&w.t.path().join("sha256"));
    std::fs::create_dir(&sha256).unwrap();
    let init = ["init", "-q", "-b", "main", "--object-format=sha256"];
    git(&sha256, &init);
    git(&sha256, &["config", "user.email", "t@t.test"]);
    w.history(&sha256, 3);
    let bare = s(&srv.join("sha256"));
    std::fs::create_dir(&bare).unwrap();
    git(&bare, &[&init[..], &["--bare"]].concat());
    git(&sha256, &["remote", "add", "origin", &bare]);
    git(&sha256, &["push", "-q", "origin", "main"]);
    git(&sha256, &["remote", "set-url", "origin", &address(&bare)]);
    repos.push(sha256);
    (repos, served)
}

/// What the TypeScript engine gives, in its own process: the environment is the Rust host's.
fn theirs(host: &Fake, root: &Path, selection: &[RepoSelection], options: CollectOptions) -> Value {
    let picks: Vec<Value> = selection
        .iter()
        .map(|pick| {
            let mut v = json!({ "path": pick.path });
            if let Some(fetch) = pick.fetch {
                v["fetch"] = json!(fetch);
            }
            if let Some(prs) = pick.prs {
                v["prs"] = json!(prs);
            }
            v
        })
        .collect();
    let request = json!({
        "selection": picks,
        "options": { "fetch": options.fetch, "prs": options.prs, "sinceDays": options.since_days },
    });
    let env = host.env();
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/lucid-workspace/repo_collect_ts.ts");
    let mut command = Command::new("bun");
    // `gh auth status` of the TypeScript runs where its process is.
    command.env_clear().current_dir(std::env::temp_dir());
    for name in ["HOME", "GIT_SSH_COMMAND", "GIT_CONFIG_NOSYSTEM", "TMPDIR"] {
        if let Some(value) = env.get(name) {
            command.env(name, value);
        }
    }
    let path = format!("{}:{}", s(&root.join("bin")), env["PATH"]);
    let out = command
        .env("PATH", path)
        .env("LUCID_GUI_SETTINGS_FILE", root.join("gui.json"))
        .env("LUCID_PERSONAL_DIR", root.join("ts-data"))
        .arg(script)
        .arg(request.to_string())
        .output()
        .expect("bun is on PATH (CI installs it)");
    let text = String::from_utf8_lossy(&out.stdout);
    let result = text
        .lines()
        .find_map(|line| line.strip_prefix("RESULT "))
        .unwrap_or_else(|| panic!("no result: {}", String::from_utf8_lossy(&out.stderr)));
    serde_json::from_str(result).unwrap()
}

/// The values of `list` one by one, so a difference names its repository.
fn same(what: &str, round: usize, ours: &Value, theirs: &Value) {
    let (ours, theirs) = (ours.as_array().unwrap(), theirs.as_array().unwrap());
    for (mine, original) in ours.iter().zip(theirs) {
        assert!(
            jeq(mine, original),
            "round {round}, {what}\nTypeScript: {original}\nRust:       {mine}"
        );
    }
    assert_eq!(ours.len(), theirs.len(), "round {round}, {what}");
}

/// The report's picks: every repository and one folder that is gone, after the first round with the
/// report's `fetch` and `prs` overridden for some.
fn picks(rng: &mut Rng, repos: &[String], gone: &String, round: usize) -> Vec<RepoSelection> {
    let mut own = || match rng.below(6) {
        _ if round == 0 => None,
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    repos
        .iter()
        .chain([gone])
        .map(|path| RepoSelection {
            path: path.clone(),
            fetch: own(),
            prs: own(),
        })
        .collect()
}

/// The repositories reach what is compared.
fn reaches_what_is_compared(seen: &str) {
    for part in [
        r#""fetch":{"ok":true}"#,
        "does not appear to be a git repository",
        "no remote configured",
        "the login your insteadOf setting adds is not for this host",
        "only https and ssh addresses are fetched",
        r#""notRead":"its git settings name core.pager""#,
        r#""notRead":"not a git repository""#,
        "its newest commit is missing",
        "more branches: their newest commits are missing",
        "the log of main: ",
        "the line totals: ",
        r#""prStatus":"ok""#,
        r#""prStatus":"error""#,
        r#""prStatus":"skipped-nonhub""#,
        "report: git fetch example.invalid (ok)",
        "report: gh pr list github.com (failed)",
        "report: gh pr list ssh.github.com (ok)",
        "|auth status",
        "|pr list -R github.com/acme/widgets ",
        "origin/new/",
    ] {
        assert!(seen.contains(part), "no case shows {part}");
    }
}

#[test]
fn diff_repo_collect_the_same_activities_events_and_picker() {
    let t = Tmp::new("diff-collect");
    let root = t.path().to_path_buf();
    let mut w = World {
        t,
        rng: Rng(1363),
        files: 0,
    };
    std::fs::create_dir_all(root.join("bin")).unwrap();
    let gh = root.join("bin/gh");
    let log = root.join("gh.log");
    script(&s(&gh), &format!("echo \"$PWD|$*\" >> '{}'\n{GH}", s(&log)));
    // The two lists run beside each other, so the lines are compared in order.
    let gh_runs = || {
        let text = std::fs::read_to_string(&log).unwrap_or_default();
        let _ = std::fs::remove_file(&log);
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    };
    let mut host = Fake {
        gh: Some(gh),
        extra: vec![("GIT_CONFIG_NOSYSTEM", "1".to_owned())],
        ..Fake::default()
    };
    // The user's own rewrites: a short name for the served folder, and a login for another host.
    host.global(&format!(
        "[url \"{}/\"]\n\tinsteadOf = work:\n[url \"https://u:pw@example\"]\n\tinsteadOf = https://example\n",
        address(&s(&root.join("srv")))
    ));
    let home = host.home().to_path_buf();
    let (repos, served) = repositories(&mut w, &home);
    let gone = s(&root.join("gone"));
    host.workspace = repos[0].clone();
    host.tracked = repos.clone().into();
    std::fs::write(
        root.join("gui.json"),
        json!({ "workspace": repos[0], "recentWorkspaces": [], "reportRepos": repos }).to_string(),
    )
    .unwrap();

    let mut seen = String::new();
    for (round, (fetch, prs, since_days)) in [
        (true, true, 7.0),
        (true, false, 30.0),
        (false, true, 14.0),
        (true, true, 5.0),
    ]
    .into_iter()
    .enumerate()
    {
        // The second report finds new commits and the copies of the first.
        if round == 1 {
            for bare in &served {
                w.advance(bare);
            }
        }
        let selection = picks(&mut w.rng, &repos, &gone, round);
        let options = CollectOptions {
            fetch,
            prs,
            since_days,
        };
        let original = theirs(&host, &root, &selection, options);
        let their_gh = gh_runs();
        // A collector a round, as the TypeScript is a process a round: both ask about the login once.
        let collector = ReportCollector::default();
        let acts = json!(collector.collect_repo_activity(&host, &selection, options));
        let events = json!(std::mem::take(&mut *host.events.lock().unwrap()));
        let listed = json!(list_report_repos(&host));
        same("activity", round, &acts, &original["acts"]);
        same("events", round, &events, &original["events"]);
        same("picker", round, &listed, &original["listed"]);
        assert_eq!(gh_runs(), their_gh, "round {round}, gh");
        seen.push_str(&acts.to_string());
        seen.push_str(&events.to_string());
        seen.push_str(&their_gh.join("\n"));
    }
    reaches_what_is_compared(&seen);
}
