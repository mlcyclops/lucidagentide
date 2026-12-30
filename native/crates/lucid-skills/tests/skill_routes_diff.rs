// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Replays every call of `tests/fixtures/skill_routes.json` (written by `diff/gen_skill_routes.ts` from the TS
//! modules, over generated skill folders) on the Rust routes and compares the answers.
//! `LUCID_SKILL_ROUTES_CASES` names another file, for a larger run.

mod host;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use lucid_skills::gov::TrustLabel;
use lucid_skills::host::{Block, DiscoveredSkill, GateDecision, SkillsHost};
use lucid_skills::lock::Locks;
use lucid_skills::registry_install::trusted_keys;
use lucid_skills::routes::*;
use lucid_skills::scan_log::ScanLog;
use lucid_skills::skill_publish::SkillRegistryConfig;
use serde_json::Value;

use host::sha;

/// omp's discovery and the real gate, as recorded.
struct Recorded {
    skills: Mutex<Vec<DiscoveredSkill>>,
    gate: HashMap<String, GateDecision>,
}

impl SkillsHost for Recorded {
    fn scan(&self, text: &str) -> Result<GateDecision, String> {
        // A text the original did not scan has no recorded decision.
        self.gate
            .get(&sha(text))
            .cloned()
            .ok_or_else(|| format!("a text the original did not scan: {text:?}"))
    }
    fn record_block(&self, _: &Block) {}
    fn emit(&self, _: &'static str, _: &[(&'static str, &str)]) {}
    fn discover(&self, _: &Path) -> Vec<DiscoveredSkill> {
        self.skills
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    fn skill_names(&self, _: &Path) -> Result<Vec<String>, String> {
        let skills = self.skills.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(skills.iter().map(|s| s.name.clone()).collect())
    }
    fn turn_running(&self) -> bool {
        false
    }
    fn restart_backend(&self) {}
}

fn text(v: &Value) -> &str {
    v.as_str().expect("text")
}

fn discovered(list: &Value) -> Vec<DiscoveredSkill> {
    list.as_array()
        .expect("skills")
        .iter()
        .map(|s| DiscoveredSkill {
            name: text(&s["name"]).into(),
            description: text(&s["description"]).into(),
            source: text(&s["source"]).into(),
            file_path: text(&s["filePath"]).into(),
            base_dir: text(&s["baseDir"]).into(),
            native_invocation: s["nativeInvocation"].as_str().map(str::to_owned),
        })
        .collect()
}

fn materialize(base: &Path, spec: &Value) {
    for file in spec["files"].as_array().expect("files") {
        let at = base.join(text(&file[0]));
        std::fs::create_dir_all(at.parent().expect("parent")).expect("dirs");
        std::fs::write(at, text(&file[1])).expect("file");
    }
    std::fs::create_dir_all(base.join("ws/.git")).expect("git");
}

/// The files of an installed skill and their hashes.
fn tree(dir: &Path) -> Value {
    let mut out = serde_json::Map::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(at) = folders.pop() {
        for e in std::fs::read_dir(at)
            .into_iter()
            .flatten()
            .map(|e| e.expect("entry"))
        {
            if e.file_type().expect("type").is_dir() {
                folders.push(e.path());
            } else if e.file_name() != ".lucid-registry.json" {
                let rel = e
                    .path()
                    .strip_prefix(dir)
                    .expect("inside")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(
                    rel,
                    sha(std::fs::read_to_string(e.path()).expect("file")).into(),
                );
            }
        }
    }
    out.into()
}

/// What differs between two runs: times, the order a folder lists its files in, and Windows' separator.
fn settle(v: &mut Value) {
    match v {
        Value::String(s) if cfg!(windows) => *s = s.replace('\\', "/"),
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                match key.as_str() {
                    "at" => *v = "T".into(),
                    "files" if v.is_array() => v
                        .as_array_mut()
                        .expect("files")
                        .sort_by(|a, b| a.as_str().cmp(&b.as_str())),
                    _ => settle(v),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(settle),
        _ => {}
    }
}

/// The decisions of the real gate, by the SHA-256 of the text.
fn recorded_gate(gate: &Value) -> HashMap<String, GateDecision> {
    gate.as_object()
        .expect("gate")
        .iter()
        .map(|(k, d)| {
            let decision = GateDecision {
                block: d["block"] == true,
                reason: text(&d["reason"]).into(),
                trust: TrustLabel::parse(text(&d["trust"])).expect("label"),
                findings: d["findings"].as_u64().expect("findings"),
            };
            (k.clone(), decision)
        })
        .collect()
}

/// The calls a booted original engine answered: statuses, answers and the file a draft wrote. Returns how many.
fn replay_engine(w: usize, routes: &SkillsRoutes, ws: &Path, calls: &Value) -> usize {
    let calls = calls.as_array().expect("engine calls");
    let switches = routes.state_dir.join("lucid-skill-enabled.json");
    for (i, c) in calls.iter().enumerate() {
        let name = text(&c["route"]);
        let answer = match name {
            "overrides" => {
                match c["stored"].as_str() {
                    Some(stored) => std::fs::write(&switches, stored).expect("switches"),
                    None => _ = std::fs::remove_file(&switches),
                }
                let companion = if c["companion"] == true {
                    Companion::Yes
                } else {
                    Companion::No
                };
                skills_overrides(routes, companion)
            }
            "draft" => Some(skill_studio_draft(routes, text(&c["send"]).as_bytes())),
            other => panic!("unknown route {other}"),
        };
        let at = format!("workspace {w}, engine call {i}: {name} {c}");
        let Some(answer) = answer else {
            assert_eq!(
                (&c["status"], text(&c["reply"])),
                (&404.into(), "not found"),
                "{at}"
            );
            continue;
        };
        let mut want: Value = serde_json::from_str(text(&c["reply"])).expect("json");
        // The original threw; this port answers 500 (PORTING.md).
        if want["error"] == "internal error" {
            assert_eq!(answer.status, 500, "{at}");
            continue;
        }
        let mut got: Value = serde_json::from_str(&answer.body).expect("json");
        // A candidate: the port's own answer where it differs, and what is then saved under the slug.
        let port = c.get("port");
        if let Some(data) = port.and_then(|p| p.get("data")) {
            want["data"] = data.clone();
        }
        settle(&mut got);
        settle(&mut want);
        assert_eq!((answer.status, &got), (200, &want), "{at}");
        assert_eq!(c["status"], 200, "{at}");
        if let Some(port) = port {
            let saved = ws
                .join(".omp/skills")
                .join(text(&port["slug"]))
                .join("SKILL.md");
            let saved = std::fs::read_to_string(saved).ok().map(sha);
            assert_eq!(saved.as_deref(), port["file"].as_str(), "{at}");
        }
    }
    calls.len()
}

fn replay(w: usize, case: &Value) -> usize {
    let base = std::env::temp_dir().join(format!("lucid-routes-diff-{}-{w}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("base");
    let base = host::plain(std::fs::canonicalize(&base).expect("canonical"));
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let repo = host::plain(std::fs::canonicalize(repo).expect("repo"));
    let places = |v: &Value| -> Value {
        let quoted = |p: &Path| {
            let s = serde_json::to_string(&p.to_string_lossy()).expect("path");
            s[1..s.len() - 1].to_owned()
        };
        let s = v
            .to_string()
            .replace("$BASE", &quoted(&base))
            .replace("$REPO", &quoted(&repo));
        serde_json::from_str(&s).expect("json")
    };
    let case = places(case);
    materialize(&base, &case["spec"]);
    let host = Arc::new(Recorded {
        skills: Mutex::new(discovered(&case["first"])),
        gate: recorded_gate(&case["gate"]),
    });
    let shared: Arc<dyn SkillsHost> = Arc::<Recorded>::clone(&host);
    let (ws, home, registry) = (base.join("ws"), base.join("home"), base.join("registry"));
    let keys = case["keys"].to_string();
    let local_root = registry.to_string_lossy().into_owned();
    let workspace = ws.clone();
    let routes = SkillsRoutes {
        workspace,
        home: home.clone(),
        builtin_dir: repo.join("skills").join("builtin"),
        state_dir: home.join(".omp"),
        verdicts: Arc::new(ScanLog::new(
            home.join(".omp/lucid-skill-scans.jsonl"),
            Locks::of_home(&home),
        )),
        registry: Arc::new(move || {
            Some(SkillRegistryConfig {
                local_root: Some(local_root.clone()),
                ..SkillRegistryConfig::default()
            })
        }),
        remotes: Arc::default(),
        policy: Arc::new(|| None),
        trusted_keys: Arc::new(move || trusted_keys(&keys)),
        host: shared,
    };
    let calls = case["calls"].as_array().expect("calls");
    let mut removing = false;
    for (i, c) in calls.iter().enumerate() {
        let name = text(&c["route"]);
        let route = match name {
            "set" => skills_set,
            "list" => skills_list,
            "inspect" => skills_inspect,
            "rescan" => skills_rescan,
            "publish" => skills_publish,
            "remove" => skills_remove,
            "import" => skills_import,
            "command_create" => usercommand_create,
            "command_delete" => usercommand_delete,
            "command_list" => usercommand_list,
            "install" => skills_registry_install,
            other => panic!("unknown route {other}"),
        };
        // The list after the removals sees omp's second discovery.
        removing |= name == "remove";
        if removing && name == "list" {
            *host.skills.lock().unwrap_or_else(PoisonError::into_inner) =
                discovered(&case["second"]);
        }
        let answer = route(&routes, c["body"].to_string().as_bytes());
        assert_eq!(answer.status, 200, "{w}/{i} {name}: {}", answer.body);
        let mut got: Value =
            serde_json::from_str::<Value>(&answer.body).expect("json")["data"].take();
        let mut want = c["data"].clone();
        settle(&mut got);
        settle(&mut want);
        assert_eq!(got, want, "workspace {w}, call {i}: {name} {}", c["body"]);
        if let Some(files) = c.get("files") {
            let skill = text(&c["body"]["artifact"]["name"]);
            assert_eq!(
                &tree(&ws.join(".omp/skills").join(skill)),
                files,
                "workspace {w}, call {i}"
            );
        }
    }
    let engine = replay_engine(w, &routes, &ws, &case["engine"]);
    let _ = std::fs::remove_dir_all(&base);
    calls.len() + engine
}

#[test]
fn the_routes_answer_as_the_original_over_generated_skill_folders() {
    let file = std::env::var_os("LUCID_SKILL_ROUTES_CASES").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skill_routes.json"),
        PathBuf::from,
    );
    let cases: Value =
        serde_json::from_str(&std::fs::read_to_string(file).expect("cases")).expect("json");
    let workspaces = cases["workspaces"].as_array().expect("workspaces");
    assert!(!workspaces.is_empty(), "no cases");
    let calls: usize = workspaces
        .iter()
        .enumerate()
        .map(|(w, c)| replay(w, c))
        .sum();
    println!("{} workspaces, {calls} calls", workspaces.len());
}
