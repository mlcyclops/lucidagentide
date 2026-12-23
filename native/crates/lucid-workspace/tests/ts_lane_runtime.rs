// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/lane_runtime.test.ts plus characterization tests. Two TS tests are not here: one
// asserts what omp's own settings loader does without the overlay, one exercises `HolderPool`
// (desktop/lane_holder.ts, not ported). See PORTING.md.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::Tmp;
use lucid_workspace::lane_runtime::*;

struct Install {
    tmp: Tmp,
    resources: PathBuf,
    data: PathBuf,
}

/// A packaged install's `resources` folder with the files a lane runs and some it does not.
fn install() -> Install {
    let tmp = Tmp::new("lane");
    let rel = "Programs/LucidAgentIDE/resources";
    let file = |name: &str, body: &str| tmp.write(&format!("{rel}/{name}"), body);
    file("repo/package.json", r#"{"version":"0.0.0"}"#);
    file("repo/desktop/package.json", r#"{"version":"2.5.4-beta.4"}"#);
    for name in [
        "repo/bin/lucid-holder.exe",
        "repo/bin/lucid.exe",
        "repo/bin/lucid-appcontainer.exe",
        "mxc/win32-x64/wxc-exec.exe",
        "mxc/win32-x64/wxc-host-prep.exe",
        "repo/node_modules/.bin/omp.exe",
        "repo/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js",
        "repo/harness/omp/security_extension.ts",
        "repo/scanner-sidecar/server.py",
        "runtimes/bun.exe",
        "runtimes/uv-win32-x64.exe",
        "runtimes/python-win32-x64/python.exe",
    ] {
        file(name, name);
    }
    file("repo/bin/lucid-engine.exe", &"x".repeat(4096));
    let resources = PathBuf::from(under(tmp.path(), rel));
    let data = tmp.path().join("data");
    Install {
        tmp,
        resources,
        data,
    }
}

type Log = Arc<Mutex<Vec<String>>>;

fn runtime_logging(i: &Install, log: &Log) -> LaneRuntime {
    let log = Arc::clone(log);
    LaneRuntime::new(LaneRuntimeOptions {
        resources: i.resources.clone(),
        root: i.data.join("lane-runtime"),
        platform: "win32".into(),
        arch: "x64".into(),
        log: Box::new(move |line| log.lock().expect("log").push(line.to_owned())),
    })
}

fn runtime(i: &Install) -> LaneRuntime {
    runtime_logging(i, &Log::default())
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `parts` (`a/b/c`) under `p`, joined name by name so the host's separator stands between them.
fn under(p: &Path, parts: &str) -> String {
    let mut path = p.to_path_buf();
    path.extend(parts.split('/'));
    text(&path)
}

/// A lane's working folder with no venv of its own.
fn lane(i: &Install, name: &str) -> PathBuf {
    let cwd = i.data.join("lanes").join(name);
    std::fs::create_dir_all(&cwd).expect("mkdir");
    cwd
}

/// A Windows venv at `venv` whose pyvenv.cfg says it is built on the Python in `home`.
fn venv_at(venv: &Path, home: &str) {
    std::fs::create_dir_all(venv.join("Scripts")).expect("mkdir");
    std::fs::write(venv.join("Scripts/python.exe"), "venv launcher").expect("write");
    std::fs::write(
        venv.join("pyvenv.cfg"),
        format!("home = {home}\ninclude-system-site-packages = false\nversion = 3.12.7\n"),
    )
    .expect("write");
}

fn env_of(vars: &[(&str, &str)]) -> BTreeMap<OsString, OsString> {
    vars.iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

fn get<'a>(env: &'a BTreeMap<OsString, OsString>, key: &str) -> Option<&'a str> {
    env.get(std::ffi::OsStr::new(key)).and_then(|v| v.to_str())
}

const DELIMITER: &str = if cfg!(windows) { ";" } else { ":" };

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[test]
fn ts_lane_runtime_a_packaged_installs_resources_folder_does_a_source_checkout_does_not() {
    let i = install();
    assert_eq!(
        install_resources(&i.resources.join("repo")),
        Some(i.resources.clone())
    );
    assert_eq!(
        install_resources(&std::env::temp_dir().join("lucidagentide")),
        None
    );
    i.tmp.mkdir("bare/resources/repo");
    assert_eq!(
        install_resources(&i.tmp.path().join("bare/resources/repo")),
        None
    );
}

#[test]
fn ts_lane_runtime_carries_what_a_held_lane_runs_not_the_ides_own_binaries_and_is_made_once() {
    let i = install();
    let log = Log::default();
    let rt = runtime_logging(&i, &log);
    let (version, hash) = rt.key().rsplit_once('-').expect("key");
    assert_eq!(version, "2.5.4-beta.4");
    assert!(
        hash.len() == 10 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "{hash}"
    );
    let dir = rt.prepare().expect("copied");
    assert_eq!(dir, rt.dir());
    for rel in [
        "repo/bin/lucid-holder.exe",
        "repo/node_modules/.bin/omp.exe",
        "repo/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js",
        "repo/harness/omp/security_extension.ts",
        "repo/scanner-sidecar/server.py",
        "runtimes/bun.exe",
        "runtimes/python-win32-x64/python.exe",
        "repo/bin/lucid-appcontainer.exe",
        "mxc/win32-x64/wxc-exec.exe",
    ] {
        assert!(dir.join(rel).exists(), "{rel} missing");
    }
    for rel in [
        "repo/bin/lucid-engine.exe",
        "repo/bin/lucid.exe",
        "runtimes/uv-win32-x64.exe",
        "mxc/win32-x64/wxc-host-prep.exe",
    ] {
        assert!(!dir.join(rel).exists(), "{rel} copied");
    }
    assert_eq!(
        rt.holder_in(&dir),
        Some(dir.join("repo/bin/lucid-holder.exe"))
    );
    let again = runtime_logging(&i, &log);
    assert_eq!(again.prepare(), Some(dir));
    let copies = log
        .lock()
        .expect("log")
        .iter()
        .filter(|l| l.contains("copied"))
        .count();
    assert_eq!(copies, 1);
    assert_eq!(names(&i.data.join("lane-runtime")), [rt.key()]);
}

#[cfg(windows)]
#[test]
fn ts_lane_runtime_on_windows_every_folder_of_the_copy_is_readable_by_containers_as_the_install_folder_is()
 {
    let i = install();
    let dir = runtime(&i).prepare().expect("copied");
    let deep = dir.join("repo/node_modules/@oh-my-pi/pi-coding-agent/dist");
    let acl = std::process::Command::new("icacls")
        .arg(deep)
        .output()
        .expect("icacls");
    assert!(
        String::from_utf8_lossy(&acl.stdout).contains("ALL APPLICATION PACKAGES:(I)(OI)(CI)(RX)")
    );
}

#[test]
fn ts_lane_runtime_a_held_lanes_command_arguments_and_path_variables_point_at_the_copy_only_where_the_copy_has_the_file()
 {
    let i = install();
    let rt = runtime(&i);
    let dir = rt.prepare().expect("copied");
    let r = &i.resources;
    let omp = under(r, "repo/node_modules/.bin/omp.exe");
    let gate = under(r, "repo/harness/omp/security_extension.ts");
    let lucid = under(r, "repo/bin/lucid.exe");
    let other = under(&std::env::temp_dir(), "elsewhere/tool.exe");
    let shouted = format!("{}{}", text(r).to_uppercase(), &omp[text(r).len()..]);
    let args = ["acp", "-e", &gate, "--note", &lucid].map(str::to_owned);
    let path = [
        under(r, "runtimes"),
        under(r, "repo/bin"),
        "C:\\Windows\\System32".to_owned(),
    ];
    let env = env_of(&[
        ("PATH", &path.join(DELIMITER)),
        (
            "SCANNER_PYTHON",
            &under(r, "runtimes/python-win32-x64/python.exe"),
        ),
        ("LUCID_BUN_BIN", &under(r, "runtimes/bun.exe")),
        ("OTHER", &other),
    ]);
    let m = rt.map(&dir, &shouted, &args, &env, &lane(&i, "work"));
    assert_eq!(m.cmd, under(&dir, "repo/node_modules/.bin/omp.exe"));
    assert_eq!(
        m.args,
        [
            "acp",
            "-e",
            &under(&dir, "repo/harness/omp/security_extension.ts"),
            "--note",
            &lucid
        ]
    );
    let mapped_path = [
        under(&dir, "runtimes"),
        under(&dir, "repo/bin"),
        "C:\\Windows\\System32".to_owned(),
    ];
    // On a unix host the delimiter is `:`, which the drive colon of the last entry also splits on;
    // rejoining gives the same text.
    assert_eq!(
        get(&m.env, "PATH"),
        Some(mapped_path.join(DELIMITER).as_str())
    );
    assert_eq!(
        get(&m.env, "SCANNER_PYTHON"),
        Some(under(&dir, "runtimes/python-win32-x64/python.exe").as_str())
    );
    assert_eq!(
        get(&m.env, "LUCID_BUN_BIN"),
        Some(under(&dir, "runtimes/bun.exe").as_str())
    );
    assert_eq!(get(&m.env, "OTHER"), Some(other.as_str()));
}

#[test]
fn ts_lane_runtime_the_copy_carries_an_omp_overlay_naming_the_copys_own_python_never_the_install_folders()
 {
    let i = install();
    let dir = runtime(&i).prepare().expect("copied");
    let body = std::fs::read_to_string(dir.join(PYTHON_OVERLAY)).expect("overlay");
    assert_eq!(
        body,
        python_overlay_yaml(&under(&dir, "runtimes/python-win32-x64/python.exe"))
    );
    // As the overlay writes it, so that Windows backslashes are escaped here too.
    let folder = serde_json::Value::String(text(&i.resources)).to_string();
    assert!(!body.contains(folder.trim_matches('"')), "{body}");
}

#[test]
fn ts_lane_runtime_a_lane_with_no_venv_of_its_own_omps_kernel_interpreter_is_the_copys_python_exe_not_under_the_install()
 {
    let i = install();
    let rt = runtime(&i);
    let dir = rt.prepare().expect("copied");
    let cwd = lane(&i, "work");
    i.tmp.write("data/someone-elses.yml", "{}\n");
    let earlier = under(&i.data, "someone-elses.yml");
    let env = env_of(&[
        ("PATH", &under(&i.resources, "runtimes/python-win32-x64")),
        ("PI_CONFIG_FILES", &earlier),
    ]);
    let omp = under(&i.resources, "repo/node_modules/.bin/omp.exe");
    let m = rt.map(&dir, &omp, &["acp".to_owned()], &env, &cwd);
    let overlay = under(&dir, PYTHON_OVERLAY);
    assert_eq!(
        get(&m.env, "PI_CONFIG_FILES"),
        Some([earlier, overlay.clone()].join(DELIMITER).as_str())
    );
    assert_eq!(
        get(&m.env, "PATH"),
        Some(under(&dir, "runtimes/python-win32-x64").as_str())
    );
    // The interpreter the overlay names exists, in the copy.
    let python = under(&dir, "runtimes/python-win32-x64/python.exe");
    let body = std::fs::read_to_string(overlay).expect("overlay");
    let interpreter = serde_json::Value::String(python.clone()).to_string();
    assert!(
        body.contains(&format!("interpreter: {interpreter}")),
        "{body}"
    );
    assert!(Path::new(&python).exists(), "{python}");
}

#[test]
fn ts_lane_runtime_a_lane_whose_own_venv_omp_would_pick_first_keeps_it_unless_that_venv_is_built_on_the_installs_python()
 {
    let i = install();
    let rt = runtime(&i);
    let dir = rt.prepare().expect("copied");
    let overlay = under(&dir, PYTHON_OVERLAY);
    let omp = under(&i.resources, "repo/node_modules/.bin/omp.exe");
    let elsewhere = under(&i.data, "user-python");
    let config = |env: &[(&str, &str)], cwd: &Path| {
        let m = rt.map(&dir, &omp, &[], &env_of(env), cwd);
        get(&m.env, "PI_CONFIG_FILES").map(str::to_owned)
    };

    let own = lane(&i, "own");
    venv_at(&own.join(".venv"), &elsewhere);
    assert_eq!(config(&[], &own), None);

    let active = i.data.join("active-venv");
    venv_at(&active, &elsewhere);
    let plain = lane(&i, "plain");
    assert_eq!(config(&[("VIRTUAL_ENV", &text(&active))], &plain), None);

    let pinned = lane(&i, "pinned");
    venv_at(
        &pinned.join("venv"),
        &under(&i.resources, "runtimes/python-win32-x64"),
    );
    assert_eq!(config(&[], &pinned), Some(overlay.clone()));
    let gone = under(&i.data, "gone");
    assert_eq!(config(&[("VIRTUAL_ENV", &gone)], &plain), Some(overlay));
}

#[test]
fn ts_lane_runtime_a_copy_made_before_this_change_no_overlay_adds_nothing() {
    let i = install();
    let rt = runtime(&i);
    let dir = rt.prepare().expect("copied");
    std::fs::remove_file(dir.join(PYTHON_OVERLAY)).expect("remove");
    let omp = under(&i.resources, "repo/node_modules/.bin/omp.exe");
    let m = rt.map(&dir, &omp, &[], &env_of(&[]), &lane(&i, "work"));
    assert_eq!(get(&m.env, "PI_CONFIG_FILES"), None);
}

#[test]
fn ts_lane_runtime_a_new_build_gets_its_own_copy_cleanup_keeps_the_current_one_and_any_a_held_lane_uses()
 {
    let i = install();
    let first = runtime(&i);
    first.prepare().expect("first");
    std::fs::write(
        i.resources.join("runtimes/bun.exe"),
        "a newer bun, another size",
    )
    .expect("write");
    let second = runtime(&i);
    assert_ne!(second.key(), first.key());
    second.prepare().expect("second");
    let partial = format!("{}.partial-1", second.key());
    i.tmp.mkdir("data/lane-runtime/old-1234567890");
    i.tmp.mkdir(&format!("data/lane-runtime/{partial}"));

    let mut removed = second.cleanup(&HashSet::from([first.key().to_owned()]));
    removed.sort();
    let mut stale = vec![partial, "old-1234567890".to_owned()];
    stale.sort();
    assert_eq!(removed, stale);
    let mut kept = vec![first.key().to_owned(), second.key().to_owned()];
    kept.sort();
    assert_eq!(names(&i.data.join("lane-runtime")), kept);
    assert_eq!(second.cleanup(&HashSet::new()), [first.key()]);
    assert_eq!(names(&i.data.join("lane-runtime")), [second.key()]);
}

#[test]
fn char_lane_runtime_a_copy_without_its_complete_marker_is_made_again() {
    let i = install();
    let rt = runtime(&i);
    let dir = rt.prepare().expect("copied");
    std::fs::remove_file(dir.join(".complete")).expect("marker");
    std::fs::remove_file(dir.join("runtimes/bun.exe")).expect("bun");
    std::fs::write(dir.join("left-over"), "x").expect("write");
    assert_eq!(runtime(&i).prepare(), Some(dir.clone()));
    assert!(dir.join("runtimes/bun.exe").exists(), "not copied again");
    assert!(!dir.join("left-over").exists(), "the old copy was kept");
}

// ---- characterization ----

#[test]
fn char_lane_runtime_cleanup_keeps_this_process_partial_and_removes_stray_files() {
    let i = install();
    let rt = runtime(&i);
    let mine = format!("x.partial-{}", std::process::id());
    i.tmp.mkdir(&format!("data/lane-runtime/{mine}"));
    i.tmp.write("data/lane-runtime/stray", "file");
    assert_eq!(rt.cleanup(&HashSet::new()), ["stray"]);
    assert_eq!(names(&i.data.join("lane-runtime")), [mine]);
}

#[test]
fn char_lane_runtime_a_failed_copy_is_reported_and_tried_again() {
    let i = install();
    i.tmp
        .write("data", "a file where the data folder should be");
    let log = Log::default();
    let rt = runtime_logging(&i, &log);
    assert_eq!(rt.prepare(), None);
    assert!(log.lock().expect("log")[0].contains("lane runtime copy failed"));
    std::fs::remove_file(&i.data).expect("remove");
    assert_eq!(rt.prepare(), Some(rt.dir()));
}

#[test]
fn char_lane_runtime_a_doubled_separator_stays_inside_the_copy() {
    let i = install();
    let rt = runtime(&i);
    let dir = rt.prepare().expect("copied");
    let resources = text(&i.resources);
    let sep = std::path::MAIN_SEPARATOR;
    let mut written = vec![
        format!("{resources}{sep}{sep}runtimes"),
        format!("{resources}//runtimes"),
    ];
    // Windows takes `/` for a separator too, also inside the install folder's own path.
    if cfg!(windows) {
        written.push(format!("{resources}\\/runtimes"));
        written.push(format!("{resources}\\runtimes").replace('\\', "/"));
    }
    for p in written {
        assert_eq!(rt.map_path(&p, &dir), under(&dir, "runtimes"), "{p}");
    }
}

#[test]
fn char_lane_runtime_debug_never_prints_arguments_or_environment() {
    let i = install();
    let rt = runtime(&i);
    let m = rt.map(
        &rt.dir(),
        "omp",
        &["--token=hunter2".to_owned()],
        &env_of(&[("API_KEY", "hunter3")]),
        &lane(&i, "work"),
    );
    assert!(!format!("{m:?}").contains("hunter"), "{m:?}");
}

#[test]
fn char_lane_runtime_for_engine_needs_a_data_root_and_honours_the_opt_out() {
    let none = |_: &str| None;
    assert!(LaneRuntime::for_engine(none, Box::new(|_| {})).is_none());
    let opted_out = |name: &str| {
        Some(OsString::from(match name {
            "LUCID_LANE_RUNTIME" => "install",
            _ => "/data",
        }))
    };
    assert!(LaneRuntime::for_engine(opted_out, Box::new(|_| {})).is_none());
}
