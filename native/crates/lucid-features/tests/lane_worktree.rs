// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lane worktrees against `desktop/lane_worktree.ts` itself: the same made-up repositories on both
//! sides, the same calls, the same answers and the same state after them. Needs Bun
//! (`LUCID_TEST_BUN`, else `bun` on PATH) and git.

#![expect(
    clippy::missing_assert_message,
    reason = "the line says what is checked"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_features::lanes::worktree::{
    CreatedWorktree, LaneWorktree, WorktreeRefusal, close_lane_worktree, create_lane_worktree,
    create_remote_lane_worktree, lane_worktree_record, remote_worktree_plan, remove_lane_worktree,
    worktree_plan,
};
use lucid_workspace::host_git::HostGit;
use serde_json::{Value, json};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lucid-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("home")).expect("scratch");
        // The path git answers with has no link in it.
        Self(
            lucid_workspace::agent_folder::plain(
                fs::canonicalize(&dir)
                    .expect("real")
                    .to_str()
                    .expect("text")
                    .to_owned(),
            )
            .into(),
        )
    }

    /// The test's environment, with a home of its own so no setting of this computer's user counts.
    fn env(&self) -> BTreeMap<String, String> {
        let mut env: BTreeMap<String, String> = std::env::vars()
            .filter(|(k, _)| !k.starts_with("GIT_") && !k.starts_with("XDG_"))
            .collect();
        let home = self.0.join("home").to_str().expect("text").to_owned();
        for name in ["HOME", "USERPROFILE"] {
            env.insert(name.to_owned(), home.clone());
        }
        env
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let date = "2026-01-02T03:04:05Z";
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=Worktree Test",
                "-c",
                "user.email=worktree@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "protocol.file.allow=always",
            ])
            .args(args)
            .env_clear()
            .envs(self.env())
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .current_dir(cwd)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// A repository with one commit.
    fn repo(&self, name: &str) -> PathBuf {
        let dir = self.0.join(name);
        fs::create_dir_all(&dir).expect("dir");
        write(&dir, "src/app.ts", "one\ntwo\n");
        write(&dir, "README.md", "# readme\n");
        write(&dir, "gone.txt", "bye\n");
        write(&dir, ".gitignore", "ignored.txt\n");
        self.git(&dir, &["init", "-q", "-b", "main"]);
        self.git(&dir, &["add", "-A"]);
        self.git(&dir, &["commit", "-q", "-m", "base"]);
        dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(dir: &Path, rel: &str, body: &str) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    fs::write(path, body).expect("written");
}

fn text(p: &Path) -> &str {
    p.to_str().expect("text")
}

/// A module as Bun loads it: Windows' `canonicalize` answers in the `\\?\` form, which Bun cannot.
fn bun_path(module: &Path) -> String {
    let real = fs::canonicalize(module).expect("module");
    lucid_workspace::agent_folder::plain(real.to_str().expect("text").to_owned())
}

/// What the TypeScript module answers: `script` sees `input` and `ts`.
fn typescript(scratch: &Scratch, script: &str, input: &Value) -> Value {
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../desktop/lane_worktree.ts");
    let file = scratch.0.join("ask.ts");
    let head = format!(
        "const ts = await import({});\nconst input = JSON.parse(await Bun.file({}).text());\n",
        json!(bun_path(&module)),
        json!(scratch.0.join("input.json")),
    );
    fs::write(scratch.0.join("input.json"), input.to_string()).expect("input");
    fs::write(
        &file,
        // Through a file: a pipe is cut when the process ends before it is read.
        format!(
            "{head}{script}\nawait Bun.write({}, JSON.stringify(out ?? null));\nprocess.exit(0);\n",
            json!(scratch.0.join("output.json"))
        ),
    )
    .expect("script");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let out = Command::new(bun)
        .arg(&file)
        .env_clear()
        .envs(scratch.env())
        .output()
        .expect("bun runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let answers = fs::read(scratch.0.join("output.json")).expect("answers");
    serde_json::from_slice(&answers).expect("json")
}

fn which_git() -> PathBuf {
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    std::env::split_paths(&std::env::var_os("PATH").expect("PATH"))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .expect("git on PATH")
}

fn made(result: Result<CreatedWorktree, WorktreeRefusal>) -> Value {
    let (ok, mut out) = match result {
        Ok(w) => (true, json!(w)),
        Err(r) => (false, json!(r)),
    };
    out["ok"] = json!(ok);
    out
}

fn kept(v: &Value) -> LaneWorktree {
    serde_json::from_value(v.clone()).expect("a worktree record")
}

/// One of the two implementations, on repositories of its own.
struct Side {
    scratch: Scratch,
    /// `None` asks the TypeScript module.
    rust: Option<HostGit>,
    /// What differs between the sides by chance: random suffixes and new commit ids.
    chance: Vec<String>,
    seen: Vec<Value>,
}

impl Side {
    /// A side that asks the TypeScript module.
    fn typescript(name: &str) -> Self {
        Self {
            scratch: Scratch::new(name),
            rust: None,
            chance: Vec::new(),
            seen: Vec::new(),
        }
    }

    /// A side that calls the port.
    fn rust(name: &str) -> Self {
        let mut side = Self::typescript(name);
        side.rust = Some(HostGit {
            git: which_git(),
            env: side.scratch.env(),
            provider_names: Ok(Vec::new()),
            data_root: Some(side.scratch.0.join("data")),
        });
        side
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        let arg = |i: usize| args[i].as_str().expect("text");
        let out = match &self.rust {
            None => typescript(
                &self.scratch,
                "const out = await ts[input.name](...input.args);",
                &json!({ "name": name, "args": args }),
            ),
            Some(git) => match name {
                "createLaneWorktree" => made(create_lane_worktree(git, arg(0), arg(1))),
                "createRemoteLaneWorktree" => {
                    create_remote_lane_worktree(git, arg(0), arg(1)).map_or(Value::Null, made)
                }
                "laneWorktreeRecord" => json!(lane_worktree_record(
                    args[0]["root"].as_str().expect("root"),
                    args[0]["path"].as_str().expect("path"),
                )),
                "closeLaneWorktree" => match close_lane_worktree(git, &kept(&args[0]), arg(1)) {
                    Ok(commit) => json!({ "ok": true, "commit": commit }),
                    Err(reason) => json!({ "ok": false, "reason": reason }),
                },
                "removeLaneWorktree" => {
                    remove_lane_worktree(git, &kept(&args[0]));
                    Value::Null
                }
                other => panic!("unknown call {other}"),
            },
        };
        if name == "createLaneWorktree" && out["ok"] == true {
            let path = out["path"].as_str().expect("path");
            self.chance.push(path[path.len() - 6..].to_owned());
        }
        if let Some(commit) = out["commit"].as_str() {
            assert_eq!(commit.len(), 40, "{commit}");
            self.chance.push(commit.to_owned());
        }
        self.seen.push(json!({ "call": name, "answer": out }));
        out
    }

    fn create(&mut self, cwd: &Path, name: &str) -> Value {
        let out = self.call("createLaneWorktree", &json!([text(cwd), name]));
        assert_eq!(out["ok"], true, "{out}");
        out
    }

    fn close(&mut self, wt: &Value) -> Value {
        self.call(
            "closeLaneWorktree",
            &json!([wt, "lane snapshot\n\nSecond paragraph."]),
        )
    }

    /// The branches, worktrees and lane folders of `repo`.
    fn state(&mut self, repo: &Path) {
        let beside = repo.with_extension("lucid-worktrees");
        let mut folders: Vec<String> = fs::read_dir(&beside)
            .map(|d| {
                d.map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        // The random suffixes decide the order of names, so only the names before them are compared.
        folders.sort_by_key(|f| f[..f.len().saturating_sub(6)].to_owned());
        let s = &self.scratch;
        let branches = s.git(repo, &["branch", "--format=%(refname:short)"]);
        let mut branches: Vec<&str> = branches.lines().collect();
        branches.sort_by_key(|b| b.get(..b.len().saturating_sub(6)).unwrap_or(b));
        self.seen.push(json!({
            "parent": beside.is_dir(),
            "folders": folders,
            "branches": branches,
            "worktrees": s.git(repo, &["worktree", "list", "--porcelain"]).matches("worktree ").count(),
            "status": s.git(repo, &["status", "--porcelain"]),
        }));
    }

    /// What `branch` holds, and who made its last commit with which words.
    fn branch(&mut self, repo: &Path, branch: &str) -> String {
        let s = &self.scratch;
        let files = s.git(repo, &["ls-tree", "-r", branch]);
        let commit = s.git(
            repo,
            &["log", "-1", "--format=%an <%ae>|%cn <%ce>|%B", branch],
        );
        self.seen.push(json!({ "files": files, "commit": commit }));
        files
    }

    /// Everything seen, with what is this side's own named the same on both sides.
    fn told(&self) -> Value {
        let mut told = serde_json::to_string(&self.seen).expect("json");
        let base = text(&self.scratch.0);
        // git answers with forward slashes and the record's paths are written with backslashes, on every platform.
        for spelling in [
            base.to_owned(),
            base.replace('\\', "/"),
            base.replace('/', "\\"),
        ] {
            let in_json = serde_json::to_string(&spelling).expect("json");
            told = told.replace(&in_json[1..in_json.len() - 1], "BASE");
        }
        for (i, chance) in self.chance.iter().enumerate() {
            told = told.replace(chance, &format!("CHANCE{i}"));
        }
        serde_json::from_str(&told).expect("json")
    }
}

fn scenario(side: &mut Side) {
    refusals(side);
    work(side);
    undone_and_remote(side);
    unlisted_and_replaced(side);
    kept_worktrees(side);
}

/// Folders no worktree is made from.
fn refusals(side: &mut Side) {
    let loose = side.scratch.0.join("loose");
    fs::create_dir_all(&loose).expect("dir");
    let out = side.call("createLaneWorktree", &json!([text(&loose), "push"]));
    assert_eq!(out["code"], "no-repo", "{out}");
    let out = side.call(
        "createRemoteLaneWorktree",
        &json!([text(&loose), "lane-00000000"]),
    );
    assert_eq!(out, Value::Null);

    let empty = side.scratch.0.join("empty");
    fs::create_dir_all(&empty).expect("dir");
    side.scratch.git(&empty, &["init", "-q", "-b", "main"]);
    let out = side.call("createLaneWorktree", &json!([text(&empty), "push"]));
    assert_eq!(out["code"], "no-repo", "{out}");
    side.call(
        "createRemoteLaneWorktree",
        &json!([text(&empty), "lane-00000000"]),
    );
}

/// A lane from a subfolder: dirty, then closed; and a clean one.
fn work(side: &mut Side) {
    let repo = side.scratch.repo("repo");
    let hooks = repo.join(".git/hooks");
    let marker = side.scratch.0.join("ran");
    for name in ["post-checkout", "pre-commit", "post-commit"] {
        write(
            &hooks,
            name,
            &format!("#!/bin/sh\necho ran >> '{}'\n", marker.display()),
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(hooks.join(name), fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }
    // Uncommitted in the user's checkout: not part of any worktree.
    write(&repo, "README.md", "# readme\nuser's edit\n");

    let wt = side.create(&repo.join("src"), "UI Polish!");
    let path = PathBuf::from(wt["path"].as_str().expect("path"));
    assert!(wt["laneCwd"].as_str().expect("cwd").ends_with("src"));
    side.call("laneWorktreeRecord", &json!([wt]));
    let out = side.call(
        "laneWorktreeRecord",
        &json!([{ "root": text(&repo), "path": text(&repo.join("nowhere")) }]),
    );
    assert_eq!(out, Value::Null);
    side.state(&repo);

    write(&path, "src/app.ts", "one\nTWO\n");
    write(&path, "README.md", "# readme\nstaged\n");
    side.scratch.git(&path, &["add", "README.md"]);
    fs::remove_file(path.join("gone.txt")).expect("removed");
    write(&path, "notes/new plan.md", "step\n");
    write(&path, "ignored.txt", "not work\n");
    let closed = side.close(&wt);
    assert!(closed["commit"].is_string(), "{closed}");
    assert!(!path.exists());
    let files = side.branch(&repo, wt["branch"].as_str().expect("branch"));
    assert!(files.contains("new plan.md") && !files.contains("ignored.txt"));
    side.state(&repo);
    // Already gone.
    assert_eq!(side.close(&wt)["commit"], Value::Null);

    let clean = side.create(&repo, "***");
    write(
        Path::new(clean["path"].as_str().expect("path")),
        "ignored.txt",
        "not work\n",
    );
    assert_eq!(side.close(&clean)["commit"], Value::Null);
    side.state(&repo);
    assert!(!marker.exists(), "a hook ran");
}

/// A new file git's settings hide from `status`, and folders that are no longer the lane's worktree.
fn unlisted_and_replaced(side: &mut Side) {
    let repo = side.scratch.repo("hidden");
    side.scratch
        .git(&repo, &["config", "status.showUntrackedFiles", "no"]);
    let wt = side.create(&repo, "untracked");
    let path = PathBuf::from(wt["path"].as_str().expect("path"));
    write(&path, "new.md", "agent work\n");
    let closed = side.close(&wt);
    assert!(closed["commit"].is_string(), "{closed}");
    let files = side.branch(&repo, wt["branch"].as_str().expect("branch"));
    assert!(files.contains("new.md"), "{files}");

    for how in ["repository", "outer", "detached", "branch"] {
        let repo = side.scratch.repo(how);
        let wt = side.create(&repo, how);
        let path = PathBuf::from(wt["path"].as_str().expect("path"));
        let git = |side: &Side, at: &Path, args: &[&str]| side.scratch.git(at, args);
        match how {
            "repository" => {
                fs::remove_dir_all(&path).expect("removed");
                fs::create_dir_all(&path).expect("dir");
                git(side, &path, &["init", "-q", "-b", "main"]);
            }
            "outer" => {
                // The folder that holds the lanes' folders is a repository of its own.
                let beside = repo.with_extension("lucid-worktrees");
                git(side, &beside, &["init", "-q", "-b", "outer"]);
                git(
                    side,
                    &beside,
                    &["commit", "-q", "--allow-empty", "-m", "outer"],
                );
                fs::remove_dir_all(&path).expect("removed");
                fs::create_dir_all(&path).expect("dir");
            }
            "detached" => {
                git(side, &path, &["checkout", "-q", "--detach"]);
            }
            _ => {
                git(side, &path, &["checkout", "-q", "-b", "elsewhere"]);
            }
        }
        write(&path, "keep.md", "kept\n");
        let closed = side.close(&wt);
        assert_eq!(closed["ok"], false, "{how}: {closed}");
        assert!(path.join("keep.md").exists(), "{how}");
    }
}

/// A lane that never started, and remote controller lanes.
fn undone_and_remote(side: &mut Side) {
    let repo = side.scratch.repo("undo");
    let first = side.create(&repo, "a first lane with a very long name - indeed");
    let second = side.create(&repo, "b");
    side.call("removeLaneWorktree", &json!([first]));
    side.state(&repo);
    side.call("removeLaneWorktree", &json!([second]));
    side.state(&repo);

    let args = json!([text(&repo.join("src")), "lane-1a2b3c4d"]);
    let remote = side.call("createRemoteLaneWorktree", &args);
    assert_eq!(remote["ok"], true, "{remote}");
    let again = side.call("createRemoteLaneWorktree", &args);
    assert_eq!(again["ok"], false, "{again}");
    write(
        Path::new(remote["path"].as_str().expect("path")),
        "src/remote.ts",
        "made\n",
    );
    assert!(side.close(&remote)["commit"].is_string());
    side.branch(&repo, "remote/lane-1a2b3c4d");
    side.state(&repo);
}

/// Worktrees that stay where they are, and a repository whose config is refused.
fn kept_worktrees(side: &mut Side) {
    let repo = side.scratch.repo("stay");
    // git cannot stage while another git holds the index.
    let locked = side.create(&repo, "locked");
    let path = PathBuf::from(locked["path"].as_str().expect("path"));
    write(&path, "work.txt", "work\n");
    let lock = repo
        .join(".git/worktrees")
        .join(path.file_name().expect("slug"))
        .join("index.lock");
    fs::write(&lock, "").expect("lock");
    let out = side.close(&locked);
    assert_eq!(out["ok"], false, "{out}");
    assert!(path.join("work.txt").exists());
    fs::remove_file(&lock).expect("unlocked");
    assert!(side.close(&locked)["commit"].is_string());

    // Another repository inside the worktree, untracked and then as a submodule entry.
    let nested = side.create(&repo, "nested");
    let path = PathBuf::from(nested["path"].as_str().expect("path"));
    let lib = path.join("vendor/lib");
    write(&lib, "a.txt", "nested\n");
    side.scratch.git(&lib, &["init", "-q", "-b", "main"]);
    side.scratch.git(&lib, &["add", "-A"]);
    side.scratch.git(&lib, &["commit", "-q", "-m", "nested"]);
    for add in [false, true] {
        if add {
            side.scratch.git(&path, &["add", "vendor/lib"]);
        }
        let out = side.close(&nested);
        let reason = out["reason"].as_str().expect("refused");
        assert!(
            reason.contains("another git repository at vendor/lib"),
            "{reason}"
        );
        assert!(lib.join("a.txt").exists());
    }

    let held = side.create(&repo, "held");
    side.scratch
        .git(&repo, &["config", "filter.x.clean", "cat"]);
    let out = side.close(&held);
    assert!(
        out["reason"]
            .as_str()
            .is_some_and(|r| r.starts_with("git could not read the worktree: ")),
        "{out}"
    );
    let out = side.call("createLaneWorktree", &json!([text(&repo), "refused"]));
    assert_eq!(out["ok"], false, "{out}");
    assert_eq!(out.get("code"), None, "{out}");
    side.call(
        "createRemoteLaneWorktree",
        &json!([text(&repo), "lane-2b3c4d5e"]),
    );
    // git does not run, so only the folder goes.
    side.call("removeLaneWorktree", &json!([held]));
    side.scratch
        .git(&repo, &["config", "--unset", "filter.x.clean"]);
    side.state(&repo);
}

#[test]
fn the_same_plans() {
    let scratch = Scratch::new("wt-plan");
    // A folder of Windows has a drive; a path without one gets the drive of this process there.
    let drive = if cfg!(windows) { "C:" } else { "" };
    let root = &format!("{drive}/work/My Repo");
    let names = [
        "UI polish",
        "Fix: the ../../ login bug!",
        "***",
        "",
        "--a--",
        "ALL_CAPS__x",
        "\u{130}stanbul \u{dc}ber \u{212a}elvin",
        "abcdefghij abcdefghij abcdefghi jklm",
    ];
    let folders = [
        root.to_owned(),
        format!("{root}/"),
        format!("{root}/desktop/renderer"),
        format!("{root}/a/../b/./c/"),
        format!("{root}/..cache"),
        format!("{root}/a/.."),
        format!("{root}-sibling"),
        format!("{drive}/work"),
        format!("{drive}/elsewhere/x"),
        format!("{drive}/work/my repo/src"),
    ];
    let mut inputs = Vec::new();
    for (i, name) in names.iter().enumerate() {
        inputs.push(json!([root, folders[i % folders.len()], name, "a1b2c3"]));
    }
    for folder in &folders {
        inputs.push(json!([root, folder, "x", "1"]));
        inputs.push(json!([format!("{root}/"), folder, "x", "1"]));
    }
    let theirs = typescript(
        &scratch,
        "const out = input.map(([r, c, n, s]) => [ts.worktreePlan(r, c, n, s), ts.remoteWorktreePlan(r, c, 'lane-1a2b3c4d')]);",
        &json!(inputs),
    );
    for (input, theirs) in inputs.iter().zip(theirs.as_array().expect("answers")) {
        let arg = |i: usize| input[i].as_str().expect("text");
        let ours = json!([
            worktree_plan(arg(0), arg(1), arg(2), arg(3)),
            remote_worktree_plan(arg(0), arg(1), "lane-1a2b3c4d"),
        ]);
        assert_eq!(&ours, theirs, "{input}");
    }
}

#[test]
fn the_same_worktrees() {
    let mut theirs = Side::typescript("wt-ts");
    let mut ours = Side::rust("wt-rs");
    scenario(&mut theirs);
    scenario(&mut ours);
    let (ours, theirs) = (ours.told(), theirs.told());
    let (ours, theirs) = (
        ours.as_array().expect("seen"),
        theirs.as_array().expect("seen"),
    );
    for (i, (ours, theirs)) in ours.iter().zip(theirs).enumerate() {
        assert_eq!(ours, theirs, "step {i}");
    }
    assert_eq!(ours.len(), theirs.len());
}
