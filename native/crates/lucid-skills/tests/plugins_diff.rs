// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid_skills::plugins` against the TypeScript it was ported from (`harness/plugins/package.ts`,
//! `desktop/plugins/{installed,install,ledger,restore,authenticode}.ts`), run by bun on the same packages signed
//! with a key of this run: what is accepted and refused, with which words, and what is left on disk.
//!
//! The scanner, the download, the stop before a switch and the Windows signature check are the same made-up ones
//! on both sides.

// The manifest matrix is one long `json!` list.
#![recursion_limit = "512"]

#[path = "plugins_diff/cases.rs"]
mod cases;
#[path = "plugins_diff/pack.rs"]
mod pack;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead as _, BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList};
use lucid_skills::gov::TrustLabel;
use lucid_skills::host::{Block, GateDecision};
use lucid_skills::lock::Locks;
use lucid_skills::plugins::authenticode::{authenticode_verdict, needs_authenticode};
use lucid_skills::plugins::install::{
    Confirm, Data, Done, Fetched, InstallHost, Installer, Loopback, Places, STORE_IDS,
    download_url_problem, inspect_reply, install_reply, is_scannable_text, is_scanner_unavailable,
};
use lucid_skills::plugins::installed::{
    installed_files_problem, list_installed, list_installed_worlds, resolve_world_asset,
};
use lucid_skills::plugins::ledger::ledger_path;
use lucid_skills::plugins::manifest::{Files, safe_rel_path, validate};
use lucid_skills::plugins::package::{Refusal, parse_offered_index, sha256_hex, verify_signature};
use lucid_skills::plugins::restore::{Healer, adopt_installed};
use regex::Regex;
use serde_json::{Map, Value, json};

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
const ORACLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/plugins_diff/oracle.ts");
const STAMP: &str = r"\d{4}-\d\d-\d\dT\d\d-\d\d-\d\d-\d{3}Z(-\d+)?";

/// A folder of one test, removed afterwards.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lucid-plugins-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("made");
        // Not the `\\?\` form of Windows, in which the `/` of a case's path is a part of a name.
        let real = fs::canonicalize(&dir).expect("there");
        let plain = real.to_str().and_then(|p| p.strip_prefix(r"\\?\"));
        Self(plain.map(PathBuf::from).unwrap_or(real))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What the two sides saw of the step in hand.
#[derive(Default)]
struct Seen {
    step: Value,
    blocks: Vec<Value>,
    scans: Vec<String>,
    switched: Vec<String>,
}

struct Host {
    pkgs: PathBuf,
    seen: Mutex<Seen>,
}

impl Host {
    fn step(&self) -> Value {
        self.seen.lock().expect("no panic held it").step.clone()
    }
}

/// A refusal with `reason`, or the clean answer.
fn decision(reason: Option<&str>) -> GateDecision {
    GateDecision {
        block: reason.is_some(),
        reason: reason.unwrap_or("clean").to_owned(),
        trust: if reason.is_some() {
            TrustLabel::Quarantined
        } else {
            TrustLabel::Trusted
        },
        findings: 0,
    }
}

impl InstallHost for Host {
    fn scan(&self, text: &str) -> Result<GateDecision, String> {
        let mut seen = self.seen.lock().expect("no panic held it");
        seen.scans.push(sha256_hex(text.as_bytes()));
        let scanner = seen.step["scanner"].as_str().unwrap_or_default().to_owned();
        if scanner == "throws" {
            return Err("boom".to_owned());
        }
        Ok(if text.contains("EVIL-MARK") {
            decision(Some("hidden instruction found"))
        } else if scanner == "down" || text.contains("DOWN-MARK") {
            decision(Some("fail-closed: scan unavailable (scanner not running)"))
        } else {
            decision(None)
        })
    }

    fn record_block(&self, block: &Block) {
        self.seen
            .lock()
            .expect("no panic held it")
            .blocks
            .push(json!({
                "tool": block.tool, "severity": block.severity, "findings": block.findings,
                "reason": block.reason,
            }));
    }

    fn managed_egress(&self) -> Option<ManagedEgressPolicy> {
        let step = self.step();
        let egress = step.get("egress")?;
        let list = |key: &str| {
            PolicyList::Strings(
                egress[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
            )
        };
        Some(ManagedEgressPolicy {
            allowed_hosts: list("allowedHosts"),
            denied_hosts: list("deniedHosts"),
            disable_danger_mode: false,
            lock: false,
        })
    }

    fn fetch(&self, _url: &str, _timeout: Duration) -> Result<Fetched, String> {
        let step = self.step();
        let answer = &step["response"];
        if let Some(error) = answer["error"].as_str() {
            return Err(error.to_owned());
        }
        Ok(Fetched {
            status: answer["status"]
                .as_u64()
                .and_then(|s| u16::try_from(s).ok())
                .expect("a status"),
            content_length: answer["headers"]["content-length"]
                .as_str()
                .map(str::to_owned),
            body: answer["file"].as_str().map(|f| {
                let bytes = fs::read(self.pkgs.join(f)).expect("the package");
                let body: Box<dyn Read + Send> = Box::new(Cursor::new(bytes));
                body
            }),
        })
    }

    fn before_switch(&self, id: &str) -> Result<(), String> {
        let mut seen = self.seen.lock().expect("no panic held it");
        seen.switched.push(id.to_owned());
        if seen.step["stopFails"].as_bool() == Some(true) {
            return Err("cannot stop".to_owned());
        }
        Ok(())
    }

    fn authenticode(&self, _env: &HashMap<String, String>, file: &Path) -> Result<(), String> {
        let bytes = fs::read(file).map_err(|e| e.to_string())?;
        if String::from_utf8_lossy(&bytes).contains("BADSIG") {
            Err("Authenticode status is NotSigned".to_owned())
        } else {
            Ok(())
        }
    }
}

/// As `snapshot` of the oracle.
fn snapshot(root: &Path) -> BTreeMap<String, String> {
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if r == "log.jsonl" {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                out.insert(format!("{r}/"), String::new());
                walk(&entry.path(), &r, out);
                continue;
            }
            let data = fs::read(entry.path()).expect("a file");
            let text = [
                "current.json",
                "plugin-ledger.json",
                "plugin-ledger.prev.json",
            ]
            .iter()
            .any(|n| r == *n || r.ends_with(&format!("/{n}")));
            let value = if text {
                String::from_utf8_lossy(&data).into_owned()
            } else {
                sha256_hex(&data)
            };
            out.insert(r, value);
        }
    }
    let mut out = BTreeMap::new();
    walk(root, "", &mut out);
    out
}

/// One Rust scenario: the installer over its own data folder.
struct Run {
    root: PathBuf,
    host: Arc<Host>,
    installer: Installer,
    healer: Healer,
    logged: usize,
}

impl Run {
    fn new(root: PathBuf, home: &Path, pkgs: &Path, key: &pack::Key) -> Self {
        fs::create_dir_all(&root).expect("made");
        let env = HashMap::from([
            (
                "LUCID_DATA_ROOT".to_owned(),
                root.to_string_lossy().into_owned(),
            ),
            (
                "LUCID_PLUGIN_LOG_PATH".to_owned(),
                root.join("log.jsonl").to_string_lossy().into_owned(),
            ),
        ]);
        let host = Arc::new(Host {
            pkgs: pkgs.to_owned(),
            seen: Mutex::default(),
        });
        let dynamic: Arc<dyn InstallHost> = Arc::<Host>::clone(&host);
        let mut installer = Installer::new(Places::from_env(env, home), dynamic);
        installer.trusted = key.trusted();
        let healer = Healer::new(installer.clone(), Arc::new(|_| {}));
        Self {
            root,
            host,
            installer,
            healer,
            logged: 0,
        }
    }

    fn package(&self, step: &Value) -> Vec<u8> {
        step["pkg"]
            .as_str()
            .map(|f| fs::read(self.host.pkgs.join(f)).expect("the package"))
            .unwrap_or_default()
    }

    fn operate(&self, step: &Value) -> Value {
        let mut installer = self.installer.clone();
        installer.places.platform = match step["platform"].as_str() {
            Some("win32") => "win32",
            _ => "linux",
        };
        if let Some(max) = step["maxDownload"].as_u64() {
            installer.max_download_bytes = max;
        }
        let text = |key: &str| step[key].as_str().unwrap_or_default().to_owned();
        let path = |key: &str| {
            PathBuf::from(text(key).replace("{pkgs}", &self.host.pkgs.to_string_lossy()))
        };
        let plugins = installer.places.plugins_root.clone();
        let failed = |e: String| json!({ "ok": false, "error": e });
        match text("op").as_str() {
            "url" => install_reply(&installer.install_from_url(&text("url"), &text("id"))),
            "bytes" => bytes_reply(installer.install_bytes(&self.package(step), &text("id"))),
            "inspect" => inspect_reply(&installer.inspect_file(&path("path"))),
            "file" => install_reply(&installer.install_file(
                &path("path"),
                &Confirm {
                    sha256: text("sha"),
                    accept_unsigned: step["accept"].as_bool() == Some(true),
                    offered_id: step["offered"].as_str().map(str::to_owned),
                },
            )),
            "offered" => install_reply(&installer.install_offered(&text("id"), &path("dir"))),
            "world" => {
                let expect = step["expect"].as_str();
                match installer.install_world_bytes(&self.package(step), &text("filename"), expect)
                {
                    Ok(world) => json!({ "ok": true, "world": world }),
                    Err(f) => f.reply(),
                }
            }
            "uninstall" => {
                let data = if step["keep"].as_bool() == Some(true) {
                    Data::Keep
                } else {
                    Data::Remove
                };
                installer
                    .uninstall(&text("id"), data)
                    .map_or_else(failed, |()| json!({ "ok": true }))
            }
            "license" => match installer.license(&text("id")) {
                Ok(l) => json!({ "ok": true, "id": l.id, "version": l.version, "text": l.text }),
                Err(e) => failed(e.to_owned()),
            },
            "export" => match installer.export_world(&text("id")) {
                Ok((bytes, name)) => {
                    json!({ "ok": true, "name": name, "sha": sha256_hex(&bytes) })
                }
                Err(e) => failed(e.to_owned()),
            },
            "asset" => resolve_world_asset(&plugins, &text("path")).map_or(
                Value::Null,
                |(file, kind)| json!({ "file": file.to_string_lossy(), "contentType": kind }),
            ),
            "worlds" => json!(list_installed_worlds(&plugins)),
            "list" => list_installed(&plugins)
                .into_iter()
                .map(|p| {
                    json!({
                        "id": p.manifest.id, "version": p.manifest.version, "signed": p.signed,
                        "keyId": p.key_id, "source": p.source, "at": p.installed_at,
                    })
                })
                .collect(),
            "health" => self.healer.health().reply(),
            "restore" => self.healer.restore(step["id"].as_str()).reply(),
            "startup" => json!(self.healer.startup()),
            "write" => {
                let at = self.root.join(text("path"));
                fs::create_dir_all(at.parent().expect("a parent")).expect("made");
                fs::write(at, STANDARD.decode(text("data")).expect("base64")).expect("written");
                Value::Null
            }
            "remove" => {
                let at = self.root.join(text("path"));
                let _ = if at.is_dir() {
                    fs::remove_dir_all(at)
                } else {
                    fs::remove_file(at)
                };
                Value::Null
            }
            "rename" => {
                let from = self.root.join(text("from"));
                if from.exists() {
                    fs::rename(from, self.root.join(text("to"))).expect("renamed");
                }
                Value::Null
            }
            op => panic!("unknown op {op}"),
        }
    }

    fn step(&mut self, step: &Value) -> Value {
        *self.host.seen.lock().expect("no panic held it") = Seen {
            step: step.clone(),
            ..Seen::default()
        };
        let result = self.operate(step);
        let log = fs::read_to_string(self.root.join("log.jsonl")).unwrap_or_default();
        let lines: Vec<&str> = log.lines().filter(|l| !l.is_empty()).collect();
        let new: Vec<&str> = lines.iter().skip(self.logged).copied().collect();
        self.logged = lines.len();
        let seen = self.host.seen.lock().expect("no panic held it");
        json!({
            "result": result, "blocks": seen.blocks, "scans": seen.scans, "switched": seen.switched,
            "log": new, "tree": snapshot(&self.root),
        })
    }
}

fn bytes_reply(result: Result<Done, Refusal>) -> Value {
    install_reply(&result.map_err(Into::into))
}

/// Times, random names, folders and the system's own words differ between the two runs by nature.
struct Normal {
    rules: Vec<(Regex, &'static str)>,
    root: String,
    pkgs: String,
}

impl Normal {
    fn new(root: &Path, pkgs: &Path) -> Self {
        let rules = [
            (r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z", "<at>"),
            (STAMP, "<stamp>"),
            (r"\.(old|staging|current|package)-[0-9a-f]+", ".$1-<hex>"),
            // The decompressor's words for a stream it does not take.
            (
                r"(not a valid \.lplugin\.zip: )(Cannot create a Buffer larger than \d+ bytes|the compressed data is damaged|invalid [a-z /]+|unexpected end of file)",
                "$1<inflate>",
            ),
            // The text of the system after these.
            (
                r"(could not unpack|install failed|moved aside): .*",
                "$1: <system>",
            ),
        ];
        Self {
            rules: rules
                .into_iter()
                .map(|(re, to)| (Regex::new(re).expect("a pattern"), to))
                .collect(),
            root: root.to_string_lossy().into_owned(),
            pkgs: pkgs.to_string_lossy().into_owned(),
        }
    }

    fn text(&self, s: &str) -> String {
        let mut s = s
            .replace(&self.root, "<root>")
            .replace(&self.pkgs, "<pkgs>");
        for (re, to) in &self.rules {
            s = re.replace_all(&s, *to).into_owned();
        }
        s
    }

    fn value(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => self.text(s).into(),
            Value::Array(a) => a.iter().map(|v| self.value(v)).collect(),
            Value::Object(m) => Value::Object(
                m.iter()
                    // The log times each attempt; a log path is only said to be there.
                    .filter(|(k, _)| k.as_str() != "ms")
                    .map(|(k, v)| {
                        let v = if k == "logPath" {
                            "<log>".into()
                        } else {
                            self.value(v)
                        };
                        (self.text(k), v)
                    })
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// The tree with its time stamps numbered in order, so that two folders moved aside stay two.
    fn tree(&self, tree: &Value) -> Value {
        let stamp = Regex::new(STAMP).expect("a pattern");
        let tree = tree.as_object().expect("a tree");
        // A later stamp sorts later.
        let mut stamps: Vec<&str> = tree
            .keys()
            .filter_map(|k| stamp.find(k).map(|m| m.as_str()))
            .collect();
        stamps.sort_unstable();
        stamps.dedup();
        let mut out = Map::new();
        for (name, content) in tree {
            let numbered = stamp.replace_all(name, |m: &regex::Captures<'_>| {
                let n = stamps
                    .iter()
                    .position(|s| *s == &m[0])
                    .unwrap_or(stamps.len());
                format!("<stamp{n}>")
            });
            // `current.json` is compared as text; the ledger's key order is free. The ledger is read before its
            // values are made alike: a path of Windows is spelled otherwise in the text of a JSON file.
            let content = if name.contains("plugin-ledger") && !name.ends_with('/') {
                let text = content.as_str().expect("text");
                self.value(&serde_json::from_str(text).unwrap_or_else(|_| text.into()))
            } else {
                self.value(content)
            };
            let numbered = self.text(&numbered);
            assert!(
                out.insert(numbered, content).is_none(),
                "two names in one: {name}"
            );
        }
        Value::Object(out)
    }

    /// One step's record, its log lines and JSON files read as values.
    fn step(&self, step: &Value) -> Value {
        let mut out = self.value(step);
        // A line is read before its values are made alike.
        let log = step["log"].as_array().expect("the lines");
        out["log"] = log
            .iter()
            .map(|line| {
                let mut entry: Value =
                    serde_json::from_str(line.as_str().expect("a line")).expect("JSON");
                entry.as_object_mut().expect("an entry").remove("platform");
                self.value(&entry)
            })
            .collect();
        out["tree"] = self.tree(&step["tree"]);
        out
    }
}

fn run_oracle(input: &Value, at: &Path) -> Value {
    let input_path = at.join("input.json");
    let output_path = at.join("output.json");
    fs::write(&input_path, input.to_string()).expect("written");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut command = Command::new(bun);
    command.arg(ORACLE);
    for (name, _) in std::env::vars() {
        if name.starts_with("LUCID_") {
            command.env_remove(name);
        }
    }
    let ran = command
        .env("HOME", at)
        .env("USERPROFILE", at)
        .env("REPO", REPO)
        .env("INPUT", &input_path)
        .env("OUTPUT", &output_path)
        .output()
        .expect("bun runs");
    assert!(
        ran.status.success(),
        "bun: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    serde_json::from_slice(&fs::read(output_path).expect("an answer")).expect("JSON")
}

fn verdict(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => json!({ "ok": true, "reason": "valid" }),
        Err(e) => json!({ "ok": false, "reason": e }),
    }
}

fn check(raw: &str, need: Files) -> Value {
    let Ok(parsed) = lucid_base::json::parse(raw) else {
        return json!({ "ok": false, "reason": "parse" });
    };
    match validate(parsed, need) {
        Ok(m) => json!({ "ok": true, "canonical": String::from_utf8_lossy(&m.canonical_bytes()) }),
        Err(reason) => json!({ "ok": false, "reason": reason }),
    }
}

/// The pure functions over the same inputs.
fn pure(p: &Value, key: &pack::Key) -> Value {
    let list = |name: &str| p[name].as_array().expect("a list").iter();
    let strings = |name: &str| list(name).map(|v| v.as_str().expect("a string"));
    let trusted = key.trusted();
    json!({
        "paths": strings("paths").map(safe_rel_path).collect::<Vec<_>>(),
        "manifests": strings("manifests").map(|m| check(m, Files::Required)).collect::<Vec<_>>(),
        "staged": strings("manifests").map(|m| check(m, Files::Staged)).collect::<Vec<_>>(),
        "signatures": list("signatures").map(|c| {
            let raw = lucid_base::json::parse(c["manifest"].as_str().expect("text")).expect("JSON");
            let manifest = validate(raw, Files::Required).expect("a valid manifest");
            let keys = if c["noKeys"].as_bool() == Some(true) { &[][..] } else { &trusted };
            match verify_signature(&manifest, c["sig"].as_str().expect("text"), keys) {
                Ok(_) => json!({ "ok": true, "reason": "verified" }),
                Err(reason) => json!({ "ok": false, "reason": reason }),
            }
        }).collect::<Vec<_>>(),
        "urls": list("urls").map(|u| {
            let loopback = if u["loopback"].as_bool() == Some(true) {
                Loopback::Allowed
            } else {
                Loopback::Refused
            };
            download_url_problem(u["url"].as_str().expect("text"), loopback)
        }).collect::<Vec<_>>(),
        "scannable": list("scannable").map(|c| {
            let data = STANDARD.decode(c["data"].as_str().expect("text")).expect("base64");
            is_scannable_text(c["name"].as_str().expect("text"), &data)
        }).collect::<Vec<_>>(),
        "unavailable": strings("unavailable").map(is_scanner_unavailable).collect::<Vec<_>>(),
        "offered": list("offered").map(parse_offered_index).collect::<Vec<_>>(),
        "verdicts": strings("verdicts").map(|s| verdict(authenticode_verdict(s))).collect::<Vec<_>>(),
        "needs": strings("needs").map(needs_authenticode).collect::<Vec<_>>(),
        "storeIds": STORE_IDS,
    })
}

#[test]
fn packages_installs_and_restores_match_typescript() {
    let scratch = Scratch::new("diff");
    let at = &scratch.0;
    let (pkgs, ts, rs, home) = (
        at.join("pkgs"),
        at.join("ts"),
        at.join("rs"),
        at.join("home"),
    );
    for dir in [&pkgs, &ts, &rs, &home] {
        fs::create_dir_all(dir).expect("made");
    }
    let key = pack::Key::new();
    let cases = cases::Cases::build(&key, &pkgs);
    let input = json!({
        "spki": STANDARD.encode(key.spki()), "pkgs": pkgs.to_string_lossy(),
        "work": ts.to_string_lossy(), "pure": cases.pure, "scenarios": cases.scenarios,
    });
    let theirs = run_oracle(&input, at);

    let ours = pure(&input["pure"], &key);
    for (name, mine) in ours.as_object().expect("an object") {
        let their = theirs["pure"][name].as_array().expect("a list");
        let mine = mine.as_array().expect("a list");
        assert_eq!(mine.len(), their.len(), "{name}");
        for (n, (a, b)) in mine.iter().zip(their).enumerate() {
            let case = input["pure"].get(name).and_then(|c| c.get(n));
            assert_eq!(a, b, "{name} {n}: {case:?}");
        }
    }

    let (mut steps_run, mut accepted) = (0, 0);
    let results = theirs["scenarios"].as_array().expect("a list");
    assert_eq!(results.len(), cases.scenarios.len());
    for (scenario, their) in cases.scenarios.iter().zip(results) {
        let name = scenario["name"].as_str().expect("a name");
        let mut run = Run::new(rs.join(name), &home, &pkgs, &key);
        let there = Normal::new(&ts.join(name), &pkgs);
        let here = Normal::new(&run.root, &pkgs);
        let steps = scenario["steps"].as_array().expect("steps");
        for (n, step) in steps.iter().enumerate() {
            let mine = here.step(&run.step(step));
            let want = there.step(&their["steps"][n]);
            let note = step["note"].as_str().unwrap_or_default();
            for part in ["result", "blocks", "scans", "switched", "log", "tree"] {
                assert_eq!(
                    mine[part], want[part],
                    "{name} step {n} {note} ({step}): {part}"
                );
            }
            steps_run += 1;
            accepted += usize::from(want["result"]["ok"] == true);
        }
    }
    // Two sides that refused everything would agree too.
    assert!(accepted > 30, "only {accepted} steps were accepted");
    println!(
        "{} scenarios, {steps_run} steps, {accepted} accepted",
        cases.scenarios.len()
    );
}

/// The one place the port is stricter than the TypeScript on purpose: a file is listed only under its own name
/// (there, a name every object has, such as `constructor`, counts as listed).
#[test]
fn an_entry_file_must_be_listed_itself() {
    let mut manifest = pack::Package::server(&json!({})).listed();
    manifest["entry"]["main"] = "constructor".into();
    assert_eq!(
        validate(manifest, Files::Required).map(|m| m.id),
        Err("entry file constructor is not in the package".to_owned())
    );
}

/// The other engine in TypeScript and this one take the same write lock for one place.
#[test]
fn the_write_lock_of_typescript_keeps_this_engine_out() {
    let scratch = Scratch::new("two-locks");
    let place = scratch.0.join("plugins").join("web-plugin");
    // Holds the lock until its stdin closes.
    let hold = "const { withWriteLock } = await import(process.env.MODULE);\n\
        await withWriteLock(process.env.PLACE, () => { console.log('held'); return Bun.stdin.text(); }, process.env.AT);";
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut holder = Command::new(bun)
        .args(["-e", hold])
        .env(
            "MODULE",
            Path::new(REPO).join("desktop/plugins/write_lock.ts"),
        )
        .env("PLACE", &place)
        .env("AT", &scratch.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun runs");
    let mut said = String::new();
    BufReader::new(holder.stdout.take().expect("piped"))
        .read_line(&mut said)
        .expect("read");
    assert_eq!(said, "held\n");
    let locks = Locks::of_home(&scratch.0);
    assert!(
        locks.writer(&place, Duration::ZERO).is_err(),
        "both held it"
    );
    drop(holder.stdin.take());
    assert!(holder.wait().expect("ended").success());
    locks.writer(&place, Duration::ZERO).expect("free again");
}

/// A thread that has to wait for `held`: it has not ended after a while.
fn waits<T: Send + 'static>(
    run: impl FnOnce() -> T + Send + 'static,
) -> std::thread::JoinHandle<T> {
    let waiting = std::thread::spawn(run);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!waiting.is_finished(), "it did not wait for the write lock");
    waiting
}

#[test]
fn health_and_adoption_look_again_once_a_write_has_ended() {
    let scratch = Scratch::new("waits");
    let at = &scratch.0;
    let (root, pkgs, home) = (at.join("data"), at.join("pkgs"), at.join("home"));
    fs::create_dir_all(&pkgs).expect("made");
    let key = pack::Key::new();
    let run = Run::new(root, &home, &pkgs, &key);
    let web = pack::Package::web("web-a", "1.0.0").zip(&pack::Sign::With(&key));
    run.installer
        .install_bytes(&web, "web-a")
        .map_err(|r| r.reason)
        .expect("installed");
    let places = run.installer.places.plugins_root.clone();
    let (package, aside) = (places.join("web-a"), at.join("aside"));
    let locks = Locks::of_home(&home);
    let healer = Healer::new(run.installer.clone(), Arc::new(|_: &str| {}));

    // A writer has the version folder away: health waits for it and then finds the package whole.
    let held = locks.writer(&package, Duration::ZERO).expect("locked");
    fs::rename(package.join("1.0.0"), &aside).expect("moved");
    let asked = waits(move || healer.health());
    fs::rename(&aside, package.join("1.0.0")).expect("back");
    drop(held);
    let seen = serde_json::to_value(asked.join().expect("answered")).expect("JSON");
    assert_eq!(seen["needsRestore"], json!([]), "{seen}");

    // A package without a record, which is uninstalled while the adoption waits, is not recorded.
    fs::remove_file(ledger_path(&places)).expect("no ledger");
    let held = locks.writer(&package, Duration::ZERO).expect("locked");
    let installer = run.installer;
    let adopting = waits(move || adopt_installed(&installer).expect("adopted"));
    fs::remove_dir_all(&package).expect("uninstalled");
    drop(held);
    assert_eq!(adopting.join().expect("ended"), Vec::<String>::new());
}

/// Installers of one data folder, as two engines would be, switching versions of one plugin and adding others at
/// the same time: every install succeeds and what is left is whole.
#[test]
fn installs_at_the_same_time_leave_whole_folders_and_one_ledger() {
    let scratch = Scratch::new("concurrent");
    let at = &scratch.0;
    let (root, pkgs, home) = (at.join("data"), at.join("pkgs"), at.join("home"));
    fs::create_dir_all(&pkgs).expect("made");
    let key = pack::Key::new();
    let server = |version: &str| {
        pack::Package::server(&json!({ "version": version })).zip(&pack::Sign::With(&key))
    };
    let (v1, v2) = (server("0.1.0"), server("0.2.0"));
    std::thread::scope(|scope| {
        for n in 0..4 {
            let (root, home, pkgs, key, v1, v2) = (&root, &home, &pkgs, &key, &v1, &v2);
            scope.spawn(move || {
                let run = Run::new(root.clone(), home, pkgs, key);
                let own = format!("web-{n}");
                let web = pack::Package::web(&own, "1.0.0").zip(&pack::Sign::With(key));
                for round in 0..6 {
                    let bytes = if (n + round) % 2 == 0 { v1 } else { v2 };
                    run.installer
                        .install_bytes(bytes, "fixture-server")
                        .unwrap_or_else(|r| panic!("server {n}/{round}: {}", r.reason));
                    run.installer
                        .install_bytes(&web, &own)
                        .unwrap_or_else(|r| panic!("web {n}/{round}: {}", r.reason));
                }
            });
        }
    });
    let run = Run::new(root.clone(), &home, &pkgs, &key);
    let installed = list_installed(&run.installer.places.plugins_root);
    assert_eq!(installed.len(), 5, "{installed:?}");
    for plugin in &installed {
        assert_eq!(
            installed_files_problem(plugin),
            None,
            "{}",
            plugin.manifest.id
        );
    }
    let left: Vec<String> = snapshot(&root)
        .into_keys()
        .filter(|n| n.contains("/.") || n.starts_with('.'))
        .collect();
    assert!(left.is_empty(), "left over: {left:?}");
    let health = run.healer.health().reply();
    assert_eq!(health["needsRestore"], json!([]), "{health}");
    assert_eq!(
        health["items"].as_array().map(Vec::len),
        Some(5),
        "{health}"
    );
}
