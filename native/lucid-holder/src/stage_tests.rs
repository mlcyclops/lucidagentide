// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use super::*;

const COPY_ONLY: Ways = Ways { clone: false };

/// A folder of this test's own, removed when it ends.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lucid-stage-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn put(root: &Path, rel: &str, content: &[u8]) {
    let path = rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn at(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

fn large(seed: u8) -> Vec<u8> {
    (0..LARGE as usize + 17).map(|i| (i % 251) as u8 ^ seed).collect()
}

/// An install's `resources` folder, small: what a lane runs and what it never does.
fn install(t: &Temp) -> PathBuf {
    let from = t.0.join("resources");
    for (rel, content) in [
        ("repo/package.json", "{}"),
        ("repo/harness/omp/security_extension.ts", "export {}"),
        ("repo/bin/lucid-holder", "holder"),
        ("repo/bin/lucid-holder.exe", "holder"),
        ("repo/bin/lucid-appcontainer.exe", "helper"),
        ("repo/bin/lucid", "the app's launcher"),
        ("repo/bin/lucid-engine", "the app's engine"),
        ("repo/bin/netcat/nc.exe", "nc"),
        ("repo/desktop/package.json", "{}"),
        ("repo/desktop/managed_config.ts", "export {}"),
        ("repo/desktop/renderer/mcp_catalog.ts", "export {}"),
        ("repo/desktop/renderer/assets/kgw-tour/manifest.json", "{}"),
        ("repo/desktop/renderer/assets/kgw-tour/clip.mp4", "film"),
        ("repo/desktop/renderer/app.bundle.js", "bundle"),
        ("repo/desktop/renderer/styles.css", "css"),
        ("repo/desktop/dev.js", "the engine as one file"),
        ("repo/desktop/node_modules/monaco-editor/min/vs/loader.js", "editor"),
        ("repo/node_modules/@napi-rs/canvas-linux-x64-gnu/skia.node", "gnu"),
        ("repo/node_modules/@napi-rs/canvas-linux-x64-musl/skia.node", "musl"),
        ("repo/node_modules/@img/sharp-linuxmusl-x64/sharp.node", "musl"),
        ("repo/node_modules/some-musl/index.js", "musl"),
        (
            "repo/node_modules/kept/node_modules/@duckdb/node-bindings-linux-x64-musl/duckdb.node",
            "musl",
        ),
        ("repo/node_modules/kept/musl/notes.js", "not a package name"),
        ("runtimes/bun", "bun"),
        ("runtimes/python-x/lib/python3.12/os.py", "import sys"),
        ("whisper/model.bin", "not planned"),
    ] {
        put(&from, rel, content.as_bytes());
    }
    for name in ["python", "python3", "python3.12"] {
        put(&from, &format!("runtimes/python-x/bin/{name}"), &large(1));
    }
    // Same size, other bytes: not a twin.
    put(&from, "runtimes/python-x/lib/libpython3.12.so", &large(2));
    from
}

fn plan(from: &Path, to: &Path) -> Plan {
    Plan {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        dirs: vec![PathBuf::from("repo"), PathBuf::from("runtimes").join("python-x")],
        files: vec![PathBuf::from("runtimes").join("bun"), PathBuf::from("runtimes").join("absent")],
        python: Some(PathBuf::from("runtimes").join("python-x").join("bin").join("python3")),
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

#[cfg(unix)]
fn inode(p: &Path) -> u64 {
    std::os::unix::fs::MetadataExt::ino(&fs::metadata(p).unwrap())
}

#[test]
fn the_copy_carries_what_a_lane_runs_and_nothing_else() {
    let t = Temp::new("plan");
    let from = install(&t);
    let to = t.0.join("lane-runtime").join("1.0-abc");
    let r = stage_with(&plan(&from, &to), WAYS, &|| {}).unwrap();
    assert!(r.made);
    for kept in [
        "repo/package.json",
        "repo/harness/omp/security_extension.ts",
        "repo/bin/lucid-holder",
        "repo/bin/lucid-holder.exe",
        "repo/bin/lucid-appcontainer.exe",
        "repo/desktop/managed_config.ts",
        "repo/desktop/renderer/mcp_catalog.ts",
        "repo/desktop/renderer/assets/kgw-tour/manifest.json",
        "repo/node_modules/@napi-rs/canvas-linux-x64-gnu/skia.node",
        "repo/node_modules/kept/musl/notes.js",
        "runtimes/bun",
        "runtimes/python-x/lib/python3.12/os.py",
        "runtimes/python-x/bin/python3.12",
    ] {
        assert!(at(&to, kept).is_file(), "{kept} is in the copy");
        assert_eq!(fs::read(at(&to, kept)).unwrap(), fs::read(at(&from, kept)).unwrap(), "{kept}");
    }
    for left in [
        "repo/bin/lucid",
        "repo/bin/lucid-engine",
        "repo/bin/netcat",
        "repo/desktop/dev.js",
        "repo/desktop/node_modules",
        "repo/desktop/renderer/app.bundle.js",
        "repo/desktop/renderer/styles.css",
        "repo/desktop/renderer/assets/kgw-tour/clip.mp4",
        "whisper",
    ] {
        assert!(!at(&to, left).exists(), "{left} is not in the copy");
    }
    for musl in [
        "repo/node_modules/@napi-rs/canvas-linux-x64-musl",
        "repo/node_modules/@img/sharp-linuxmusl-x64",
        "repo/node_modules/some-musl",
        "repo/node_modules/kept/node_modules/@duckdb/node-bindings-linux-x64-musl",
    ] {
        assert_eq!(
            at(&to, musl).exists(),
            !cfg!(all(target_os = "linux", target_env = "gnu")),
            "{musl}"
        );
    }
    let marker: serde_json::Value = serde_json::from_slice(&fs::read(to.join(COMPLETE)).unwrap()).unwrap();
    assert_eq!(marker["key"], "1.0-abc");
    assert_eq!(marker["files"].as_u64(), Some(r.files));
    let overlay = fs::read_to_string(to.join(PYTHON_OVERLAY)).unwrap();
    let python = to.join("runtimes").join("python-x").join("bin").join("python3");
    assert!(
        overlay.ends_with(&format!(
            "\npython:\n  interpreter: {}\n",
            serde_json::to_string(python.to_str().unwrap()).unwrap()
        )),
        "{overlay}"
    );
    assert_eq!(names(&t.0.join("lane-runtime")), [".stage.lock", "1.0-abc"]);
}

#[cfg(unix)]
#[test]
fn no_file_of_the_copy_is_a_file_of_the_install() {
    use std::io::Write;
    let t = Temp::new("own");
    let from = install(&t);
    let to = t.0.join("lane-runtime").join("k");
    let r = stage_with(&plan(&from, &to), WAYS, &|| {}).unwrap();
    // Links are only made between identical large files inside the copy.
    assert_eq!(r.cloned + r.copied + r.linked, r.files);
    assert!(r.linked <= 2, "{} links", r.linked);
    for rel in ["repo/package.json", "repo/bin/lucid-holder", "runtimes/bun", "runtimes/python-x/bin/python"] {
        assert_ne!(inode(&at(&to, rel)), inode(&at(&from, rel)), "{rel}");
    }
    let held = at(&to, "repo/package.json");
    File::options().append(true).open(&held).unwrap().write_all(b"written in the copy").unwrap();
    assert_eq!(fs::read(at(&from, "repo/package.json")).unwrap(), b"{}");
    // An update writes in place, writes beside and renames, or removes: the copy keeps what the lane started from.
    fs::write(at(&from, "runtimes/bun"), b"the next bun").unwrap();
    put(&from, "repo/package.new", b"new");
    fs::rename(at(&from, "repo/package.new"), at(&from, "repo/package.json")).unwrap();
    fs::remove_dir_all(&from).unwrap();
    assert_eq!(fs::read(&held).unwrap(), b"{}written in the copy");
    assert_eq!(fs::read(at(&to, "runtimes/bun")).unwrap(), b"bun");
}

#[cfg(unix)]
#[test]
fn a_link_in_the_install_becomes_the_file_it_names() {
    let t = Temp::new("symlink");
    let from = install(&t);
    put(&from, "repo/node_modules/pkg/dist/cli.js", b"the cli");
    fs::create_dir_all(at(&from, "repo/node_modules/.bin")).unwrap();
    std::os::unix::fs::symlink("../pkg/dist/cli.js", at(&from, "repo/node_modules/.bin/omp")).unwrap();
    std::os::unix::fs::symlink("../nowhere", at(&from, "repo/node_modules/.bin/broken")).unwrap();
    for (ways, name) in [(WAYS, "shared"), (COPY_ONLY, "copied")] {
        let to = t.0.join("lane-runtime").join(name);
        stage_with(&plan(&from, &to), ways, &|| {}).unwrap();
        let omp = at(&to, "repo/node_modules/.bin/omp");
        assert!(
            !fs::symlink_metadata(&omp).unwrap().is_symlink(),
            "{name}: the copy does not point back into the install"
        );
        assert_eq!(fs::read(&omp).unwrap(), b"the cli");
        assert!(!at(&to, "repo/node_modules/.bin/broken").exists());
    }
}

#[cfg(unix)]
#[test]
fn copying_keeps_permissions_and_writes_an_identical_large_file_once() {
    use std::os::unix::fs::PermissionsExt;
    let t = Temp::new("copy");
    let from = install(&t);
    fs::set_permissions(at(&from, "runtimes/bun"), fs::Permissions::from_mode(0o755)).unwrap();
    let to = t.0.join("lane-runtime").join("k");
    let r = stage_with(&plan(&from, &to), COPY_ONLY, &|| {}).unwrap();
    assert_eq!(fs::metadata(at(&to, "runtimes/bun")).unwrap().permissions().mode() & 0o777, 0o755);
    let python = |n: &str| at(&to, &format!("runtimes/python-x/bin/{n}"));
    assert_eq!(inode(&python("python")), inode(&python("python3")));
    assert_eq!(inode(&python("python")), inode(&python("python3.12")));
    assert_ne!(
        inode(&python("python")),
        inode(&at(&from, "runtimes/python-x/bin/python")),
        "no file of the install is linked"
    );
    assert_ne!(
        inode(&python("python")),
        inode(&at(&to, "runtimes/python-x/lib/libpython3.12.so")),
        "same size, other bytes"
    );
    assert_eq!(fs::read(at(&to, "runtimes/python-x/lib/libpython3.12.so")).unwrap(), large(2));
    assert_eq!((r.linked, r.cloned), (2, 0));
    assert_eq!(r.copied + r.linked, r.files);
    assert_eq!(r.written, r.bytes - 2 * large(1).len() as u64);
}

#[test]
fn a_finished_copy_is_not_made_again() {
    let t = Temp::new("again");
    let from = install(&t);
    let to = t.0.join("lane-runtime").join("k");
    stage_with(&plan(&from, &to), WAYS, &|| {}).unwrap();
    put(&from, "repo/added.ts", b"later");
    assert_eq!(stage_with(&plan(&from, &to), WAYS, &|| {}).unwrap(), Report::default());
    assert!(!at(&to, "repo/added.ts").exists());
}

#[cfg(unix)]
#[test]
fn only_a_folder_of_its_own_counts_as_a_finished_copy() {
    let t = Temp::new("notacopy");
    let from = install(&t);
    let root = t.0.join("lane-runtime");
    // Elsewhere: a folder that carries the marker, and what stands under a copy's name instead of a copy.
    put(&t.0, "elsewhere/.complete", b"{}");
    put(&t.0, "elsewhere/repo/bin/lucid-holder", b"not the holder");
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(t.0.join("elsewhere"), root.join("linked")).unwrap();
    std::os::unix::fs::symlink(t.0.join("nowhere"), root.join("dangling")).unwrap();
    put(&root, "file", b"a file");
    for name in ["linked", "dangling", "file"] {
        let to = root.join(name);
        let r = stage_with(&plan(&from, &to), WAYS, &|| {}).unwrap();
        assert!(r.made, "{name}");
        assert!(fs::symlink_metadata(&to).unwrap().is_dir(), "{name}");
        assert_eq!(fs::read(at(&to, "repo/bin/lucid-holder")).unwrap(), b"holder", "{name}");
    }
    assert_eq!(fs::read(at(&t.0, "elsewhere/repo/bin/lucid-holder")).unwrap(), b"not the holder");
    assert!(at(&t.0, "elsewhere/.complete").exists());
}

#[cfg(unix)]
#[test]
fn a_lock_that_is_a_link_is_refused() {
    let t = Temp::new("locklink");
    let from = install(&t);
    let root = t.0.join("lane-runtime");
    put(&t.0, "elsewhere/file", b"kept");
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(t.0.join("elsewhere").join("file"), root.join(LOCK)).unwrap();
    let e = stage_with(&plan(&from, &root.join("k")), WAYS, &|| {}).unwrap_err();
    assert!(e.to_string().contains("is not a regular file"), "{e}");
    assert_eq!(names(&root), [LOCK]);
}

#[test]
fn what_an_earlier_one_left_unfinished_is_never_used() {
    let t = Temp::new("left");
    let from = install(&t);
    let root = t.0.join("lane-runtime");
    // A killed stage's folder, and a finished copy an interrupted removal left without its marker.
    put(&root, "k.partial-1/repo/half", b"half");
    put(&root, "k/repo/stale", b"stale");
    put(&root, "other.partial-1/repo/half", b"another key's, not ours to judge");
    let r = stage_with(&plan(&from, &root.join("k")), WAYS, &|| {}).unwrap();
    assert!(r.made);
    assert!(!at(&root, "k/repo/stale").exists());
    assert_eq!(names(&root), [".stage.lock", "k", "other.partial-1"]);
}

#[test]
fn an_install_that_changes_while_it_is_read_leaves_no_copy() {
    let t = Temp::new("changed");
    let from = install(&t);
    let to = t.0.join("lane-runtime").join("k");
    let update = || put(&from, "repo/package.json", b"{\"version\":\"2\"}");
    let e = stage_with(&plan(&from, &to), COPY_ONLY, &update).unwrap_err();
    assert!(e.to_string().contains("changed while it was copied"), "{e}");
    assert_eq!(names(&t.0.join("lane-runtime")), [".stage.lock"]);
}

#[test]
fn a_file_removed_from_the_unfinished_copy_leaves_no_copy() {
    let t = Temp::new("removed");
    let from = install(&t);
    let to = t.0.join("lane-runtime").join("k");
    let partial = t.0.join("lane-runtime").join(format!("k.partial-{}", std::process::id()));
    // Another program's cleanup (an older engine sharing the data folder) deletes while this one copies.
    let remove = || fs::remove_file(at(&partial, "runtimes/bun")).unwrap();
    assert!(stage_with(&plan(&from, &to), WAYS, &remove).is_err());
    assert_eq!(names(&t.0.join("lane-runtime")), [".stage.lock"]);
}

#[cfg(unix)]
#[test]
fn a_copy_that_fails_leaves_nothing_behind() {
    use std::os::unix::fs::PermissionsExt;
    let t = Temp::new("failed");
    let from = install(&t);
    let unreadable = at(&from, "repo/harness/omp/security_extension.ts");
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    if File::open(&unreadable).is_ok() {
        return; // root reads anything
    }
    let to = t.0.join("lane-runtime").join("k");
    let e = stage_with(&plan(&from, &to), COPY_ONLY, &|| {}).unwrap_err();
    assert!(e.to_string().contains("security_extension.ts"), "{e}");
    assert_eq!(names(&t.0.join("lane-runtime")), [".stage.lock"]);
}

#[test]
fn two_at_once_make_one() {
    let t = Temp::new("two");
    let from = install(&t);
    for round in 0..20 {
        let to = t.0.join("lane-runtime").join(format!("k{round}"));
        let made: Vec<bool> = std::thread::scope(|s| {
            let one = || {
                stage_with(&plan(&from, &to), WAYS, &|| std::thread::sleep(std::time::Duration::from_millis(2)))
                    .unwrap()
                    .made
            };
            let (a, b) = (s.spawn(one), s.spawn(one));
            vec![a.join().unwrap(), b.join().unwrap()]
        });
        assert_eq!(made.iter().filter(|m| **m).count(), 1, "round {round}: {made:?}");
        assert!(to.join(COMPLETE).is_file());
    }
}

#[test]
fn only_paths_inside_the_install_can_be_planned() {
    let t = Temp::new("args");
    let d = t.0.to_string_lossy().into_owned();
    let args = |v: &[&str]| parse(v.iter().map(OsString::from).collect::<Vec<_>>().into_iter());
    assert!(args(&["--from", &d, "--to", "x", "--dir", "repo", "--file", "runtimes/bun"]).is_ok());
    for bad in ["..", "a/../../b", "/etc", ""] {
        assert!(args(&["--from", &d, "--to", "x", "--dir", bad]).is_err(), "{bad:?}");
    }
    assert!(args(&["--to", "x"]).is_err());
    assert!(args(&["--from", &d]).is_err());
    assert!(args(&["--from", "/definitely/not/here", "--to", "x"]).is_err());
    assert!(args(&["--from", &d, "--to", "x", "--what", "y"]).is_err());
}
