// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The original desktop/host_git.ts and the Rust port on the same generated repositories with a real
// git: hostile and damaged configs, worktrees, links and hooks. The repositories are made twice, one
// set for each side, so a call that writes (a commit, a checkout) meets the same repository. What
// each call gave, and which markers its hooks left, must be the same. Then seeded inputs for the
// decisions that need no repository.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![cfg(unix)]
mod common;
mod host_git_world;

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::Duration;

use common::Tmp;
use host_git_world::*;
use lucid_workspace::host_git::*;
use serde_json::{Value, json};

fn st(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("not a string: {v}"))
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array().expect("a list").iter().map(st).collect()
}

fn pairs(v: &Value) -> Vec<(&str, &str)> {
    v.as_object()
        .map(|o| o.iter().map(|(k, v)| (k.as_str(), st(v))).collect())
        .unwrap_or_default()
}

fn answer_of(r: &HostGitResult) -> Value {
    json!({
        "ok": r.ok, "code": r.code, "out": r.out, "err": r.err, "capped": r.capped,
        "refused": r.refused, "refusedKey": r.refused_key,
    })
}

fn hooks_of(v: &Value) -> Hooks {
    if v.as_bool() == Some(true) {
        Hooks::Repository
    } else {
        Hooks::Off
    }
}

fn millis(v: &Value) -> Duration {
    v.as_u64().map_or(HOST_GIT_TIMEOUT, Duration::from_millis)
}

/// The Rust port's answer to a case, in the shape of the TypeScript one.
fn ours(h: &HostGit, c: &Value) -> Value {
    let o = &c["options"];
    let env = pairs(&o["env"]);
    match st(&c["kind"]) {
        "run" => {
            let mut h = h.clone();
            h.provider_names = Ok(strings(&c["providerNames"])
                .into_iter()
                .map(str::to_owned)
                .collect());
            answer_of(
                &h.run(
                    Path::new(st(&c["dir"])),
                    &strings(&c["args"]),
                    &HostGitOptions {
                        timeout: millis(&o["timeoutMs"]),
                        cap: o["cap"]
                            .as_u64()
                            .map_or(HOST_GIT_CAP, |n| usize::try_from(n).expect("small")),
                        hooks: hooks_of(&o["repoHooks"]),
                        writes_config: o["writesConfig"].as_bool() == Some(true),
                        top: o["top"].as_bool() == Some(true),
                        lazy_fetch: o["lazyFetch"].as_bool() == Some(true),
                        stdin: o["stdin"].as_str(),
                        env: &env,
                    },
                ),
            )
        }
        "paths" => match h.repo_paths(Path::new(st(&c["dir"])), HOST_GIT_TIMEOUT) {
            Ok(p) => json!({"gitDir": p.git_dir, "commonDir": p.common_dir, "top": p.top}),
            Err(err) => json!({"err": err}),
        },
        "own" => answer_of(&h.own_git(
            Path::new(st(&c["dir"])),
            &strings(&c["args"]),
            &OwnGitOptions {
                timeout: millis(&o["timeoutMs"]),
                stdin: o["stdin"].as_str(),
                objects: o["objects"].as_str().map(Path::new),
                network: o["network"]["ssh"].as_str(),
                env: &env,
            },
        )),
        "keys" => json!(host_refused_config_key(
            &strings(&c["keys"]),
            hooks_of(&c["repoHooks"])
        )),
        "ssh" => json!(batch_ssh(st(&c["command"]))),
        "scrub" => {
            let env = pairs(&c["env"])
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            json!(scrub_child_env(
                &env,
                &strings(&c["names"]),
                &strings(&c["keep"])
            ))
        }
        other => panic!("unknown case {other}"),
    }
}

/// What both sides gave: the answers, with the paths of the repositories as `<BASE>`, and the
/// markers their hooks wrote.
struct Both {
    answers: Vec<Value>,
    markers: Vec<(String, String)>,
}

/// Runs the cases `make` builds on both sides and compares.
fn compare(tag: &str, make: impl Fn(&Path) -> Vec<Value>) -> Both {
    let t = Tmp::new(tag);
    let base = fs::canonicalize(t.path()).expect("real");
    let side = |name: &str| {
        let dir = base.join(name);
        fs::create_dir_all(dir.join("home")).expect("home");
        dir
    };
    let (mine, theirs) = (side("rust"), side("node"));
    let (my_cases, their_cases) = (make(&mine), make(&theirs));
    // One home for both, so the two environments are the same to the byte.
    let home = side("home");
    let mut h = host(&home);
    for (k, v) in [
        ("LUCID_TOKEN_X", "a"),
        ("omp_thing", "b"),
        ("Pi_x", "c"),
        ("ASKSAGE_Y", "d"),
        ("SOME_API_KEY", "e"),
        ("GH_TOKEN", "f"),
        ("MY_SECRET", "g"),
        ("DB_PASSWORD", "h"),
        ("AWS_SECRET_ACCESS_KEY", "i"),
        ("ELECTRON_RUN_AS_NODE", "1"),
        ("Provider_Name", "j"),
        ("KEPT", "k"),
        ("TOKENS", "l"),
        ("http_proxy", "http://proxy.invalid:1"),
        ("GIT_DIR", "/nowhere"),
        ("GIT_SSH", "/opt/it's ssh"),
    ] {
        h.env.insert(k.into(), v.into());
    }
    let relative = |dir: &Path, v: &Value| -> Value {
        serde_json::from_str(&v.to_string().replace(dir.to_str().expect("text"), "<BASE>"))
            .expect("still JSON")
    };
    let their_answers = typescript(&h.env, &base.join("cases.json"), &their_cases);
    assert_eq!(their_answers.len(), my_cases.len(), "an answer a case");
    let my_answers: Vec<Value> = my_cases
        .iter()
        .map(|c| relative(&mine, &ours(&h, c)))
        .collect();
    let mut differ = Vec::new();
    for ((case, my), their) in my_cases.iter().zip(&my_answers).zip(&their_answers) {
        let their = relative(&theirs, their);
        if *my != their {
            differ.push(format!(
                "case {}\n  ts:   {their}\n  rust: {my}",
                relative(&mine, case)
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "{} of {} differ\n{}",
        differ.len(),
        my_cases.len(),
        differ.join("\n")
    );
    let written = markers(&mine);
    assert_eq!(written, markers(&theirs), "hooks left different markers");
    Both {
        answers: my_answers,
        markers: written,
    }
}

/// What the hooks and programs of the repositories wrote: each file `ran-*` of a side.
fn markers(base: &Path) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = fs::read_dir(base)
        .expect("listed")
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let text = name
                .starts_with("ran-")
                .then(|| fs::read_to_string(e.path()).expect("read"))?;
            Some((name, text.replace(base.to_str().expect("text"), "<BASE>")))
        })
        .collect();
    found.sort();
    found
}

fn run_case(dir: &Path, args: &[&str], options: &Value) -> Value {
    json!({"kind": "run", "dir": dir, "args": args, "providerNames": ["Provider_Name"], "options": options})
}

const STATUS: &[&str] = &["status", "--porcelain"];
const COMMIT: &[&str] = &[
    "-c",
    "user.name=t",
    "-c",
    "user.email=t@t",
    "-c",
    "commit.gpgsign=false",
    "commit",
    "--allow-empty",
    "-m",
    "x",
    "--quiet",
];

fn append(file: &Path, text: &str) {
    let mut all = fs::read(file).unwrap_or_default();
    all.extend_from_slice(text.as_bytes());
    fs::write(file, all).expect("written");
}

/// Config texts an agent could write: every way to make git start a program that the module knows,
/// keys that start nothing, and damaged files. `MARK` is the marker the program would write.
const CONFIGS: &[&str] = &[
    "",
    "[filter \"x\"]\n\tsmudge = touch MARK\n",
    "[filter \"x\"]\n\tclean = touch MARK\n",
    "[filter \"x\"]\n\tprocess = touch MARK\n",
    "[filter.x]\n\tclean = touch MARK\n",
    "[FILTER \"X\"]\n\tCLEAN = touch MARK\n",
    "[diff \"x\"]\n\ttextconv = touch MARK\n",
    "[diff \"x\"]\n\tcommand = touch MARK\n",
    "[diff]\n\texternal = touch MARK\n",
    "[merge \"x\"]\n\tdriver = touch MARK\n",
    "[include]\n\tpath = ../evil\n",
    "[includeIf \"gitdir:~/x\"]\n\tpath = ../evil\n",
    "[core]\n\tsshCommand = touch MARK\n",
    "[CORE]\n\tSSHCommand = touch MARK\n",
    "[core]\n\tpager = touch MARK\n",
    "[core]\n\taskPass = touch MARK\n",
    "[core]\n\teditor = touch MARK\n",
    "[core]\n\tfsmonitor = touch MARK\n",
    "[core]\n\tfsmonitor\n",
    "[core]\n\thooksPath = .githooks\n",
    "[core]\n\tgitProxy = touch MARK\n",
    "[core]\n\tattributesFile = ../attributes\n",
    "[core]\n\talternateRefsCommand = touch MARK\n",
    "[core]\n\texcludesFile = ../ignored\n\tcompression = 9\n",
    "[sequence]\n\teditor = touch MARK\n",
    "[pager]\n\tstatus = touch MARK\n",
    "[credential]\n\thelper = !touch MARK\n",
    "[credential \"https://u:p@h.example\"]\n\thelper = !touch MARK\n",
    "[submodule \"lib\"]\n\tupdate = !touch MARK\n",
    "[submodule \"lib\"]\n\turl = ../lib\n\tactive = true\n",
    "[submodule]\n\tactive = .\n\trecurse = true\n",
    "[gpg]\n\tprogram = touch MARK\n",
    "[gpg]\n\tformat = ssh\n",
    "[gpg \"ssh\"]\n\tdefaultKeyCommand = touch MARK\n",
    "[log]\n\tshowSignature = true\n",
    "[alias]\n\tstatus = !touch MARK\n",
    "[alias]\n\tst = !touch MARK\n",
    "[difftool \"x\"]\n\tcmd = touch MARK\n",
    "[difftool]\n\tprompt = false\n",
    "[http]\n\tproxy = http://proxy.invalid\n",
    "[http]\n\tpostBuffer = 1000000\n",
    "[protocol \"ext\"]\n\tallow = always\n",
    "[remote \"origin\"]\n\tuploadpack = touch MARK\n",
    "[remote \"origin\"]\n\turl = ext::sh -c touch% MARK\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
    "[remote \"origin\"]\n\tgh-resolved = base\n\tlfsurl = https://h/x\n",
    "[url \"ext::sh\"]\n\tinsteadOf = https://\n",
    "[gitflow \"branch\"]\n\tmaster = main\n",
    "[gitflow]\n\tx = y\n",
    "[branch \"feat/x\"]\n\tvscode-merge-base = origin/main\n\tgh-merge-base = main\n",
    "[uploadpack]\n\tpackObjectsHook = touch MARK\n",
    "[interactive]\n\tdiffFilter = touch MARK\n",
    "[trace2]\n\tnormalTarget = MARK\n",
    "[init]\n\ttemplateDir = ../template\n",
    "[web]\n\tbrowser = touch MARK\n",
    "[extensions]\n\tworktreeConfig = true\n",
    "[extensions]\n\tcompatObjectFormat = sha1\n",
    "[unknown]\n\tkey = 1\n",
    "\u{feff}[core]\n\tpager = touch MARK\n",
    "this is not a config\n",
    "[core\n",
    "[core]\n\tpager = \"unclosed\n",
    "[filter \"a\u{2028}b\"]\n\tclean = x\n",
    "[submodule \"a\u{2028}b\"]\n\turl = x\n",
    "[core]\n\tcomment = \"a\\nb\"\n",
    "# a comment only\n",
];

#[test]
fn diff_host_git_hostile_and_damaged_configs() {
    let both = compare("hgd-config", |base| {
        let mut cases = Vec::new();
        let template = repo(base, "template");
        let start = fs::read(template.join(".git/config")).expect("read");
        for (i, text) in CONFIGS.iter().enumerate() {
            let d = repo(base, &format!("c{i}"));
            let mark = slashed(&base.join(format!("ran-{i}")));
            fs::write(
                d.join(".git/config"),
                [&start, text.replace("MARK", &mark).as_bytes()].concat(),
            )
            .expect("written");
            for repo_hooks in [false, true] {
                cases.push(run_case(&d, STATUS, &json!({"repoHooks": repo_hooks})));
            }
        }
        // No config, a folder for a config, and one the user may not read.
        for name in ["gone", "folder", "closed", "nul", "huge"] {
            let d = repo(base, name);
            let config = d.join(".git/config");
            match name {
                "gone" => fs::remove_file(&config).expect("removed"),
                "folder" => {
                    fs::remove_file(&config).expect("removed");
                    fs::create_dir(&config).expect("made");
                }
                "closed" => {
                    fs::set_permissions(&config, fs::Permissions::from_mode(0o000))
                        .expect("closed");
                }
                "nul" => append(&config, "[core]\n\tpager = a\0b\n"),
                // Its key names are past what a check reads.
                _ => {
                    let mut names = String::new();
                    for i in 0..30_000 {
                        write!(names, "[remote \"r{i:032}\"]\n\turl = x\n").expect("written");
                    }
                    append(&config, &names);
                }
            }
            cases.push(run_case(&d, STATUS, &json!({})));
            cases.push(json!({"kind": "paths", "dir": d}));
        }
        // The second config file git reads.
        for (i, (on, tree)) in [
            ("true", "[filter \"x\"]\n\tclean = x\n"),
            ("false", "[filter \"x\"]\n\tclean = x\n"),
            ("true", "[core]\n\tsparseCheckout = false\n"),
            ("true", "[extensions]\n\tworktreeConfig = true\n"),
            ("true", "not a config\n"),
            ("true", ""),
        ]
        .into_iter()
        .enumerate()
        {
            let d = repo(base, &format!("w{i}"));
            git(&d, &["config", "extensions.worktreeConfig", on]);
            fs::write(d.join(".git/config.worktree"), tree).expect("written");
            cases.push(run_case(&d, STATUS, &json!({})));
        }
        let d = repo(base, "tree-folder");
        fs::create_dir(d.join(".git/config.worktree")).expect("made");
        cases.push(run_case(&d, STATUS, &json!({})));
        cases
    });
    let refused = both
        .answers
        .iter()
        .filter(|a| !a["refused"].is_null())
        .count();
    let ran = both.answers.iter().filter(|a| a["ok"] == true).count();
    assert!(refused > 80 && ran > 20, "{refused} refused, {ran} ran");
    assert_eq!(both.markers, [], "a config started a program");
}

#[test]
fn diff_host_git_worktrees_submodules_and_gitfiles() {
    compare("hgd-trees", |base| {
        let mut cases = Vec::new();
        let linked = |name: &str| {
            let main = repo(base, name);
            commit_file(&main);
            let tree = base.join(format!("{name}-tree"));
            git(&main, &["worktree", "add", "-q", &slashed(&tree)]);
            (main, tree)
        };
        let both = |cases: &mut Vec<Value>, dir: &Path| {
            cases.push(json!({"kind": "paths", "dir": dir}));
            cases.push(run_case(dir, STATUS, &json!({})));
            cases.push(run_case(
                dir,
                &["log", "--format=%H %s"],
                &json!({"top": true}),
            ));
            cases.push(run_case(
                dir,
                &[
                    "rev-parse",
                    "--git-dir",
                    "--git-common-dir",
                    "--show-toplevel",
                ],
                &json!({}),
            ));
        };
        let (_, clean) = linked("plain");
        both(&mut cases, &clean);
        let (main, tree) = linked("hostile-main");
        git(&main, &["config", "filter.x.clean", "cat"]);
        both(&mut cases, &tree);
        let (main, tree) = linked("hostile-tree");
        git(&main, &["config", "extensions.worktreeConfig", "true"]);
        git(&tree, &["config", "--worktree", "core.pager", "cat"]);
        both(&mut cases, &tree);
        both(&mut cases, &main);

        // A `.git` file that names another repository, and a `commondir` that does.
        let other = repo(base, "other");
        git(&other, &["config", "core.pager", "cat"]);
        let good = repo(base, "good");
        let (_, tree) = linked("rewritten");
        fs::write(
            tree.join(".git"),
            format!("gitdir: {}\n", slashed(&good.join(".git"))),
        )
        .expect("written");
        both(&mut cases, &tree);
        let (main, tree) = linked("redirected");
        fs::write(
            main.join(".git/worktrees/redirected-tree/commondir"),
            format!("{}\n", slashed(&other.join(".git"))),
        )
        .expect("written");
        both(&mut cases, &tree);
        for (name, gitfile) in [
            ("relative", "gitdir: ../good/.git\n"),
            ("nowhere", "gitdir: ../nothing\n"),
            ("empty", ""),
            ("words", "not a gitfile\n"),
        ] {
            let d = base.join(name);
            fs::create_dir_all(&d).expect("made");
            fs::write(d.join(".git"), gitfile).expect("written");
            both(&mut cases, &d);
        }

        let lib = repo(base, "lib");
        let outer = repo(base, "outer");
        git(&outer, &["submodule", "add", "-q", &slashed(&lib), "sub"]);
        both(&mut cases, &outer);
        both(&mut cases, &outer.join("sub"));

        let d = repo(base, "around");
        fs::create_dir_all(d.join("sub/.git")).expect("made");
        fs::create_dir_all(d.join("deep/er")).expect("made");
        both(&mut cases, &d.join("sub"));
        both(&mut cases, &d.join("deep/er"));
        both(&mut cases, &d.join(".git"));
        both(&mut cases, &base.join("home"));
        both(&mut cases, &base.join("missing"));
        fs::write(base.join("file"), "x").expect("written");
        both(&mut cases, &base.join("file"));
        let bare = base.join("bare");
        fs::create_dir_all(&bare).expect("made");
        git(&bare, &["init", "-q", "--bare", "."]);
        both(&mut cases, &bare);
        cases
    });
}

#[test]
fn diff_host_git_links() {
    compare("hgd-links", |base| {
        let mut cases = Vec::new();
        let status = |cases: &mut Vec<Value>, dir: &Path| {
            cases.push(json!({"kind": "paths", "dir": dir}));
            cases.push(run_case(dir, STATUS, &json!({})));
            cases.push(run_case(dir, STATUS, &json!({"top": true})));
        };
        let real = repo(base, "real");
        fs::create_dir_all(real.join("sub")).expect("made");
        symlink(&real, base.join("to-repo")).expect("linked");
        symlink(real.join("sub"), base.join("to-sub")).expect("linked");
        status(&mut cases, &base.join("to-repo"));
        status(&mut cases, &base.join("to-sub"));

        let hostile = repo(base, "hostile");
        git(&hostile, &["config", "core.pager", "cat"]);
        let borrowed = base.join("borrowed");
        fs::create_dir_all(&borrowed).expect("made");
        symlink(hostile.join(".git"), borrowed.join(".git")).expect("linked");
        status(&mut cases, &borrowed);
        let shared = base.join("shared");
        fs::create_dir_all(&shared).expect("made");
        symlink(real.join(".git"), shared.join(".git")).expect("linked");
        status(&mut cases, &shared);

        let d = repo(base, "linked-config");
        fs::write(base.join("outside"), "[filter \"x\"]\n\tclean = x\n").expect("written");
        fs::remove_file(d.join(".git/config")).expect("removed");
        symlink(base.join("outside"), d.join(".git/config")).expect("linked");
        status(&mut cases, &d);
        let d = repo(base, "dangling-config");
        fs::remove_file(d.join(".git/config")).expect("removed");
        symlink(base.join("nothing"), d.join(".git/config")).expect("linked");
        status(&mut cases, &d);
        let d = repo(base, "linked-tree-config");
        symlink(base.join("outside"), d.join(".git/config.worktree")).expect("linked");
        status(&mut cases, &d);

        // core.worktree: the folder itself by another name, and another folder.
        let d = repo(base, "own-name");
        symlink(&d, base.join("own-alias")).expect("linked");
        git(
            &d,
            &["config", "core.worktree", &slashed(&base.join("own-alias"))],
        );
        status(&mut cases, &d);
        for (i, away) in ["..", "../..", "../../real", "sub", ""]
            .into_iter()
            .enumerate()
        {
            let d = repo(base, &format!("away{i}"));
            fs::create_dir_all(d.join("sub")).expect("made");
            git(&d, &["config", "core.worktree", away]);
            status(&mut cases, &d);
        }
        cases
    });
}

/// A commit whose hook writes its whole environment, less what the shell and the clock add.
fn environment_dump(base: &Path) -> Value {
    let d = repo(base, "env");
    script(
        &d.join(".git/hooks/pre-commit"),
        &format!(
            "env | grep -v -e '^_=' -e '^SHLVL=' -e '^PWD=' -e '^OLDPWD=' -e '^GIT_AUTHOR_DATE=' | sort > \"{}\"",
            slashed(&base.join("ran-env"))
        ),
    );
    run_case(
        &d,
        COMMIT,
        &json!({"repoHooks": true, "env": {"KEPT_CALLER": "1", "MY_CALLER_TOKEN": "2", "GIT_DIR": "/nowhere"}}),
    )
}

#[test]
fn diff_host_git_hooks_and_what_reaches_them() {
    let both = compare("hgd-hooks", |base| {
        let mut cases = Vec::new();
        let mark = |name: &str| slashed(&base.join(format!("ran-{name}")));
        let hooked = |name: &str| {
            let d = repo(base, name);
            commit_file(&d);
            for hook in ["pre-commit", "post-checkout", "reference-transaction"] {
                script(
                    &d.join(".git/hooks").join(hook),
                    &format!("echo {hook} >> \"{}\"", mark(&format!("{name}-{hook}"))),
                );
            }
            d
        };
        for repo_hooks in [false, true] {
            let d = hooked(&format!("h{repo_hooks}"));
            let o = json!({"repoHooks": repo_hooks});
            cases.push(run_case(&d, COMMIT, &o));
            cases.push(run_case(&d, &["checkout", "-q", "-b", "other"], &o));
            cases.push(run_case(
                &d,
                &["branch", "-q", "-d", "main"],
                &json!({"repoHooks": repo_hooks, "writesConfig": true}),
            ));
        }
        let d = hooked("path");
        script(
            &d.join(".githooks/pre-commit"),
            &format!("echo ran >> \"{}\"", mark("path-elsewhere")),
        );
        git(&d, &["config", "core.hooksPath", ".githooks"]);
        for repo_hooks in [false, true] {
            cases.push(run_case(&d, COMMIT, &json!({"repoHooks": repo_hooks})));
        }
        let d = hooked("monitor");
        script(
            &base.join("monitor.sh"),
            &format!("touch \"{}\"", mark("monitor")),
        );
        git(
            &d,
            &[
                "config",
                "core.fsmonitor",
                &slashed(&base.join("monitor.sh")),
            ],
        );
        cases.push(run_case(&d, STATUS, &json!({})));
        let d = hooked("linked-hooks");
        fs::rename(d.join(".git/hooks"), base.join("elsewhere-hooks")).expect("moved");
        symlink(base.join("elsewhere-hooks"), d.join(".git/hooks")).expect("linked");
        cases.push(run_case(&d, COMMIT, &json!({"repoHooks": true})));
        // A linked worktree's commit runs the common hooks.
        let d = hooked("tree-hooks");
        let tree = base.join("tree-hooks-tree");
        git(
            &d,
            &[
                "-c",
                "core.hooksPath=/dev/null",
                "worktree",
                "add",
                "-q",
                &slashed(&tree),
            ],
        );
        cases.push(run_case(&tree, COMMIT, &json!({"repoHooks": true})));
        cases.push(environment_dump(base));
        cases
    });
    assert!(both.answers.iter().any(|a| a["ok"] == true));
    assert!(
        both.answers
            .iter()
            .any(|a| a["refusedKey"] == "core.hookspath")
    );
    let ran: Vec<&str> = both.markers.iter().map(|(name, _)| name.as_str()).collect();
    for hook in [
        "ran-htrue-pre-commit",
        "ran-linked-hooks-pre-commit",
        "ran-tree-hooks-pre-commit",
        "ran-env",
    ] {
        assert!(ran.contains(&hook), "{hook} missing of {ran:?}");
    }
    for hook in [
        "ran-hfalse-pre-commit",
        "ran-hfalse-post-checkout",
        "ran-path-elsewhere",
        "ran-monitor",
    ] {
        assert!(!ran.contains(&hook), "{hook} ran");
    }
}

#[test]
fn diff_host_git_stdin_caps_alternates_and_lucids_own_repository() {
    compare("hgd-own", |base| {
        let mut cases = Vec::new();
        let d = repo(base, "a:b \"c\"");
        let id = commit_file(&d);
        let stdin = format!("{id}\nnothing\n").repeat(500);
        for cap in [0, 1, 100, 1 << 20] {
            cases.push(run_case(
                &d,
                &["cat-file", "--batch-check"],
                &json!({"stdin": stdin, "cap": cap}),
            ));
        }
        cases.push(run_case(&d, &["no-such-command"], &json!({})));
        cases.push(run_case(&d, &["cat-file", "-p", "nothing"], &json!({})));
        let own = base.join("own");
        fs::create_dir_all(&own).expect("made");
        git(&own, &["init", "-q", "--bare", "."]);
        let case = |args: &[&str], options: Value| json!({"kind": "own", "dir": own, "args": args, "options": options});
        let objects = slashed(&d.join(".git/objects"));
        cases.push(case(&["cat-file", "-p", &id], json!({})));
        cases.push(case(&["cat-file", "-p", &id], json!({"objects": objects})));
        cases.push(case(
            &["cat-file", "--batch-check"],
            json!({"objects": objects, "stdin": format!("{id}\n")}),
        ));
        cases.push(case(&["ls-remote", &slashed(&d)], json!({})));
        let dump = [
            "-c",
            "alias.dump=!env | grep -v -e '^_=' -e '^SHLVL=' -e '^PWD=' -e '^OLDPWD=' | sort",
            "dump",
        ];
        cases.push(case(&dump, json!({"env": {"KEPT_CALLER": "1"}})));
        for ssh in ["", "plink -P 2", "'a b' -x"] {
            cases.push(case(
                &dump,
                json!({"network": {"ssh": ssh}, "timeoutMs": 12_345}),
            ));
        }
        cases
    });
}

/// A small seeded generator, so a difference can be run again.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n).expect("small")).expect("small")
    }

    fn of<'a>(&mut self, words: &[&'a str]) -> &'a str {
        words[self.below(words.len())]
    }

    fn join(&mut self, words: &[&str], most: usize) -> String {
        (0..=self.below(most)).map(|_| self.of(words)).collect()
    }
}

const SECTIONS: &[&str] = &[
    "core",
    "Core",
    "remote",
    "branch",
    "submodule",
    "filter",
    "diff",
    "merge",
    "alias",
    "gitflow",
    "extensions",
    "credential",
    "gpg",
    "include",
    "includeif",
    "pager",
    "url",
    "http",
    "difftool",
    "push",
    "maintenance",
    "gc",
    "fetch",
    "blame",
    "pack",
    "lfs",
    "color",
    "gui",
    "sequence",
    "",
    "\u{17f}ubmodule",
];
const SUBS: &[&str] = &[
    "",
    "",
    ".x",
    ".a.b",
    ".https://u:p@h/",
    ".\u{2028}",
    ".\n",
    ".",
    ".lfs",
    ".ſ",
];
const NAMES: &[&str] = &[
    "hookspath",
    "HooksPath",
    "fsmonitor",
    "sshcommand",
    "url",
    "Url",
    "active",
    "update",
    "smudge",
    "clean",
    "textconv",
    "helper",
    "path",
    "gh-resolved",
    "lfsurl",
    "autodetach",
    "autosetupmerge",
    "worktree",
    "worktreeconfig",
    "editor",
    "excludesfile",
    "compression",
    "recursesubmodules",
    "ignoresubmodules",
    "postbuffer",
    "gpgsign",
    "vscode-merge-base",
    "github-pr-owner-number",
    "gh-merge-base",
    "prompt",
    "program",
    "format",
    "threads",
    "renamelimit",
    "ignorerevsfile",
    "recurse",
    "branch",
    "shallow",
    "master",
    "url\n",
    "",
];

#[test]
fn diff_host_git_seeded_keys_ssh_commands_and_environments() {
    compare("hgd-seeded", |_| {
        let mut rng = Rng(0x005e_ed0f_1234_5678);
        let mut cases = Vec::new();
        for _ in 0..6000 {
            let keys: Vec<String> = (0..=rng.below(2))
                .map(|_| {
                    let sub = rng.of(SUBS);
                    format!("{}{sub}.{}", rng.of(SECTIONS), rng.of(NAMES))
                })
                .collect();
            cases.push(json!({"kind": "keys", "keys": keys, "repoHooks": rng.below(2) == 1}));
        }
        let words = [
            "ssh",
            "SSH",
            "plink",
            "TortoisePlink",
            ".exe",
            ".EXE",
            " ",
            " ",
            "\t",
            "\"",
            "'",
            "/",
            "\\",
            "-i key",
            "my-",
            "\u{feff}",
            "\u{85}",
            "\u{a0}",
            "C:",
            "Program Files",
            "\n",
        ];
        for _ in 0..3000 {
            cases.push(json!({"kind": "ssh", "command": rng.join(&words, 7)}));
        }
        let parts = [
            "LUCID_",
            "lucid_",
            "OMP_",
            "PI_",
            "ASKSAGE_",
            "ELECTRON_RUN_AS_NODE",
            "electron_no_attach_console",
            "_API_KEY",
            "_TOKEN",
            "_token",
            "_SECRET",
            "_SECRET_KEY",
            "_PASSWORD",
            "_ACCESS_KEY",
            "_ACCESS_KEY_ID",
            "TOKEN",
            "KEY",
            "A",
            "_",
            "X",
            "é",
            "É",
            "\u{212a}",
        ];
        for _ in 0..500 {
            let env: serde_json::Map<String, Value> = (0..12)
                .map(|i| (rng.join(&parts, 3), json!(i.to_string())))
                .collect();
            let one = |rng: &mut Rng| {
                let names: Vec<String> = env.keys().cloned().collect();
                let name = names[rng.below(names.len())].clone();
                if rng.below(2) == 1 {
                    name.to_lowercase()
                } else {
                    name.to_uppercase()
                }
            };
            let names = [one(&mut rng), one(&mut rng)];
            let keep = [one(&mut rng)];
            cases.push(json!({"kind": "scrub", "env": env, "names": names, "keep": keep}));
        }
        cases
    });
}
