// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The original desktop/report_copy.ts and the Rust port on the same generated repositories with a
// real git: one set of repositories for each side, the same steps on both, and after each the folder
// tree of the copies and the bytes of their files must be the same. The fetches go over ssh to a
// stand-in that runs git-upload-pack here and keeps the config, `tips` and `shallow` the copy has
// while git runs.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "a test fails on what it did not expect")]
#![cfg(unix)]
mod common;
mod host_git_world;

use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::Tmp;
use host_git_world::*;
use lucid_workspace::host_git::HostGit;
use lucid_workspace::repo_fs::{
    Alias, GitConfigEntry, alias_url, global_config_paths, read_repo_origin,
};
use lucid_workspace::report_copy::*;
use serde_json::{Value, json};

/// One side's repositories, settings and copies.
struct Side {
    dir: PathBuf,
    host: HostGit,
    copies: ReportCopies,
}

const REPOS: [&str; 3] = ["plain", "shallow", "sha256"];

/// The repository `name` with its remote, made the same way on both sides.
fn make_repo(side: &Path, name: &str) {
    let served = format!("srv/{name}.git");
    let format = if name == "sha256" {
        "--object-format=sha256"
    } else {
        "--object-format=sha1"
    };
    git(
        side,
        &["init", "-q", "--bare", format, "-b", "main", &served],
    );
    let seed = format!("seed-{name}");
    git(side, &["init", "-q", format, "-b", "main", &seed]);
    let seed = side.join(seed);
    for i in 0..3 {
        fs::write(seed.join(format!("f{i}")), format!("{name} {i}\n")).unwrap();
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "-q", "-m", &format!("c{i}")]);
    }
    git(
        &seed,
        &["push", "-q", &format!("../{served}"), "main", "main:side"],
    );
    let url = format!("file://{}", side.join(&served).display());
    let depth: &[&str] = if name == "shallow" {
        &["--depth=1", "--branch=main"]
    } else {
        &[]
    };
    let mut args = vec!["clone", "-q"];
    args.extend(depth);
    args.extend([url.as_str(), name]);
    git(side, &args);
    git(
        &side.join(name),
        &[
            "remote",
            "set-url",
            "origin",
            &format!("ssh://h.example{}", side.join(&served).display()),
        ],
    );
    // What the remote has and the clone does not.
    fs::write(seed.join("new"), "new\n").unwrap();
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "new"]);
    git(&seed, &["push", "-q", &format!("../{served}"), "main"]);
}

/// The settings of a user with a bit of everything a fetch may and may not take over.
fn settings(side: &Path) -> String {
    let mut text = format!(
        "[core]\n\tsshCommand = {}\n\tpager = cat\n",
        side.join("bin/ssh").display()
    );
    text.push_str("[credential]\n\thelper = store\n\tuseHttpPath\n");
    text.push_str(
        "[credential \"https://h.example/a \\\"b\\\" \\\\c\"]\n\tusername = \"two\\nlines\"\n",
    );
    text.push_str("[http]\n\tfollowRedirects = true\n\textraHeader = \"X: 1\"\n");
    text.push_str("[ssh]\n\tvariant = ssh\n");
    text.push_str("[url \"ssh://h.example/\"]\n\tinsteadOf = gone:\n");
    text.push_str(
        "[transfer]\n\tfsckObjects = false\n[fetch]\n\tfsckObjects = false\n\tprune = true\n",
    );
    text.push_str("[fetch \"fsck\"]\n\tmissingSpaceBeforeEmail = ignore\n[user]\n\tname = t\n");
    text
}

fn side(base: &Path, name: &str) -> Side {
    let dir = base.join(name);
    fs::create_dir_all(dir.join("home")).unwrap();
    fs::create_dir_all(dir.join("seen")).unwrap();
    let mut host = host(&dir.join("home"));
    host.env.insert(
        "LUCID_PERSONAL_DIR".into(),
        dir.join("personal").display().to_string(),
    );
    host.env.insert(
        "LUCID_DATA_ROOT".into(),
        dir.join("app").display().to_string(),
    );
    for repo in REPOS {
        make_repo(&dir, repo);
    }
    let seen = dir.join("seen");
    script(
        &dir.join("bin/ssh"),
        &format!(
            // git takes its own variables away from ssh; the copy is the folder of the tips file.
            "for last; do :; done\ncopy=$(dirname \"$LUCID_REPORT_TIPS\")\nfor f in config tips shallow; do [ -f \"$copy/$f\" ] && cat \"$copy/$f\" > \"{}/$(basename \"$copy\").$f\"; done\nexec env -i PATH=\"$PATH\" GIT_PROTOCOL=\"$GIT_PROTOCOL\" sh -c \"$last\"",
            seen.display()
        ),
    );
    fs::write(dir.join("home/.gitconfig"), settings(&dir)).unwrap();
    Side {
        copies: ReportCopies::new(Some(&dir.join("app")), &dir.join("personal")),
        dir,
        host,
    }
}

impl Side {
    fn repo(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn tips(&self, name: &str) -> Vec<String> {
        git(
            &self.repo(name),
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .lines()
        .map(str::to_owned)
        .collect()
    }

    fn copy(&self, repo: &str) -> String {
        let format = if repo == "sha256" {
            ObjectFormat::Sha256
        } else {
            ObjectFormat::Sha1
        };
        copy_name(self.repo(repo).to_str().unwrap(), format)
    }

    /// Text with what is this side's own named the same on both.
    fn neutral(&self, text: &str) -> String {
        let mut text = text.replace(self.dir.to_str().unwrap(), "<SIDE>");
        for repo in REPOS {
            text = text.replace(&self.copy(repo), &format!("<{repo}>"));
        }
        text
    }

    /// Every entry below `dir`: its path, kind, mode, and the bytes of a file that is no pack.
    fn tree(&self, dir: &str) -> String {
        let mut lines = Vec::new();
        self.walk(&self.dir.join(dir), "", &mut lines);
        lines.sort();
        lines.concat()
    }

    fn walk(&self, dir: &Path, at: &str, lines: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let entry = entry.unwrap();
            // The lock files are the Rust engine's alone.
            if entry.path() == self.dir.join("app/report-copies/locks") {
                continue;
            }
            let name = entry.file_name().into_string().unwrap();
            let meta = fs::symlink_metadata(entry.path()).unwrap();
            let mode = meta.permissions().mode() & 0o7777;
            let mut shown = self.neutral(&name);
            let pack = at.ends_with("objects/pack/");
            if let Some((stem, kind)) = name.split_once('.').filter(|_| pack)
                && stem.starts_with("pack-")
            {
                shown = format!("pack-*.{kind}");
            }
            let path = format!("{at}{shown}");
            if meta.is_dir() {
                lines.push(format!("{path}/ {mode:o}\n"));
                self.walk(&entry.path(), &format!("{path}/"), lines);
            } else if meta.is_symlink() {
                lines.push(format!("{path} -> link\n"));
            } else if pack {
                lines.push(format!("{path} {mode:o}\n"));
            } else {
                let text = String::from_utf8_lossy(&fs::read(entry.path()).unwrap()).into_owned();
                lines.push(format!("{path} {mode:o} {:?}\n", self.neutral(&text)));
            }
        }
    }

    fn snapshot(&self) -> String {
        let mut all = String::new();
        for dir in ["app", "personal", "seen"] {
            writeln!(all, "== {dir}\n{}", self.tree(dir)).unwrap();
        }
        all
    }

    /// What the original TypeScript answers.
    fn typescript(&self, cases: &[Value]) -> Vec<Value> {
        let input = self.dir.join("cases.json");
        fs::write(&input, json!({ "cases": cases }).to_string()).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/lucid-workspace/report_copy_ts.ts");
        let out = Command::new("bun")
            .env_clear()
            .envs(&self.host.env)
            .arg(script)
            .arg(&input)
            .current_dir(&self.dir)
            .output()
            .expect("bun is on PATH (CI installs it)");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("JSON on stdout")
    }

    fn user(&self, repo: &str) -> Vec<GitConfigEntry> {
        user_settings(&self.host, &self.repo(repo), Duration::from_secs(8)).expect("settings")
    }

    fn fetch(&self, repo: &str) -> Value {
        let work = self.repo(repo);
        let env = self.host.env.clone();
        let globals = global_config_paths(|name| env.get(name).map(Into::into));
        let origin = read_repo_origin(&work, &globals).expect("origin");
        let user = self.user(repo);
        let address = alias_url(&origin.raw_url, &user, Alias::InsteadOf)
            .unwrap_or_else(|| origin.raw_url.clone());
        let tips = self.tips(repo);
        let ran = self
            .copies
            .with_copy(&self.copy(repo), COPY_WAIT, |dir| {
                self.copies.fetch_copy(
                    &self.host,
                    &Fetch {
                        dir,
                        origin: &origin,
                        address: &address,
                        user: &user,
                        tips: &tips,
                        timeout: Duration::from_secs(25),
                    },
                )
            })
            .expect("the copy is free")
            .expect("the copy is kept");
        json!({"ok": ran.ok, "err": self.neutral(&ran.err)})
    }

    /// The TypeScript's answer to the fetch of `repo`, in the words [`Side::fetch`] answers in.
    fn typescript_fetch(&self, repo: &str) -> Value {
        let case = json!({"kind": "fetch", "repo": self.repo(repo), "tips": self.tips(repo)});
        let answered = self.typescript(&[case]).remove(0);
        json!({"ok": answered["ok"], "err": self.neutral(answered["err"].as_str().unwrap())})
    }
}

fn set_modified(path: &Path, at: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(at)
        .unwrap();
}

/// What a fetch that was cut short and an old place of the copies leave.
fn spoil(side: &Side) {
    let copies = side.dir.join("app/report-copies");
    let old = SystemTime::now() - Duration::from_hours(1);
    for (repo, more) in [
        ("plain", ""),
        ("sha256", "[extensions]\n\tobjectformat = sha256\n"),
    ] {
        let dir = copies.join(side.copy(repo));
        let version = u8::from(repo == "sha256");
        let dirty = format!(
            "[core]\n\trepositoryformatversion = {version}\n\tbare = true\n\tlogallrefupdates = false\n{more}[x]\n\ty = z\n"
        );
        for file in ["config", "config.1.aaaaaaaa.tmp", "config.tmp", "other"] {
            fs::write(dir.join(file), &dirty).unwrap();
            set_modified(&dir.join(file), old);
        }
    }
    let was = side.dir.join("personal/report-copies");
    for name in [side.copy("plain"), "empty.git".into(), "notes".into()] {
        fs::create_dir_all(was.join(&name)).unwrap();
        fs::write(was.join(&name).join("config"), "x\n").unwrap();
    }
}

/// Both name the copy of one folder the same, a link to it and a folder that is gone included.
fn same_names(base: &Path, mine: &Side, theirs: &Side) {
    let link = base.join("link");
    std::os::unix::fs::symlink(mine.repo("plain"), &link).unwrap();
    let paths = [
        mine.repo("plain"),
        link,
        base.join("gone/x/../y/"),
        base.join("grün"),
    ];
    let cases: Vec<Value> = paths
        .iter()
        .flat_map(|p| {
            [false, true].map(|sha256| json!({"kind": "name", "repo": p, "sha256": sha256}))
        })
        .collect();
    let want: Vec<Value> = paths
        .iter()
        .flat_map(|p| {
            [ObjectFormat::Sha1, ObjectFormat::Sha256]
                .map(|f| json!(copy_name(p.to_str().unwrap(), f)))
        })
        .collect();
    assert_eq!(theirs.typescript(&cases), want, "the names");
}

#[test]
fn diff_report_copy_fetch_prune_clean_and_the_start_leave_the_same_tree_and_bytes() {
    let t = Tmp::new("rc-diff");
    let base = fs::canonicalize(t.path()).unwrap();
    let (mine, theirs) = (side(&base, "rust"), side(&base, "node"));

    same_names(&base, &mine, &theirs);

    // The user's settings.
    let got = theirs.typescript(&[json!({"kind": "settings", "repo": theirs.repo("plain")})]);
    let entries: Vec<Value> = theirs
        .user("plain")
        .iter()
        .map(|e| json!({"section": e.section, "sub": e.sub, "name": e.name, "value": e.value}))
        .collect();
    assert!(entries.len() >= 9, "{entries:?}");
    assert_eq!(got, [Value::Array(entries)]);

    let compare = |step: &str| {
        assert_eq!(mine.snapshot(), theirs.snapshot(), "after {step}");
    };

    for repo in REPOS {
        let got = mine.fetch(repo);
        assert_eq!(got, json!({"ok": true, "err": ""}), "{repo}");
        assert_eq!(theirs.typescript_fetch(repo), got, "{repo}");
        compare(&format!("the fetch of {repo}"));
    }
    let seen = mine.tree("seen");
    assert!(
        seen.contains("extraheader") && seen.contains("<SIDE>"),
        "{seen}"
    );

    // A second fetch, after the remote moved on and dropped a branch.
    for side in [&mine, &theirs] {
        git(
            &side.dir.join("srv/plain.git"),
            &["branch", "-q", "-D", "side"],
        );
    }
    assert_eq!(theirs.typescript_fetch("plain"), mine.fetch("plain"));
    compare("the second fetch");

    // A fetch the remote refuses: the login it was to use does not stay in the copy.
    for side in [&mine, &theirs] {
        let url = format!(
            "ssh://tok-9@h.example{}",
            side.dir.join("srv/none.git").display()
        );
        git(&side.repo("plain"), &["remote", "set-url", "origin", &url]);
    }
    let got = mine.fetch("plain");
    assert_eq!(got["ok"], json!(false), "{got}");
    assert_eq!(theirs.typescript_fetch("plain"), got);
    compare("the refused fetch");
    let kept = mine.tree("app");
    assert!(!kept.contains("tok-9"), "{kept}");

    mine.copies.empty_repo().unwrap();
    theirs.typescript(&[json!({"kind": "empty"})]);
    compare("the empty repository");

    for side in [&mine, &theirs] {
        spoil(side);
    }
    mine.copies.clean_copies(CLEAN_BUSY);
    theirs.typescript(&[json!({"kind": "clean", "busyMs": 60_000})]);
    compare("cleaning");

    mine.copies.remove_old_copies();
    theirs.typescript(&[json!({"kind": "removeOld"})]);
    compare("removing the old copies");

    for side in [&mine, &theirs] {
        let idle = side
            .dir
            .join("app/report-copies")
            .join(side.copy("shallow"));
        set_modified(
            &idle.join("config"),
            SystemTime::now() - COPY_MAX_IDLE - Duration::from_secs(60),
        );
    }
    let keep = |side: &Side| [side.copy("plain"), side.copy("shallow")];
    mine.copies
        .prune_copies(&HashSet::from(keep(&mine)), SystemTime::now());
    theirs.typescript(&[json!({"kind": "prune", "keep": keep(&theirs)})]);
    compare("pruning");
    let mut left: Vec<String> = fs::read_dir(mine.dir.join("app/report-copies"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name != "locks")
        .collect();
    left.sort();
    let mut want = [mine.copy("plain"), "empty.git".to_owned()];
    want.sort();
    assert_eq!(
        left, want,
        "the idle and the unlisted copy go; empty.git is no copy"
    );
}
