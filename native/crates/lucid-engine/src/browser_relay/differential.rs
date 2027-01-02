// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! This module against the real TypeScript one (`desktop/browser_relay_host.ts`): the same calls, one after the other,
//! on a home at the same place that began the same. Every result and every file below the home is compared. The omp is
//! a made-up shell script; nothing outside the temporary folders is read or written.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use lucid_policy::managed_config::{BrowserRelayMode, BrowserRelayPolicy, PolicySources};
use serde_json::{Value, json};

use crate::internal::RelayHost;

use super::*;
use crate::internal::CallError;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
const ID: &str = "abcdefghijklmnopabcdefghijklmnop";

/// One call of the TypeScript module.
const SCRIPT: &str = r#"
const R = await import(process.env.REPO + "/desktop/browser_relay_host.ts");
const { writeFileSync } = await import("node:fs");
const op = JSON.parse(process.env.OP);
const deps = { ...R.realRelayHostDeps({ home: process.env.HOME, ompBin: () => op.omp, hostCommand: () => op.command, beside: op.beside }), platform: op.platform };
let out;
try {
  out = op.kind === "status" ? await R.relayHostStatus(deps, op.policy)
    : op.kind === "install" ? await R.installRelayHost(deps, op.policy, op.opts)
    : await R.autoRegisterRelayHost(deps, op.policy);
} catch (e) {
  if (!(e instanceof R.RelayInstallRefused)) throw e;
  out = { refused: e.message };
}
writeFileSync(process.env.OUTPUT, JSON.stringify(out));
"#;

/// The pure functions of the TypeScript module.
const PURE: &str = r#"
const R = await import(process.env.REPO + "/desktop/browser_relay_host.ts");
const { writeFileSync } = await import("node:fs");
const c = JSON.parse(process.env.OP);
writeFileSync(process.env.OUTPUT, JSON.stringify({
  ids: c.paths.map(([p, os]) => R.extensionIdForPath(p, os)),
  launchers: c.commands.map(([os, argv]) => R.launcherText(os, argv)),
  parsed: c.texts.map(([os, t]) => R.parseLauncher(t, os)),
  manifests: c.manifests.map(([l, ids]) => R.manifestText(l, ids)),
  read: c.read.map((t) => R.parseManifest(t)),
  reg: c.reg.map((t) => R.parseRegDefault(t)),
  gated: c.gated.map(([argv, gated, os]) => R.launcherGated(argv, gated, os)),
}));
"#;

/// Made up: what `omp browser-relay install [--no-chrome] --dir D` leaves, and ways it fails.
const FAKE_OMP: &str = r##"#!/bin/sh
for a; do dir=$a; done
echo "args: $*"
case "$dir" in
  */fails) printf 'one\ntwo\r\nthree\nfour\nfive\nsix\n' ; echo "no disk  " >&2; exit 3 ;;
  */killed) kill -9 $$ ;;
esac
mkdir -p "$dir" "$HOME/.omp/browser-relay"
echo '{"manifest_version":3}' > "$dir/manifest.json"
host="$HOME/.omp/browser-relay/native-host"
printf "#!/bin/sh\nexec '%s' 'browser-relay' 'native-host'\n" "$0" > "$host"
id=$(printf %s "$dir" | { sha256sum 2>/dev/null || shasum -a 256; } | cut -c1-32 | tr 0-9a-f a-p)
for b in "$HOME/.config/google-chrome" "$HOME/Library/Application Support/Chromium"; do
  mkdir -p "$b/NativeMessagingHosts"
  printf '{"name":"sh.omp.browser","path":"%s","allowed_origins":["chrome-extension://%s/"]}\n' "$host" "$id" > "$b/NativeMessagingHosts/sh.omp.browser.json"
done
# Registered its own launcher, then failed.
case "$dir" in */half) exit 3 ;; esac
"##;

/// Temporary folders: `home` is the one both sides work on, the rest is beside it.
struct Temp {
    root: PathBuf,
}

impl Drop for Temp {
    fn drop(&mut self) {
        open_up(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Makes read-only folders removable again.
fn open_up(dir: &Path) {
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o755));
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            open_up(&entry.path());
        }
    }
}

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("lucid-relay-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("temporary folder");
        let root = fs::canonicalize(root).expect("temporary folder");
        let temp = Self { root };
        fs::write(temp.omp(), FAKE_OMP).expect("fake omp");
        fs::set_permissions(temp.omp(), fs::Permissions::from_mode(0o755)).expect("fake omp");
        temp
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn at(&self, name: &str) -> String {
        self.home().join(name).to_string_lossy().into_owned()
    }

    fn omp(&self) -> String {
        self.root.join("omp").to_string_lossy().into_owned()
    }

    fn env(&self, more: &[(&str, String)]) -> HashMap<String, String> {
        let mut env = HashMap::from([
            (
                "HOME".to_owned(),
                self.home().to_string_lossy().into_owned(),
            ),
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
            (
                "LUCID_DATA_ROOT".to_owned(),
                self.root.join("data").to_string_lossy().into_owned(),
            ),
        ]);
        env.extend(more.iter().map(|(k, v)| ((*k).to_owned(), v.clone())));
        env
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.home().join(name);
        fs::create_dir_all(path.parent().expect("below home")).expect("folder");
        fs::write(path, text).expect("file");
    }

    /// Every entry below the home: its kind, mode and content.
    fn files(&self) -> Vec<String> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).expect("readable").flatten() {
                let path = entry.path();
                let name = path
                    .strip_prefix(base)
                    .expect("below")
                    .display()
                    .to_string();
                // Bun's own cache.
                if name == ".bun" {
                    continue;
                }
                let meta = fs::symlink_metadata(&path).expect("entry");
                let mode = meta.permissions().mode() & 0o7777;
                if meta.is_symlink() {
                    let to = fs::read_link(&path).expect("link");
                    out.push(format!("{name} -> {}", to.display()));
                } else if meta.is_dir() {
                    out.push(format!("{name}/ {mode:o}"));
                    walk(&path, base, out);
                } else {
                    let text = fs::read(&path).expect("readable");
                    out.push(format!(
                        "{name} {mode:o} {:?}",
                        String::from_utf8_lossy(&text)
                    ));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.home(), &self.home(), &mut out);
        out.sort();
        out
    }
}

/// The path of Bun: by its name alone it would be looked up on the made-up PATH it runs with.
fn bun_path() -> OsString {
    std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH").expect("a PATH"))
            .map(|dir| dir.join("bun"))
            .find(|bun| bun.is_file())
            .expect("bun on PATH")
            .into_os_string()
    })
}

fn bun(temp: &Temp, script: &str, env: &HashMap<String, String>, op: &Value) -> Value {
    let output = temp.root.join("output");
    let ran = Command::new(bun_path())
        .args(["-e", script])
        .env_clear()
        .envs(env)
        .env("REPO", REPO)
        .env("OP", op.to_string())
        .env("OUTPUT", &output)
        // On macOS Bun keeps its cache in `~/Library`, among the files that are compared.
        .env("BUN_RUNTIME_TRANSPILER_CACHE_PATH", "0")
        .current_dir(&temp.root)
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    serde_json::from_slice(&fs::read(output).expect("an answer")).expect("JSON")
}

/// What a call is made with, on both sides.
#[derive(Clone)]
struct With {
    platform: &'static str,
    mode: BrowserRelayMode,
    folder: Option<String>,
    beside: bool,
    /// `None`: the fake one.
    omp: Option<String>,
    command: Option<Vec<String>>,
    env: Vec<(&'static str, String)>,
}

impl Default for With {
    fn default() -> Self {
        Self {
            platform: "linux",
            mode: BrowserRelayMode::User,
            folder: None,
            beside: false,
            omp: None,
            command: Some(vec![
                "/opt/made-up/it's bun".to_owned(),
                "/opt/made-up/lucid_acp.ts".to_owned(),
            ]),
            env: Vec::new(),
        }
    }
}

#[derive(Clone)]
enum Call {
    Status,
    Install(Option<String>, bool),
    Auto,
}

impl With {
    fn policy(&self) -> BrowserRelayPolicy {
        BrowserRelayPolicy {
            mode: self.mode,
            extension_dir: self.folder.clone(),
            managed: self.folder.is_some() || self.mode != BrowserRelayMode::User,
        }
    }

    fn typescript(&self, temp: &Temp, call: &Call) -> Value {
        let policy = self.policy();
        let mut op = json!({
            "platform": self.platform,
            "policy": {
                "mode": match self.mode {
                    BrowserRelayMode::Off => "off",
                    BrowserRelayMode::User => "user",
                    BrowserRelayMode::Auto => "auto",
                },
                "extensionDir": policy.extension_dir,
                "managed": policy.managed,
            },
            "beside": self.beside,
            "omp": self.omp.clone().unwrap_or_else(|| temp.omp()),
            "command": self.command,
        });
        match call {
            Call::Status => op["kind"] = "status".into(),
            Call::Auto => op["kind"] = "auto".into(),
            Call::Install(folder, load) => {
                op["kind"] = "install".into();
                op["opts"] = json!({ "loadIntoChrome": load });
                if let Some(folder) = folder {
                    op["opts"]["extensionDir"] = folder.as_str().into();
                }
            }
        }
        bun(temp, SCRIPT, &temp.env(&self.env), &op)
    }

    fn relay(&self, temp: &Temp) -> BrowserRelay {
        let mut env = temp.env(&self.env);
        if self.beside {
            env.insert("LUCID_JOB_TASK_OWNER".to_owned(), "made-up".to_owned());
        }
        let host = RelayHost {
            host_command: self.command.clone(),
            omp_bin: Some(self.omp.clone().unwrap_or_else(|| temp.omp())),
            failed: None,
        };
        let mut relay = BrowserRelay::new(
            &temp.home(),
            &temp.root,
            env,
            PolicySources::from_process(),
            Box::new(move |_| Ok(host.clone())),
        );
        relay.platform = self.platform;
        relay.policy.set(self.policy()).expect("not read yet");
        relay
    }

    fn rust(&self, temp: &Temp, call: &Call) -> Value {
        let relay = self.relay(temp);
        let policy = relay.policy();
        let done = match call {
            Call::Status => relay.status(policy).map(|s| json!(s)),
            Call::Install(folder, load) => relay
                .install(policy, folder.as_deref(), *load)
                .map(|r| json!(r)),
            Call::Auto => relay.auto_register().map(|r| json!(r)),
        };
        match done {
            Ok(value) => value,
            Err(Stop::Refused(why)) => json!({ "refused": why }),
            Err(Stop::NoOmp(why)) => panic!("no omp: {why}"),
            Err(Stop::Engine(e)) => panic!("engine: {e}"),
        }
    }
}

/// Runs the calls with the TypeScript module and then with this one, each on a home that `prepare` began, and compares
/// what every call answered and left. Gives the answers.
fn both(temp: &Temp, prepare: impl Fn(&Temp), calls: &[(With, Call)]) -> Vec<Value> {
    let run = |side: fn(&With, &Temp, &Call) -> Value| {
        open_up(&temp.home());
        let _ = fs::remove_dir_all(temp.home());
        fs::create_dir_all(temp.home()).expect("home");
        prepare(temp);
        calls
            .iter()
            .map(|(with, call)| (side(with, temp, call), temp.files()))
            .collect::<Vec<_>>()
    };
    let theirs = run(With::typescript);
    let ours = run(With::rust);
    for (n, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
        assert_eq!(ours.0, theirs.0, "the answer of call {n}");
        assert_eq!(ours.1, theirs.1, "the files after call {n}");
    }
    ours.into_iter().map(|(answer, _)| answer).collect()
}

fn usual() -> Vec<(With, Call)> {
    let with = With::default();
    [
        Call::Status,
        Call::Auto,
        Call::Install(None, false),
        Call::Status,
        Call::Install(None, true),
        Call::Auto,
    ]
    .map(|call| (with.clone(), call))
    .into()
}

#[test]
fn a_host_is_installed_and_pointed_at_the_gated_launcher() {
    let answers = both(&Temp::new(), |_| {}, &usual());
    assert_eq!(answers[2]["ok"], true, "{}", answers[2]);
    assert_eq!(answers[3]["state"], "ready", "{}", answers[3]);
    assert_eq!(answers[3]["launcherGated"], true);

    let mut mac = usual();
    for (with, _) in &mut mac {
        with.platform = "darwin";
        with.mode = BrowserRelayMode::Auto;
    }
    let answers = both(&Temp::new(), |_| {}, &mac);
    assert_eq!(answers[1]["ran"], true, "{}", answers[1]);
    assert_eq!(answers[5]["reason"], "already registered");
}

#[test]
fn a_read_only_folder_gets_the_host_only() {
    let temp = Temp::new();
    let with = With {
        folder: Some(temp.at("admin/extension")),
        ..With::default()
    };
    let calls = [
        Call::Install(Some("/somewhere/else".to_owned()), false),
        Call::Status,
    ]
    .map(|call| (with.clone(), call));
    let prepare = |temp: &Temp| {
        temp.write("admin/extension/manifest.json", "{}");
        fs::set_permissions(
            temp.at("admin/extension"),
            fs::Permissions::from_mode(0o555),
        )
        .expect("read-only");
        temp.write(
            ".omp/browser-relay/installs.json",
            r#"{"installs":[{"dir":"/made/up/other"},{"dir":7},{}]}"#,
        );
        temp.write(".omp/browser-relay/native-host", "omp's own\n");
        temp.write(
            ".config/chromium/NativeMessagingHosts/sh.omp.browser.json",
            &format!(
                r#"{{"name":"sh.omp.browser","allowed_origins":["chrome-extension://{ID}","x",3]}}"#
            ),
        );
    };
    both(&temp, prepare, &calls);
}

#[test]
fn omp_that_fails_is_reported_alike() {
    let not_executable = With {
        omp: Some("/etc/hostname".to_owned()),
        ..With::default()
    };
    let missing = With {
        omp: Some("/nonexistent/omp".to_owned()),
        ..With::default()
    };
    let temp = Temp::new();
    let calls = [
        (
            With::default(),
            Call::Install(Some(temp.at("fails")), false),
        ),
        (
            With::default(),
            Call::Install(Some(temp.at("killed")), false),
        ),
        (missing, Call::Install(None, false)),
        (not_executable, Call::Install(None, false)),
    ];
    both(&temp, |_| {}, &calls);
}

#[test]
fn refusals_are_alike() {
    let off = With {
        mode: BrowserRelayMode::Off,
        ..With::default()
    };
    let beside = With {
        beside: true,
        ..With::default()
    };
    let elsewhere = With {
        platform: "freebsd",
        ..With::default()
    };
    let bare = With {
        omp: Some("omp".to_owned()),
        ..With::default()
    };
    let mut calls = Vec::new();
    for with in [off, beside, elsewhere] {
        for call in [Call::Status, Call::Install(None, false), Call::Auto] {
            calls.push((with.clone(), call));
        }
    }
    calls.push((
        With::default(),
        Call::Install(Some("relative/folder".to_owned()), false),
    ));
    calls.push((bare, Call::Install(None, false)));
    let answers = both(&Temp::new(), |_| {}, &calls);
    assert!(answers[1]["refused"].is_string(), "{}", answers[1]);
}

#[test]
fn no_gated_launcher_command_is_said() {
    let with = With {
        command: None,
        ..With::default()
    };
    let calls = [Call::Install(None, false), Call::Status, Call::Auto].map(|c| (with.clone(), c));
    both(&Temp::new(), |_| {}, &calls);
}

#[test]
fn a_damaged_host_is_read_and_repaired_alike() {
    let manifest = ".config/google-chrome/NativeMessagingHosts/sh.omp.browser.json";
    for (text, launcher) in [
        ("not json", None),
        (r#"{"name":"another","path":"x"}"#, None),
        (r#"{"name":"sh.omp.browser","path":""}"#, None),
        (r#"{"name":"sh.omp.browser","path":"LAUNCHER"}"#, None),
        (
            r#"{"name":"sh.omp.browser","path":"LAUNCHER"}"#,
            Some("#!/bin/sh\necho hello\n"),
        ),
        (
            r#"{"name":"sh.omp.browser","path":"LAUNCHER"}"#,
            Some("#!/bin/sh\nexec '/usr/bin/omp' 'browser-relay' 'native-host'\n"),
        ),
    ] {
        let temp = Temp::new();
        let auto = With {
            mode: BrowserRelayMode::Auto,
            ..With::default()
        };
        let calls = [
            (With::default(), Call::Status),
            (With::default(), Call::Auto),
            (auto, Call::Auto),
        ];
        let prepare = |temp: &Temp| {
            temp.write(manifest, &text.replace("LAUNCHER", &temp.at("launcher")));
            if let Some(launcher) = launcher {
                temp.write("launcher", launcher);
            }
        };
        both(&temp, prepare, &calls);
    }
}

#[test]
fn endpoints_and_other_places_are_read_alike() {
    let temp = Temp::new();
    let with = With {
        env: vec![
            ("XDG_CONFIG_HOME", temp.at("xdg")),
            ("PI_CONFIG_DIR", ".made-up".to_owned()),
        ],
        ..With::default()
    };
    let me = std::process::id();
    let prepare = |temp: &Temp| {
        for name in [
            format!("{me}-4000"),
            format!("{me}-0"),
            format!("{me}-70000"),
            format!("{me}-4000x"),
            "1-80".to_owned(),
            "999999999-81".to_owned(),
            "99999999999-82".to_owned(),
            "x-83".to_owned(),
        ] {
            temp.write(&format!(".made-up/browser-relay/endpoints/{name}"), "");
        }
        temp.write(
            "xdg/chromium/NativeMessagingHosts/sh.omp.browser.json",
            "{}",
        );
    };
    let calls = [Call::Status, Call::Install(None, false), Call::Status].map(|c| (with.clone(), c));
    let answers = both(&temp, prepare, &calls);
    // In a container the first process can be this user's too. It counts then, in both.
    let mut endpoints = answers[0]["endpoints"].as_array().expect("a list").clone();
    endpoints.retain(|at| at != "http://127.0.0.1:80");
    assert_eq!(endpoints, ["http://127.0.0.1:4000"], "{}", answers[0]);
}

#[test]
fn links_and_odd_folders_are_treated_alike() {
    let temp = Temp::new();
    let manifest = ".config/chromium/NativeMessagingHosts/sh.omp.browser.json";
    let prepare = |temp: &Temp| {
        temp.write("real/kept", "kept\n");
        symlink(temp.at("real"), temp.at("linked")).expect("link");
        temp.write("outside", "outside\n");
        let place = temp.home().join(manifest);
        fs::create_dir_all(place.parent().expect("folder")).expect("folder");
        symlink(temp.at("outside"), place).expect("link");
        temp.write("file", "");
    };
    let calls = [
        Call::Install(Some(format!("{}/../linked/./ext/", temp.at("real"))), false),
        Call::Install(Some(temp.at("file/below")), false),
        Call::Status,
    ]
    .map(|c| (With::default(), c));
    both(&temp, prepare, &calls);
    assert_eq!(
        fs::read_to_string(temp.at("outside")).expect("there"),
        "outside\n"
    );
}

/// A link waiting at the name a file is staged at, or probed with, is removed and never written through.
#[test]
fn a_link_at_a_staged_name_is_not_written_through() {
    let temp = Temp::new();
    fs::create_dir_all(temp.home()).expect("home");
    temp.write("outside", "outside\n");
    temp.write("ext/keep", "");
    let staged = format!("ext/.lucid-write-probe-{}", std::process::id());
    symlink(temp.at("outside"), temp.at(&staged)).expect("link");
    assert!(can_write(&temp.at("ext")));
    let staged = format!("manifest.{}.tmp", std::process::id());
    symlink(temp.at("outside"), temp.at(&staged)).expect("link");
    write_file(&temp.at("manifest"), "new\n", 0o666).expect("written");
    assert_eq!(
        fs::read_to_string(temp.at("outside")).expect("there"),
        "outside\n"
    );
    assert_eq!(
        fs::read_to_string(temp.at("manifest")).expect("there"),
        "new\n"
    );
}

#[test]
fn the_texts_are_read_and_written_alike() {
    let paths = [
        ("/made/up/ext", "linux"),
        ("/made/üp/ext 😀", "darwin"),
        (r"c:\made\up", "win32"),
        (r"C:\made\up", "win32"),
        (r"\\host\share", "win32"),
        ("é:x", "win32"),
    ];
    let commands = [
        ("linux", vec!["/a b/bun", "it's", "100%"]),
        ("win32", vec![r"C:\a b\bun.exe", "100% sure", "it's"]),
    ];
    let texts = [
        (
            "linux",
            "#!/bin/sh\r\nexec '/a' 'browser-relay' 'native-host'\r\n",
        ),
        (
            "linux",
            "exec \nexec /a\\ b\t\"c\" browser-relay native-host",
        ),
        ("linux", "exec 'open 'browser-relay' 'native-host'"),
        ("linux", "exec browser-relay native-host"),
        ("linux", "exec a '' browser-relay native-host\\"),
        ("linux", "nothing"),
        (
            "win32",
            "@echo off\r\n\"C:\\bun\" \"100%%\" \"browser-relay\" \"native-host\"\r\n",
        ),
        (
            "win32",
            "\"a\" \"browser-relay\" \"native-host\" \"open\r\n",
        ),
        ("win32", "\"browser-relay\" \"native-host\""),
    ];
    let manifests = [
        ("/made/up/\"launcher\"\u{1}", vec![ID, "b", ID, "a"]),
        (r"C:\x", vec![]),
    ];
    let good = format!(
        r#"{{"name":"sh.omp.browser","path":"/p","allowed_origins":["chrome-extension://{ID}/","chrome-extension://{ID}//"]}}"#
    );
    let read = [
        good.as_str(),
        "null",
        "[]",
        r#"{"name":"sh.omp.browser","path":4,"allowed_origins":"x"}"#,
    ];
    let reg = [
        "\r\nHKEY\\x\r\n    (Default)    REG_SZ    C:\\a b\\m.json  \r\n\r\n",
        "    <NO NAME>\tREG_SZ\tC:\\m.json\n",
        "    (Par défaut)    REG_SZ    D:\\m.json",
        "    other    REG_SZ    D:\\m.json",
        "(Default)    REG_SZ    x",
    ];
    let gated = [
        (vec!["/a//b", "c/"], Some(vec!["/a/b", "c/"]), "linux"),
        (vec!["/A"], Some(vec!["/a"]), "linux"),
        (vec![r"C:/Bun.exe"], Some(vec![r"c:\bun.exe"]), "win32"),
        (vec!["a"], Some(vec!["a", "b"]), "linux"),
        (vec!["a"], None, "linux"),
    ];
    let temp = Temp::new();
    fs::create_dir_all(temp.home()).expect("home");
    let cases = json!({
        "paths": paths, "commands": commands, "texts": texts, "manifests": manifests, "read": read, "reg": reg,
        "gated": gated,
    });
    let theirs = bun(&temp, PURE, &temp.env(&[]), &cases);

    let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let ours = json!({
        "ids": paths.map(|(p, os)| extension_id(p, os)),
        "launchers": commands.map(|(os, argv)| launcher_text(os, &owned(&argv))),
        "parsed": texts.map(|(os, t)| parse_launcher(t, os)),
        "manifests": manifests.map(|(l, ids)| manifest_text(l, owned(&ids))),
        "read": read.map(|t| parse_manifest(t).map(|m| json!({ "launcher": m.launcher, "ids": m.ids }))),
        "reg": reg.map(parse_reg_default),
        "gated": gated.map(|(argv, gated, os)| launcher_gated(&owned(&argv), gated.map(|g| owned(&g)).as_deref(), os)),
    });
    assert_eq!(ours, theirs);
}

#[test]
fn a_host_that_a_failed_install_registered_is_pointed_at_the_gated_launcher() {
    let temp = Temp::new();
    let calls = [Call::Install(Some(temp.at("half")), false), Call::Status]
        .map(|call| (With::default(), call));
    let answers = both(&temp, |_| {}, &calls);
    assert_eq!(answers[0]["ok"], false, "{}", answers[0]);
    assert_eq!(answers[1]["launcherGated"], true, "{}", answers[1]);
}

#[test]
fn a_launcher_that_is_no_plain_file_of_a_normal_size_is_not_read() {
    let temp = Temp::new();
    let prepare = |temp: &Temp| {
        let launcher = temp.at("launcher");
        temp.write(
            ".config/chromium/NativeMessagingHosts/sh.omp.browser.json",
            &format!(r#"{{"name":"sh.omp.browser","path":"{launcher}"}}"#),
        );
        let line = "exec '/opt/made-up/bun' 'browser-relay' 'native-host'\n";
        temp.write("launcher", &format!("{line}{}", "#".repeat(2 << 20)));
    };
    let calls = [(With::default(), Call::Status)];
    let answers = both(&temp, prepare, &calls);
    assert_eq!(answers[0]["launcherTarget"], Value::Null, "{}", answers[0]);

    // One that never ends. The test of the size above stands for the TypeScript engine, which would not come back.
    let relay = With::default().relay(&temp);
    let launcher = temp.home().join("launcher");
    fs::remove_file(&launcher).expect("made above");
    std::os::unix::fs::symlink("/dev/zero", &launcher).expect("link");
    let status = relay.status(relay.policy()).ok().expect("a status");
    assert_eq!(status.launcher_target, None);
}

#[test]
fn an_engine_that_goes_away_during_an_install_leaves_the_host_gated() {
    let temp = Temp::new();
    fs::create_dir_all(temp.home()).expect("home");
    let with = With::default();
    let mut relay = with.relay(&temp);
    let asked = AtomicU32::new(0);
    let answer = relay.ask;
    relay.ask = Box::new(move |omp| {
        if asked.fetch_add(1, Ordering::Relaxed) == 0 {
            answer(omp)
        } else {
            Err(CallError::NotSent("made up".to_owned()))
        }
    });
    let done = relay.install(relay.policy(), None, false);
    let done = done.ok().expect("the install is done");
    assert!(done.ok, "{}", done.message);
    assert_eq!(done.status.launcher_gated, Some(true));
    assert_eq!(done.status.state, "ready", "{:?}", done.status.problems);
}

#[test]
fn a_windows_folder_without_a_drive_is_on_the_engines_drive() {
    let temp = Temp::new();
    let mut relay = With::default().relay(&temp);
    relay.platform = "win32";
    relay.cwd = r"C:\work".to_owned();
    assert_eq!(
        relay.unpacked_id(r"\made-up"),
        extension_id(r"C:\made-up", "win32")
    );
}
