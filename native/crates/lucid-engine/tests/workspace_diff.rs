// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `workspace` against `currentWorkspace()` of `desktop/workspace.ts`, run in Bun on the same settings files and
//! environment. The TypeScript is bundled into one file in each case's engine folder, so that both sides have the same
//! checkout or install folder. No installed packages are needed.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lucid_engine::workspace::{Workspace, settings_file};

/// Prints the workspace, or that the TypeScript refused.
const SCRIPT: &str = r#"
Bun.plugin({ name: "stubs", setup(b) { b.module("@oh-my-pi/pi-wire", () => ({ exports: { DEFAULT_RELAY_URL: "" }, loader: "object" })); } });
const { currentWorkspace } = await import(process.argv[2]);
const { isAbsolute, resolve } = await import("node:path");
let out;
try { out = currentWorkspace(); } catch { out = null; }
// A relative workspace is one of the working folder.
if (out !== null && !isAbsolute(out)) out = resolve(out);
process.stdout.write(JSON.stringify(out));
process.exit(0);
"#;

/// A file, or a folder for `None`, under the case's root. `@` in a path or a text is the root.
type Entry = (&'static str, Option<&'static str>);

struct Case {
    name: &'static str,
    env: &'static [(&'static str, &'static str)],
    put: &'static [Entry],
}

const fn case(
    name: &'static str,
    env: &'static [(&'static str, &'static str)],
    put: &'static [Entry],
) -> Case {
    Case { name, env, put }
}

const SEAM: &str = "LUCID_GUI_SETTINGS_FILE";
const DATA: &str = "LUCID_DATA_ROOT";
const LEGACY: &str = "home/.omp/lucid-gui.json";
const IN_A: Option<&str> = Some(r#"{"workspace":"@/a"}"#);
const IN_B: Option<&str> = Some(r#"{"workspace":"@/b"}"#);
const A: Entry = ("a", None);
const B: Entry = ("b", None);

const CASES: &[Case] = &[
    case("nothing", &[], &[]),
    case("checkout", &[], &[("engine/.git", None)]),
    case(
        "linked-checkout",
        &[],
        &[("engine/.git", Some("gitdir: x"))],
    ),
    case("legacy", &[], &[A, (LEGACY, IN_A)]),
    case(
        "data-root-first",
        &[(DATA, "@/data")],
        &[A, B, ("data/lucid-gui.json", IN_A), (LEGACY, IN_B)],
    ),
    case(
        "data-root-without-file",
        &[(DATA, "@/data")],
        &[A, (LEGACY, IN_A)],
    ),
    case("data-root-empty", &[(DATA, "")], &[A, (LEGACY, IN_A)]),
    case(
        "data-root-relative",
        &[(DATA, "data")],
        &[A, B, (LEGACY, IN_A), ("engine/data/lucid-gui.json", IN_B)],
    ),
    case(
        "data-root-is-omp",
        &[(DATA, "@/home/.omp/")],
        &[A, (LEGACY, IN_A)],
    ),
    case(
        "data-root-in-omp",
        &[(DATA, "@/home/.omp/sub")],
        &[A, B, (LEGACY, IN_A), ("home/.omp/sub/lucid-gui.json", IN_B)],
    ),
    case(
        "data-root-dots-name-in-omp",
        &[(DATA, "@/home/.omp/..x")],
        &[A, B, (LEGACY, IN_A), ("home/.omp/..x/lucid-gui.json", IN_B)],
    ),
    case(
        "data-root-leaves-omp",
        &[(DATA, "@/home/.omp/../data")],
        &[A, B, (LEGACY, IN_A), ("home/data/lucid-gui.json", IN_B)],
    ),
    case(
        "data-root-enters-omp",
        &[(DATA, "@/data/../home/.omp/sub")],
        &[A, B, (LEGACY, IN_A), ("home/.omp/sub/lucid-gui.json", IN_B)],
    ),
    case(
        "data-root-beside-omp",
        &[(DATA, "@/home/.ompx/")],
        &[A, B, (LEGACY, IN_A), ("home/.ompx/lucid-gui.json", IN_B)],
    ),
    case(
        "seam-first",
        &[(SEAM, "@/seam.json"), (DATA, "@/data")],
        &[A, B, ("seam.json", IN_A), ("data/lucid-gui.json", IN_B)],
    ),
    case(
        "seam-empty",
        &[(SEAM, ""), (DATA, "@/data")],
        &[B, ("data/lucid-gui.json", IN_B)],
    ),
    case(
        "seam-relative",
        &[(SEAM, "seam.json")],
        &[A, ("engine/seam.json", IN_A)],
    ),
    case(
        "seam-missing",
        &[(SEAM, "@/none.json")],
        &[A, (LEGACY, IN_A)],
    ),
    case(
        "workspace-missing",
        &[],
        &[(LEGACY, Some(r#"{"workspace":"@/none"}"#))],
    ),
    case(
        "workspace-empty",
        &[],
        &[(LEGACY, Some(r#"{"workspace":""}"#))],
    ),
    case(
        "workspace-number",
        &[],
        &[(LEGACY, Some(r#"{"workspace":1}"#))],
    ),
    case(
        "workspace-list",
        &[],
        &[A, (LEGACY, Some(r#"{"workspace":["@/a"]}"#))],
    ),
    case(
        "workspace-is-a-file",
        &[],
        &[("a", Some("")), (LEGACY, IN_A)],
    ),
    case(
        "workspace-file-as-folder",
        &[],
        &[("a", Some("")), (LEGACY, Some(r#"{"workspace":"@/a/"}"#))],
    ),
    case(
        "workspace-trailing-slash",
        &[],
        &[A, (LEGACY, Some(r#"{"workspace":"@/a/"}"#))],
    ),
    case(
        "workspace-relative",
        &[],
        &[
            ("engine/sub", None),
            (LEGACY, Some(r#"{"workspace":"sub"}"#)),
        ],
    ),
    case(
        "damaged-with-copy",
        &[],
        &[
            A,
            (LEGACY, Some("{")),
            ("home/.omp/lucid-gui.json.bak", IN_A),
        ],
    ),
    case(
        "not-an-object-with-copy",
        &[],
        &[
            A,
            (LEGACY, Some("[]")),
            ("home/.omp/lucid-gui.json.bak", IN_A),
        ],
    ),
    case("settings-are-a-folder", &[], &[(LEGACY, None)]),
    case(
        "default-is-a-file",
        &[],
        &[("home/.omp/lucid-workspaces/default", Some(""))],
    ),
    case(
        "default-cannot-be-made",
        &[],
        &[("home/.omp/lucid-workspaces", Some(""))],
    ),
];

/// A folder of this test, removed at the end.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("lucid-workspace-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("folder");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `@` as the root, with the slashes JSON and both systems take.
fn at(text: &str, root: &Path) -> String {
    text.replace('@', &root.to_string_lossy().replace('\\', "/"))
}

/// The case's folders as they are before anybody asks.
fn lay_out(root: &Path, case: &Case, bundle: &Path) {
    let _ = fs::remove_dir_all(root);
    for dir in ["home", "engine/desktop"] {
        fs::create_dir_all(root.join(dir)).expect("folder");
    }
    fs::copy(bundle, root.join("engine/desktop/workspace.js")).expect("copied");
    for (path, text) in case.put {
        let path = root.join(path);
        match text {
            None => fs::create_dir_all(path).expect("folder"),
            Some(text) => {
                fs::create_dir_all(path.parent().expect("parent")).expect("folder");
                fs::write(path, at(text, root)).expect("file");
            }
        }
    }
}

/// `desktop/workspace.ts` and what it imports, as one file.
fn bundle(out: &Path) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("three folders up");
    let file = out.join("workspace.js");
    let built = Command::new("bun")
        .args([
            "build",
            "--no-install",
            "--target=bun",
            "--external",
            "@oh-my-pi/pi-wire",
        ])
        .arg(repo.join("desktop/workspace.ts"))
        .arg("--outfile")
        .arg(&file)
        .output()
        .expect("bun is on PATH");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    file
}

fn typescript(root: &Path, script: &Path, env: &[(&str, OsString)]) -> Option<PathBuf> {
    let keep = ["PATH", "SystemRoot", "TEMP", "TMP"];
    let ran = Command::new("bun")
        .arg("--no-install")
        .arg(script)
        .arg(root.join("engine/desktop/workspace.js"))
        .current_dir(root.join("engine"))
        .env_clear()
        .envs(keep.iter().filter_map(|k| Some((*k, std::env::var_os(k)?))))
        .env("HOME", root.join("home"))
        .env("USERPROFILE", root.join("home"))
        .envs(env.iter().map(|(k, v)| (*k, v)))
        .output()
        .expect("bun is on PATH");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    let answer: Option<String> = serde_json::from_slice(&ran.stdout).expect("JSON");
    answer.map(PathBuf::from)
}

fn rust(root: &Path, env: &[(&str, OsString)]) -> Workspace {
    let (home, folder) = (root.join("home"), root.join("engine"));
    let settings = settings_file(&home, &folder, |name| {
        env.iter().find(|(k, _)| *k == name).map(|(_, v)| v.clone())
    });
    Workspace::new(home, folder, settings)
}

/// The folder `p` in one spelling: Windows names it short (`RUNNER~1`) or long, and the port resolves its own folder
/// to the long one where Bun keeps the name it was given.
fn spelled(p: PathBuf) -> PathBuf {
    if cfg!(windows) {
        fs::canonicalize(&p).unwrap_or(p)
    } else {
        p
    }
}

#[test]
fn the_current_workspace_is_the_one_of_the_typescript() {
    let scratch = Scratch::new("diff");
    let bundle = bundle(&scratch.0);
    let script = scratch.0.join("run.mjs");
    fs::write(&script, SCRIPT).expect("written");
    for case in CASES {
        let name = case.name;
        // Bun on Windows takes `file/` for a folder that exists and answers with a file. The port does not.
        if cfg!(windows) && name == "workspace-file-as-folder" {
            continue;
        }
        let root = scratch.0.join(name);
        let env: Vec<(&str, OsString)> = case
            .env
            .iter()
            .map(|(k, v)| (*k, at(v, &root).into()))
            .collect();
        lay_out(&root, case, &bundle);
        let expected = typescript(&root, &script, &env);

        lay_out(&root, case, &bundle);
        let workspace = rust(&root, &env);
        // Without making anything: the answer, when its folder is there already. The engine's own folder that stands
        // in for a default folder that cannot be made is no such answer.
        let default = root.join("home/.omp/lucid-workspaces/default");
        let before = default.exists();
        let there = expected
            .clone()
            .filter(|w| w.exists() && name != "default-cannot-be-made");
        assert_eq!(
            workspace.existing().map(spelled),
            there.map(spelled),
            "{name}: existing"
        );
        assert_eq!(default.exists(), before, "{name}: existing made a folder");
        assert_eq!(
            workspace.current().ok().map(spelled),
            expected.clone().map(spelled),
            "{name}: current"
        );
        if let Some(w) = expected {
            assert!(w.exists(), "{name}: not made");
        }
    }
}

#[cfg(unix)]
#[test]
fn an_engine_folder_reached_through_a_link_is_the_one_behind_it() {
    let scratch = Scratch::new("link");
    let root = &scratch.0;
    let bundle = bundle(root);
    let script = root.join("run.mjs");
    fs::write(&script, SCRIPT).expect("written");
    for dir in ["home", "checkout/desktop", "checkout/.git"] {
        fs::create_dir_all(root.join(dir)).expect("folder");
    }
    fs::copy(bundle, root.join("checkout/desktop/workspace.js")).expect("copied");
    std::os::unix::fs::symlink(root.join("checkout"), root.join("engine")).expect("linked");

    let workspace = rust(root, &[]);
    let expected = typescript(root, &script, &[]);
    assert_eq!(
        expected,
        Some(fs::canonicalize(root.join("checkout")).expect("real"))
    );
    assert_eq!(workspace.existing(), expected);
    assert_eq!(workspace.current().ok(), expected);
}

#[cfg(unix)]
#[test]
fn a_variable_that_is_not_utf8_is_read_as_bun_reads_it() {
    use std::os::unix::ffi::OsStringExt as _;

    let scratch = Scratch::new("bytes");
    let bundle = bundle(&scratch.0);
    let script = scratch.0.join("run.mjs");
    fs::write(&script, SCRIPT).expect("written");
    for (variable, name, file) in [
        (DATA, &b"d\xff"[..], "d\u{fffd}/lucid-gui.json"),
        (SEAM, &b"s\xff.json"[..], "s\u{fffd}.json"),
    ] {
        let root = scratch.0.join(variable);
        let mut value = root.clone().into_os_string().into_vec();
        value.push(b'/');
        value.extend_from_slice(name);
        let env = [(variable, OsString::from_vec(value))];
        lay_out(
            &root,
            &case(variable, &[], &[A, B, (LEGACY, IN_A)]),
            &bundle,
        );
        fs::create_dir_all(root.join(file).parent().expect("parent")).expect("folder");
        fs::write(root.join(file), at(IN_B.expect("text"), &root)).expect("file");
        let workspace = rust(&root, &env);
        assert_eq!(workspace.current().ok(), Some(root.join("b")), "{variable}");
        assert_eq!(
            typescript(&root, &script, &env),
            Some(root.join("b")),
            "{variable}"
        );
    }
}

/// A stated difference (`PORTING.md`): after a good read the copy read last counts while the file is damaged.
#[test]
fn after_a_good_read_a_damaged_file_counts_as_the_copy_read_last() {
    let scratch = Scratch::new("last");
    let bundle = bundle(&scratch.0);
    let script = scratch.0.join("run.mjs");
    fs::write(&script, SCRIPT).expect("written");
    let with_copy: &[Entry] = &[A, B, (LEGACY, IN_A), ("home/.omp/lucid-gui.json.bak", IN_B)];
    for (name, put, theirs) in [
        ("with-copy", with_copy, "b"),
        (
            "without-copy",
            &[A, (LEGACY, IN_A)][..],
            "home/.omp/lucid-workspaces/default",
        ),
    ] {
        let root = scratch.0.join(name);
        lay_out(&root, &case(name, &[], put), &bundle);
        let workspace = rust(&root, &[]);
        assert_eq!(workspace.current().ok(), Some(root.join("a")), "{name}");
        fs::write(root.join(LEGACY), "{").expect("damaged");
        assert_eq!(workspace.existing(), Some(root.join("a")), "{name}");
        assert_eq!(workspace.current().ok(), Some(root.join("a")), "{name}");
        assert_eq!(
            typescript(&root, &script, &[]),
            Some(root.join(theirs)),
            "{name}"
        );
    }
}

/// The TypeScript owner of the settings repairs such a file; a part that only reads them refuses, as
/// `sharedFile` in `desktop/settings_store.ts` does.
#[test]
fn a_damaged_file_without_a_copy_is_left_to_its_owner() {
    let scratch = Scratch::new("damaged");
    let file = scratch.0.join("home/.omp/lucid-gui.json");
    fs::create_dir_all(file.parent().expect("parent")).expect("folder");
    fs::write(&file, "{").expect("written");
    let workspace = rust(&scratch.0, &[]);
    assert_eq!(workspace.existing(), None);
    assert!(workspace.current().is_err());
    assert_eq!(fs::read(&file).expect("kept"), b"{");
    assert!(!scratch.0.join("home/.omp/lucid-workspaces").exists());
    // Its owner repaired it.
    fs::write(&file, "{}").expect("written");
    assert_eq!(
        workspace.current().ok(),
        Some(scratch.0.join("home/.omp/lucid-workspaces/default"))
    );
}
