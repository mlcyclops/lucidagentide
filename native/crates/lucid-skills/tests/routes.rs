// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The twelve routes of the `skills` group, and two engines installing one skill at once.

mod host;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use host::{Host, TempDir, locked};
use lucid_skills::host::{DiscoveredSkill, SkillsHost};
use lucid_skills::lock::Locks;
use lucid_skills::registry_install::{install_registry_skill, trusted_keys};
use lucid_skills::routes::*;
use lucid_skills::scan_log::ScanLog;
use lucid_skills::skill_publish::{
    SkillRegistryConfig, SkillResource, load_from_local_registry, manifest_signing_text,
};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use serde_json::{Value, json};

/// Routes over a workspace, a home and a settings folder of their own.
struct Engine {
    dir: TempDir,
    host: Arc<Host>,
    routes: SkillsRoutes,
}

impl Engine {
    fn new() -> Self {
        Self::with(Host::default())
    }

    fn with(host: Host) -> Self {
        let dir = TempDir::new();
        let host = Arc::new(host);
        let shared: Arc<dyn SkillsHost> = Arc::<Host>::clone(&host);
        let (ws, home) = (dir.0.join("ws"), dir.0.join("home"));
        std::fs::create_dir_all(&ws).expect("ws");
        let registry = dir.0.join("registry").to_string_lossy().into_owned();
        let routes = SkillsRoutes {
            workspace: ws,
            home: home.clone(),
            builtin_dir: dir.0.join("app/skills/builtin"),
            state_dir: home.join(".omp"),
            verdicts: Arc::new(ScanLog::new(
                home.join(".omp/lucid-skill-scans.jsonl"),
                Locks::of_home(&home),
            )),
            registry: Arc::new(move || {
                Some(SkillRegistryConfig {
                    local_root: Some(registry.clone()),
                    ..SkillRegistryConfig::default()
                })
            }),
            remotes: Arc::default(),
            policy: Arc::new(|| None),
            trusted_keys: Arc::new(|| trusted_keys(&format!("[{}]", key().1))),
            host: shared,
        };
        Self { dir, host, routes }
    }

    fn ws(&self) -> PathBuf {
        self.dir.0.join("ws")
    }

    /// The write locks of the routes' user.
    fn locks(&self) -> Locks {
        Locks::of_home(&self.dir.0.join("home"))
    }

    /// Writes a skill folder and has omp discover it.
    fn skill(&self, rel: &str, name: &str, body: &str) -> PathBuf {
        let base = self.dir.0.join(rel);
        std::fs::create_dir_all(&base).expect("base");
        std::fs::write(base.join("SKILL.md"), body).expect("skill");
        locked(&self.host.skills).push(DiscoveredSkill {
            name: name.into(),
            description: format!("about {name}"),
            source: "native:project".into(),
            file_path: base.join("SKILL.md"),
            base_dir: base.clone(),
            native_invocation: None,
        });
        base
    }

    fn call(&self, route: fn(&SkillsRoutes, &[u8]) -> Answer, body: &Value) -> Value {
        let answer = route(&self.routes, body.to_string().as_bytes());
        assert_eq!(answer.status, 200, "{}", answer.body);
        let parsed: Value = serde_json::from_str(&answer.body).expect("json");
        assert_eq!(parsed["ok"], true, "{parsed}");
        parsed["data"].clone()
    }
}

/// A fixed publisher key and its entry in the trust list.
fn key() -> (Ed25519KeyPair, String) {
    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).expect("key");
    let spki = [
        &b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00"[..],
        pair.public_key().as_ref(),
    ]
    .concat();
    let entry = format!(r#"{{"id":"pub","spki":"{}"}}"#, encode(&spki));
    (pair, entry)
}

fn encode(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// A signed artifact of `version` with `files`.
fn artifact(version: &str, files: &[(&str, &str)]) -> Value {
    let content = format!("# s\n\nversion {version}\n");
    let resources: Vec<SkillResource> = files
        .iter()
        .map(|(p, c)| SkillResource {
            path: (*p).into(),
            content: (*c).into(),
        })
        .collect();
    let (pair, _) = key();
    let sign = |m: &str| encode(pair.sign(m.as_bytes()).as_ref());
    json!({
        "name": "s", "version": version, "content": content, "signature": sign(&content), "registryRef": "r",
        "manifestSignature": sign(&manifest_signing_text("s", version, &content, &resources)),
        "resources": files.iter().map(|(p, c)| json!({ "path": p, "content": c })).collect::<Vec<_>>(),
    })
}

#[test]
fn the_list_classifies_roots_and_a_rescan_labels_and_locks() {
    let e = Engine::new();
    e.skill(
        "app/skills/builtin/design/lucid-sketch/lucid-sketch",
        "x/lucid-sketch~2",
        "b",
    );
    e.skill("ws/.omp/skills/mine", "mine", "clean");
    e.skill("home/.omp/agent/skills/user", "user", "FLAG");
    e.skill("home/.agents/skills/agents", "agents", "a");
    e.skill("elsewhere/plugin", "plugin", "HOLD");
    let reg = e.skill("ws/.omp/skills/reg", "reg", "r");
    std::fs::write(reg.join(".lucid-registry.json"), "{}").expect("marker");
    let rows = e.call(skills_list, &Value::Null);
    let row = |i: usize| {
        let r = &rows[i];
        (
            r["root"].as_str().expect("root").to_owned(),
            r["trust"].as_str().expect("trust").to_owned(),
            r["removable"] == true,
        )
    };
    assert_eq!(row(0), ("builtin".into(), "trusted".into(), false));
    assert_eq!(row(1), ("project".into(), "untrusted".into(), true));
    assert_eq!(row(2), ("user".into(), "untrusted".into(), true));
    assert_eq!(row(3), ("agents".into(), "trusted".into(), false));
    assert_eq!(row(4), ("plugin".into(), "untrusted".into(), false));
    assert_eq!(row(5), ("registry".into(), "untrusted".into(), true));
    assert_eq!(rows[1]["invocation"], "/skill:mine");
    assert_eq!(rows[1]["scanned"], Value::Null);
    assert_eq!(rows[1]["enableable"], true);

    let r = e.call(skills_rescan, &json!({ "name": "user" }));
    assert_eq!(
        r,
        json!({ "ok": true, "name": "user", "found": true, "trust": "quarantined", "findings": 2, "blocked": true, "reason": "quarantined: flagged" })
    );
    let r = e.call(skills_rescan, &json!({ "name": "plugin" }));
    assert_eq!(
        (r["trust"].as_str(), r["blocked"].as_bool()),
        (Some("suspicious"), Some(false))
    );
    let rows = e.call(skills_list, &Value::Null);
    assert_eq!(
        (rows[2]["trust"].as_str(), rows[2]["enableable"].as_bool()),
        (Some("quarantined"), Some(false))
    );
    assert_eq!(rows[4]["scanned"]["findings"], 1);
    let ledger =
        std::fs::read_to_string(e.dir.0.join("home/.omp/lucid-skill-scans.jsonl")).expect("ledger");
    assert!(
        ledger.starts_with(r#"{"key":"user:user","trust":"quarantined","findings":2,"at":""#),
        "{ledger}"
    );
    assert_eq!(locked(&e.host.blocks).len(), 1);
    assert_eq!(
        e.call(skills_rescan, &json!({ "name": "nope" }))["found"],
        false
    );
}

#[test]
fn no_write_waits_for_a_discovery() {
    let e = Engine::new();
    e.skill("ws/.omp/skills/mine", "mine", "clean");
    *locked(&e.host.free_at_discovery) = Some((e.locks(), e.ws().join(".omp")));
    let mine = json!({ "name": "mine" });
    for route in [skills_inspect, skills_rescan, skills_publish, skills_remove] {
        assert_eq!(e.call(route, &mine)["ok"], true);
    }
}

/// The write locks lie below `~/.omp`: none in the workspace, which is the user's own and where an agent writes, and
/// none beside a registry, whose parent may not be writable.
#[cfg(unix)]
#[test]
fn no_write_locks_beside_what_it_writes() {
    use std::os::unix::fs::{PermissionsExt as _, symlink};
    let mut e = Engine::new();
    e.skill("ws/.omp/skills/mine", "mine", "clean");
    // What an agent in the workspace can put where a lock of the workspace would lie.
    let planted = e.ws().join(".omp/locks");
    std::fs::create_dir_all(e.dir.0.join("elsewhere")).expect("folder");
    symlink(e.dir.0.join("elsewhere"), &planted).expect("linked");
    let policy = e.dir.0.join("policy");
    let store = policy.join("registry");
    std::fs::create_dir_all(&store).expect("folder");
    std::fs::set_permissions(&policy, std::fs::Permissions::from_mode(0o500)).expect("read only");
    let local_root = store.to_string_lossy().into_owned();
    e.routes.registry = Arc::new(move || {
        Some(SkillRegistryConfig {
            local_root: Some(local_root.clone()),
            ..SkillRegistryConfig::default()
        })
    });
    let mine = json!({ "name": "mine" });
    for route in [skills_inspect, skills_rescan, skills_publish, skills_remove] {
        let done = e.call(route, &mine);
        assert_eq!(done["ok"], true, "{done}");
    }
    std::fs::set_permissions(&policy, std::fs::Permissions::from_mode(0o700)).expect("restored");
    assert!(store.join("mine/1.0.0/SKILL.md").is_file());
    assert!(!policy.join("locks").exists());
    assert!(!e.ws().join("locks").exists());
    assert!(planted.symlink_metadata().expect("there").is_symlink());
    assert_eq!(
        std::fs::read_dir(e.dir.0.join("elsewhere"))
            .expect("folder")
            .count(),
        0
    );
    assert!(e.dir.0.join("home/.omp/locks").is_dir());
}

/// The lock lies where an agent can write too; the user's way to delete a skill it planted never depends on it.
#[cfg(unix)]
#[test]
fn a_skill_is_removed_though_its_lock_cannot_be_had() {
    let e = Engine::new();
    let dir = e.skill("ws/.omp/skills/mine", "mine", "clean");
    std::fs::create_dir_all(e.dir.0.join("elsewhere")).expect("folder");
    std::fs::create_dir_all(e.dir.0.join("home/.omp")).expect("folder");
    std::os::unix::fs::symlink(e.dir.0.join("elsewhere"), e.dir.0.join("home/.omp/locks"))
        .expect("linked");
    let done = e.call(skills_remove, &json!({ "name": "mine" }));
    assert_eq!(done["ok"], true, "{done}");
    assert!(!dir.exists());
}

#[test]
fn a_byte_order_mark_before_a_body_is_passed_over() {
    let e = Engine::new();
    let answer = skills_import(&e.routes, "\u{feff}{}".as_bytes());
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.body, r#"{"ok":true,"data":{"results":[]}}"#);
}

#[test]
fn a_rescan_waits_for_an_install_another_engine_has_under_way() {
    let e = Engine::new();
    let dir = e.skill("ws/.omp/skills/mine", "mine", "clean");
    // Another engine is swapping the skill's folder, under its lock.
    let held = e
        .locks()
        .writer(&e.ws().join(".omp"), std::time::Duration::ZERO)
        .expect("free");
    let aside = dir.with_file_name(".mine.x.old");
    std::fs::rename(&dir, &aside).expect("aside");
    let r = std::thread::scope(|s| {
        let rescan = s.spawn(|| e.call(skills_rescan, &json!({ "name": "mine" })));
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::rename(&aside, &dir).expect("back");
        drop(held);
        rescan.join().expect("rescan")
    });
    assert_eq!(
        (r["trust"].as_str(), r["blocked"].as_bool()),
        (Some("trusted"), Some(false)),
        "{r}"
    );
    assert!(locked(&e.host.blocks).is_empty());
}

#[test]
fn a_rescan_without_a_scanner_or_a_readable_file_quarantines() {
    let e = Engine::with(Host {
        dead: true,
        ..Host::default()
    });
    e.skill("ws/.omp/skills/mine", "mine", "clean");
    let r = e.call(skills_rescan, &json!({ "name": "mine" }));
    assert_eq!(
        (r["trust"].as_str(), r["reason"].as_str()),
        (
            Some("quarantined"),
            Some("scanner unavailable: scanner not running")
        )
    );
    let e = Engine::new();
    let base = e.skill("ws/.omp/skills/gone", "gone", "clean");
    std::fs::remove_file(base.join("SKILL.md")).expect("removed");
    let r = e.call(skills_rescan, &json!({ "name": "gone" }));
    assert_eq!(
        (r["trust"].as_str(), r["blocked"].as_bool()),
        (Some("quarantined"), Some(true))
    );
    assert!(locked(&e.host.scanned).is_empty(), "no scan ran");
}

#[test]
fn a_rescan_records_a_skill_md_it_cannot_read_whole() {
    let large = Engine::new();
    let base = large.skill("ws/.omp/skills/mine", "mine", "clean");
    std::fs::write(base.join("SKILL.md"), vec![b'a'; 16 * 1024 * 1024 + 1]).expect("large");
    let outside = Engine::new();
    outside.skill("ws/.omp/skills/mine", "mine", "clean");
    let other = outside.dir.0.join("elsewhere.md");
    std::fs::write(&other, "clean").expect("written");
    locked(&outside.host.skills)[0].file_path = other;
    for e in [large, outside] {
        let r = e.call(skills_rescan, &json!({ "name": "mine" }));
        assert_eq!(
            (r["trust"].as_str(), r["blocked"].as_bool()),
            (Some("quarantined"), Some(true))
        );
        assert_eq!(e.call(skills_list, &Value::Null)[0]["trust"], "quarantined");
        let blocks = locked(&e.host.blocks);
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            (blocks[0].tool, blocks[0].findings.as_str()),
            ("skill_rescan", "unreadable")
        );
        assert!(locked(&e.host.scanned).is_empty(), "no scan ran");
    }
}

#[test]
fn inspect_gives_the_start_of_the_skill_its_files_and_its_origin() {
    let e = Engine::new();
    let base = e.skill("ws/.omp/skills/big", "big", &"x".repeat(30_000));
    std::fs::create_dir_all(base.join("scripts/sub")).expect("dirs");
    std::fs::write(base.join("scripts/run.sh"), "").expect("file");
    std::fs::write(base.join(".lucid-registry.json"), r#"{"registryRef":"oci://r","version":"2","keyId":"k","installedAt":"T","filesLeftOut":1,"replacedFolder":".omp/skills-replaced/big.ab"}"#).expect("marker");
    let r = e.call(skills_inspect, &json!({ "name": "big" }));
    assert_eq!(r["body"].as_str().map(str::len), Some(20_000));
    assert_eq!(
        r["resources"],
        json!([{ "dir": "scripts", "files": ["run.sh"] }])
    );
    let p = r["provenance"].as_str().expect("provenance");
    assert!(p.starts_with("from registry oci://r@2 · signed by k · installed T · 1 extra file of this skill was not installed"), "{p}");
    assert!(
        p.ends_with("is kept at .omp/skills-replaced/big.ab."),
        "{p}"
    );
    assert_eq!(
        e.call(skills_inspect, &json!({ "name": 5 })),
        json!({ "ok": false, "name": "5", "reason": "skill not found" })
    );
}

#[test]
fn remove_deletes_only_a_skill_of_a_removable_root() {
    let e = Engine::new();
    let mine = e.skill("ws/.omp/skills/mine", "mine", "a");
    let user = e.skill("home/.omp/skills/user", "user", "a");
    let agents = e.skill("home/.agents/skills/agents", "agents", "a");
    let all = e.skill("ws/.omp/skills", "all", "a");
    assert_eq!(
        e.call(skills_remove, &json!({ "name": "agents" }))["reason"],
        "agents skills are immutable"
    );
    assert_eq!(
        e.call(skills_remove, &json!({ "name": "all" }))["reason"],
        "unsafe skill path"
    );
    assert!(all.exists() && agents.exists());
    for (name, at, root) in [("mine", mine, "project"), ("user", user, "user")] {
        assert_eq!(
            e.call(skills_remove, &json!({ "name": name })),
            json!({ "ok": true, "name": name, "removed": true, "root": root })
        );
        assert!(!at.exists(), "{name}");
    }
}

#[test]
fn switching_built_ins_restarts_the_agent_only_on_a_change_and_never_mid_turn() {
    let e = Engine::new();
    let file = e.dir.0.join("home/.omp/lucid-skill-enabled.json");
    let off = json!({ "overrides": { "builtin:lucid-sketch": false, "builtin:comparison-report": true, "other": false } });
    assert_eq!(e.call(skills_set, &off), json!({ "changed": true }));
    assert_eq!(
        std::fs::read_to_string(&file).expect("file"),
        "{\"builtin:lucid-sketch\":false}\n"
    );
    assert_eq!(e.call(skills_set, &off), json!({ "changed": false }));
    assert_eq!(e.host.restarts.load(Ordering::Relaxed), 1);
    e.host.running.store(true, Ordering::Relaxed);
    let a = skills_set(&e.routes, br#"{"overrides":{}}"#);
    assert_eq!(
        (a.status, a.body.as_str()),
        (
            409,
            r#"{"ok":false,"error":"Stop the active turn before changing native skills."}"#
        )
    );
    assert_eq!(
        skills_set(&e.routes, br#"{"overrides":{"builtin:lucid-sketch":1}}"#).status,
        500
    );
    assert_eq!(skills_set(&e.routes, b"null").status, 500);
}

#[test]
fn import_writes_clean_files_holds_flagged_ones_and_takes_twenty() {
    let e = Engine::new();
    let files = json!([
        { "name": "My Skill.MD", "content": "---\ndescription: d\n---\nbody" },
        { "name": "x.md", "content": "---\nname: 'Named One'\n---\nbody" },
        { "name": "bad.md", "content": "FLAG" },
        { "content": "  " },
    ]);
    let r = e.call(skills_import, &json!({ "files": files }));
    let results = &r["results"];
    let path = Path::new(".omp")
        .join("skills")
        .join("my-skill")
        .join("SKILL.md");
    assert_eq!(
        results[0],
        json!({ "ok": true, "name": "my-skill", "written": true, "path": path.to_string_lossy(), "trustLabel": "trusted", "findings": 0 })
    );
    assert_eq!(results[1]["name"], "named-one");
    assert_eq!(
        (
            results[2]["blocked"].as_bool(),
            results[2]["trustLabel"].as_str()
        ),
        (Some(true), Some("quarantined"))
    );
    assert_eq!(
        results[3],
        json!({ "ok": false, "name": "skill", "reason": "empty file" })
    );
    assert!(e.ws().join(".omp/skills/my-skill/SKILL.md").is_file());
    assert!(!e.ws().join(".omp/skills/bad").exists());
    let many: Vec<Value> = (0..25)
        .map(|i| json!({ "name": format!("n{i}"), "content": "c" }))
        .collect();
    let r = e.call(skills_import, &json!({ "files": many }));
    assert_eq!(r["results"].as_array().map(Vec::len), Some(20));
}

#[test]
fn publish_sends_the_whole_skill_md_and_obeys_the_policy() {
    let mut e = Engine::new();
    let body = "y".repeat(50_000);
    e.skill("ws/.omp/skills/big", "big", &body);
    let r = e.call(
        skills_publish,
        &json!({ "name": "big", "version": "2", "targets": ["local", "cloud", 5] }),
    );
    assert_eq!(r["ok"], true);
    assert_eq!(r["receipts"][0]["signed"], false);
    assert_eq!(
        r["receipts"][1]["reason"],
        "no publisher configured for target"
    );
    let loaded = load_from_local_registry("big", Some("2"), &e.dir.0.join("registry"), &e.locks())
        .expect("published");
    assert_eq!(loaded.content, body);
    // What `inspect` says of a skill omp does not have; an empty file has nothing to publish, one of blanks does.
    assert_eq!(
        e.call(skills_publish, &json!({ "name": "none" })),
        json!({ "ok": false, "receipts": [], "reason": "skill not found" })
    );
    e.skill("ws/.omp/skills/empty", "empty", "");
    assert_eq!(
        e.call(skills_publish, &json!({ "name": "empty" })),
        json!({ "ok": false, "receipts": [], "reason": "skill not found or empty" })
    );
    e.skill("ws/.omp/skills/blank", "blank", " \n");
    assert_eq!(
        e.call(skills_publish, &json!({ "name": "blank" }))["ok"],
        true
    );
    e.routes.policy = Arc::new(|| Some("off".into()));
    let r = e.call(
        skills_publish,
        &json!({ "name": "big", "targets": ["local"] }),
    );
    assert_eq!(
        (r["ok"].as_bool(), r["receipts"][0]["reason"].as_str()),
        (Some(false), Some("off"))
    );
}

#[test]
fn a_registry_install_through_the_route() {
    let e = Engine::new();
    assert_eq!(
        e.call(skills_registry_install, &json!({}))["reason"],
        "missing artifact"
    );
    let r = e.call(
        skills_registry_install,
        &json!({ "artifact": artifact("1", &[("a.md", "A")]) }),
    );
    assert_eq!(
        (r["ok"].as_bool(), r["trust"].as_str(), r["keyId"].as_str()),
        (Some(true), Some("untrusted"), Some("pub"))
    );
    assert!(e.ws().join(".omp/skills/s/a.md").is_file());
}

#[test]
fn user_commands_are_checked_saved_listed_and_deleted() {
    let e = Engine::new();
    let draft = json!({ "command": { "name": "/PR", "body": "review $ARGS", "description": " d ", "created_at": 5 } });
    let r = e.call(usercommand_create, &draft);
    assert_eq!(
        (
            r["ok"].as_bool(),
            r["name"].as_str(),
            r["command"]["mode"].as_str()
        ),
        (Some(true), Some("pr"), Some("send"))
    );
    let file = std::fs::read_to_string(e.ws().join(".omp/commands/pr.json")).expect("saved");
    assert!(file.starts_with("{\n  \"name\": \"pr\",\n  \"description\": \"d\",\n  \"body\": \"review $ARGS\",\n  \"mode\": \"send\",\n  \"spec_version\": 1,\n  \"created_at\": 5,"), "{file}");
    for (command, reason) in [
        (
            json!({ "name": "goal", "body": "b" }),
            "name \"goal\" is reserved by a built-in command, choose another",
        ),
        (
            json!({ "name": "k", "body": "token ghp_abcdefghijklmnopqrstuv" }),
            "embeds a secret in body. Keep credentials in the vault, not a command body",
        ),
        (
            json!({ "name": "f", "body": "FLAG" }),
            "quarantined: flagged",
        ),
        (json!("x"), "command must be an object"),
    ] {
        let r = e.call(usercommand_create, &json!({ "command": command }));
        assert_eq!(
            (r["ok"].as_bool(), r["reason"].as_str()),
            (Some(false), Some(reason))
        );
    }
    assert_eq!(
        locked(&e.host.events)
            .iter()
            .filter(|x| x.starts_with("command_rejected"))
            .count(),
        4
    );
    let list = e.call(usercommand_list, &Value::Null);
    let names: Vec<&str> = list
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, ["pr", "licensing", "providers"]);
    // The keys as the TypeScript has them: a shipped command is written with its body last.
    let keys = |i: usize| -> Vec<&str> {
        let command = list[i].as_object().expect("a command");
        command.keys().map(String::as_str).collect()
    };
    assert_eq!(keys(0)[2..4], ["body", "mode"]);
    assert_eq!(keys(1).last(), Some(&"body"));
    assert_eq!(
        e.call(usercommand_delete, &json!({ "name": "../pr" })),
        json!({ "deleted": false })
    );
    assert_eq!(
        e.call(usercommand_delete, &json!({ "name": "pr" })),
        json!({ "deleted": true })
    );
    assert!(!e.ws().join(".omp/commands/pr.json").exists());
}

#[test]
fn an_activation_is_recorded_with_names_only() {
    let e = Engine::new();
    let r = e.call(
        skill_activated,
        &json!({ "command": "c".repeat(90), "name": "n", "source": "other", "prompt": "secret" }),
    );
    assert_eq!(r, json!({ "recorded": true }));
    assert_eq!(
        *locked(&e.host.events),
        [format!(
            "skill_activated command={} name=n source=bundled",
            "c".repeat(80)
        )]
    );
}

// An engine that owns the `skills` group holds `<data folder>/locks/skills.lock` for its whole run, and a folder
// written here may be that data folder: each write has to go through beside it, without waiting.

fn run_lock(folder: &Path) -> lucid_base::common_lock::FileLock {
    lucid_base::common_lock::group_lock(folder, "skills", std::time::Duration::ZERO)
        .expect("lock")
        .expect("free")
}

/// What `call` gives. A call that waits for a lock takes 10 s.
fn at_once<T>(call: impl FnOnce() -> T) -> T {
    let start = std::time::Instant::now();
    let out = call();
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "it waited {:?}",
        start.elapsed()
    );
    out
}

#[test]
fn a_switch_is_stored_beside_the_run_lock() {
    let e = Engine::new();
    let _run = run_lock(&e.dir.0.join("home/.omp"));
    let off = json!({ "overrides": { "builtin:lucid-sketch": false } });
    let r = at_once(|| e.call(skills_set, &off));
    assert_eq!(r["changed"], true);
}

#[test]
fn an_import_is_written_beside_the_run_lock() {
    let e = Engine::new();
    let _run = run_lock(&e.ws().join(".omp"));
    let files = json!({ "files": [{ "name": "mine.md", "content": "clean" }] });
    let r = at_once(|| e.call(skills_import, &files));
    assert_eq!(r["results"][0]["written"], true, "{r}");
}

#[test]
fn a_command_is_saved_and_deleted_beside_the_run_lock() {
    let e = Engine::new();
    let _run = run_lock(&e.ws().join(".omp"));
    let draft = json!({ "command": { "name": "pr", "body": "review" } });
    let r = at_once(|| e.call(usercommand_create, &draft));
    assert_eq!(r["ok"], true, "{r}");
    let r = at_once(|| e.call(usercommand_delete, &json!({ "name": "pr" })));
    assert_eq!(r, json!({ "deleted": true }));
}

#[test]
fn a_registry_skill_is_installed_beside_the_run_lock() {
    let e = Engine::new();
    let _run = run_lock(&e.ws().join(".omp"));
    let body = json!({ "artifact": artifact("1", &[]) });
    let r = at_once(|| e.call(skills_registry_install, &body));
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn a_skill_is_published_and_loaded_beside_the_run_lock() {
    let e = Engine::new();
    e.skill("ws/.omp/skills/mine", "mine", "clean");
    // Where the write locks lie may be an engine's data folder.
    let _run = run_lock(&e.dir.0.join("home/.omp"));
    let r = at_once(|| e.call(skills_publish, &json!({ "name": "mine" })));
    assert_eq!(r["ok"], true, "{r}");
    let registry = e.dir.0.join("registry");
    let loaded = at_once(|| load_from_local_registry("mine", None, &registry, &e.locks()));
    assert_eq!(loaded.map(|a| a.content).as_deref(), Some("clean"));
}

#[test]
fn a_skill_is_read_rescanned_and_removed_beside_the_run_lock() {
    let e = Engine::new();
    let dir = e.skill("ws/.omp/skills/mine", "mine", "clean");
    let user = e.skill("home/.omp/agent/skills/user", "user", "clean");
    // The workspace, and the folder of the verdict ledger and the user's skills.
    let _runs = [
        run_lock(&e.ws().join(".omp")),
        run_lock(&e.dir.0.join("home/.omp")),
    ];
    let mine = json!({ "name": "mine" });
    let r = at_once(|| e.call(skills_inspect, &mine));
    assert_eq!(r["ok"], true, "{r}");
    let r = at_once(|| e.call(skills_rescan, &mine));
    assert_eq!(r["trust"], "trusted", "{r}");
    let ledger = std::fs::read_to_string(e.dir.0.join("home/.omp/lucid-skill-scans.jsonl"))
        .expect("recorded");
    assert!(ledger.contains("mine"), "{ledger}");
    for (name, dir) in [("mine", dir), ("user", user)] {
        let r = at_once(|| e.call(skills_remove, &json!({ "name": name })));
        assert_eq!(r["removed"], true, "{r}");
        assert!(!dir.exists());
    }
}

const RACE: &str = "LUCID_SKILL_RACE";

/// One engine of the race below: installs its version again and again. Runs only as that test's child.
#[test]
fn race_engine() {
    let Ok(job) = std::env::var(RACE) else {
        return;
    };
    let (version, ws) = job.split_once(' ').expect("job");
    let files: Vec<(String, String)> = (0..8)
        .map(|i| (format!("v{version}/{i}.md"), "x".repeat(4096)))
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let a = lucid_policy::json::Value::parse(&artifact(version, &files).to_string()).expect("json");
    let keys = trusted_keys(&format!("[{}]", key().1));
    let host = Host::default();
    // both start together
    let ready = Path::new(ws).join(format!("ready-{version}"));
    std::fs::write(&ready, "").expect("ready");
    let other = Path::new(ws).join(if version == "1" { "ready-2" } else { "ready-1" });
    let start = std::time::Instant::now();
    while !other.exists() {
        assert!(
            start.elapsed().as_secs() < 60,
            "the other engine never came"
        );
        std::thread::yield_now();
    }
    for i in 0..150 {
        let r = install_registry_skill(
            &a,
            Path::new(ws),
            &Locks::of_home(Path::new(ws)),
            &keys,
            &host,
        );
        assert!(
            r.ok && r.reason.is_none(),
            "engine {version}, install {i}: {r:?}"
        );
    }
}

#[test]
fn two_engines_installing_one_skill_at_once_leave_one_of_them_whole() {
    let dir = TempDir::new();
    let ws = dir.0.to_string_lossy().into_owned();
    let engine = |version: &str| {
        std::process::Command::new(std::env::current_exe().expect("this test"))
            .args(["--exact", "race_engine", "--nocapture"])
            .env(RACE, format!("{version} {ws}"))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("engine")
    };
    for child in [engine("1"), engine("2")] {
        let out = child.wait_with_output().expect("ran");
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let skill = dir.0.join(".omp/skills/s");
    let marker: Value = serde_json::from_str(
        &std::fs::read_to_string(skill.join(".lucid-registry.json")).expect("marker"),
    )
    .expect("json");
    let version = marker["version"].as_str().expect("version");
    let files = marker["files"].as_object().expect("files");
    assert_eq!(files.len(), 9);
    for path in files.keys() {
        assert!(skill.join(path).is_file(), "{path}");
    }
    let folders: Vec<_> = std::fs::read_dir(&skill)
        .expect("skill")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('v'))
        .collect();
    assert_eq!(
        folders,
        [format!("v{version}")],
        "files of one install only"
    );
    let left: Vec<_> = std::fs::read_dir(dir.0.join(".omp/skills"))
        .expect("skills")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert_eq!(left, ["s"], "no working folder stayed");
    assert!(
        !dir.0.join(".omp/skills-replaced").exists(),
        "an engine saw a half-written folder"
    );
}
