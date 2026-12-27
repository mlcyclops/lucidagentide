// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/mcp/registry.test.ts`, and what the port adds.

#![expect(clippy::unwrap_used, reason = "helpers of tests")]

#[path = "../../lucid-vault/tests/common/mod.rs"]
mod common;

use std::fs;

use common::Scratch;
use lucid_features::remote_agents::{AgentInput, RemoteAgents};
use serde_json::{Value, json};

fn agent(name: &str, command: &str) -> AgentInput {
    AgentInput {
        name: name.to_owned(),
        command: command.to_owned(),
        args: vec!["acp".to_owned()],
        ..AgentInput::default()
    }
}

fn registry(s: &Scratch) -> RemoteAgents {
    RemoteAgents::new(s.0.join("agents.json").to_str(), &s.0)
}

fn id(entry: &Value) -> &str {
    entry["id"].as_str().unwrap()
}

#[test]
fn ts_registry_upsert_persists_a_normalized_entry() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    let input = AgentInput {
        kind: Some("hermes".to_owned()),
        ..agent("  hermes-prod ", " hermes ")
    };
    let e = r.upsert(&input).unwrap();
    assert!(id(&e).starts_with("agent-") && id(&e).len() == 14);
    assert_eq!(
        r.list(),
        [
            json!({"id": e["id"], "name": "hermes-prod", "kind": "hermes", "command": "hermes", "args": ["acp"], "enabled": true})
        ]
    );
    assert_eq!(r.get(id(&e)), Some(e));
}

#[test]
fn ts_registry_the_same_id_updates_in_place() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    let e = r.upsert(&agent("a", "hermes")).unwrap();
    r.upsert(&agent("other", "hermes")).unwrap();
    let again = AgentInput {
        id: Some(id(&e).to_owned()),
        allow: true,
        max_queue: Some(3.9),
        job_timeout_ms: Some(-1.0),
        ..agent("renamed", "hermes")
    };
    r.upsert(&again).unwrap();
    let all = r.list();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0]["name"], "renamed");
    assert_eq!(all[0]["permissionPolicy"], "allow");
    assert_eq!(all[0]["maxQueue"], json!(3));
    assert_eq!(all[0].get("jobTimeoutMs"), None);
    assert_eq!(all[1].get("permissionPolicy"), None);
}

#[test]
fn ts_registry_an_entry_can_be_switched_off_and_removed() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    let e = r.upsert(&agent("oc", "openclaw")).unwrap();
    r.set_enabled(id(&e), false).unwrap();
    assert_eq!(r.get(id(&e)).unwrap()["enabled"], false);
    r.set_enabled("nobody", true).unwrap();
    r.remove(id(&e)).unwrap();
    assert_eq!(r.list().len(), 0);
}

#[test]
fn ts_registry_a_server_only_for_entries_that_are_on() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    let on = r.upsert(&agent("on", "hermes")).unwrap();
    let off = AgentInput {
        enabled: Some(false),
        ..agent("off", "openclaw")
    };
    r.upsert(&off).unwrap();
    r.upsert(&agent("no command", " ")).unwrap();
    let file = s.0.join("agents.json");
    assert_eq!(
        r.mcp_servers("/abs/lucid"),
        [json!({
            "name": format!("agentfw-{}", id(&on)),
            "command": "/abs/lucid",
            "args": ["agent-firewall", "--conn", id(&on)],
            "env": [{"name": "LUCID_AGENTS_FILE", "value": file.to_str()}],
        })]
    );
    // The user's own file needs no telling.
    let home = RemoteAgents::new(None, &s.0);
    home.upsert(&agent("on", "hermes")).unwrap();
    assert!(s.0.join(".omp").join("lucid-agents.json").exists());
    assert_eq!(home.mcp_servers("/abs/lucid")[0]["env"], json!([]));
}

#[cfg(unix)]
#[test]
fn ts_registry_the_file_is_the_users_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let s = Scratch::new("agents");
    let r = RemoteAgents::new(None, &s.0);
    let file = s.0.join(".omp").join("lucid-agents.json");
    r.upsert(&agent("x", "hermes")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    r.upsert(&agent("y", "hermes")).unwrap();
    let mode = |p| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&file), mode(&s.0.join(".omp"))), (0o600, 0o700));
}

/// What another build wrote stays, and what is no entry is left out.
#[test]
fn char_registry_a_foreign_field_stays_and_odd_files_have_no_entries() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    let file = s.0.join("agents.json");
    for odd in ["", "[]", "7", "{\"agents\":{}}", "{"] {
        fs::write(&file, odd).unwrap();
        assert_eq!(r.list().len(), 0, "{odd}");
    }
    let theirs = json!({"id": "a", "command": "c", "args": [], "new": 1});
    fs::write(&file, json!({"agents": [theirs, {"id": "b"}]}).to_string()).unwrap();
    r.upsert(&agent("x", "hermes")).unwrap();
    assert_eq!(r.list()[0], theirs);
    assert_eq!(r.list().len(), 2);
}

/// A file that is there and not understood is never replaced, and what is no entry of ours stays in it.
#[test]
fn char_registry_a_write_keeps_what_it_does_not_understand() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    let file = s.0.join("agents.json");
    for odd in ["", "[]", "7", "{\"agents\":{}}", "{\"other\":1}", "{"] {
        fs::write(&file, odd).unwrap();
        let e = r.upsert(&agent("x", "hermes")).unwrap_err();
        assert!(e.to_string().contains("not understood"), "{e}");
        r.remove("x").unwrap_err();
        r.set_enabled("x", true).unwrap_err();
        assert_eq!(fs::read_to_string(&file).unwrap(), odd);
    }
    let theirs = json!({"id": "b", "url": "acp://x"});
    let all = json!({"format": 2, "agents": [theirs, "text"]});
    fs::write(&file, all.to_string()).unwrap();
    let e = r.upsert(&agent("x", "hermes")).unwrap();
    r.set_enabled(id(&e), false).unwrap();
    assert_eq!(r.list().len(), 1);
    r.remove(id(&e)).unwrap();
    let after: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(after, all);
}

/// A file that cannot be read stays as it is.
#[test]
fn char_registry_a_file_that_cannot_be_read_is_not_replaced() {
    let s = Scratch::new("agents");
    let r = registry(&s);
    fs::create_dir(s.0.join("agents.json")).unwrap();
    assert_eq!(r.list().len(), 0);
    r.upsert(&agent("x", "hermes")).unwrap_err();
    r.remove("x").unwrap_err();
    r.set_enabled("x", true).unwrap_err();
    assert!(s.0.join("agents.json").is_dir());
}
