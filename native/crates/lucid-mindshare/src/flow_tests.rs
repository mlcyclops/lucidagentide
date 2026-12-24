// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Two devices end to end through the commands, with stores written the way store.ts writes them (the run
//! against the real TypeScript code is `tests/ts_e2e.rs`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::cli::{Context, run};
use crate::records::{ACTIVE, FORGOTTEN};
use crate::store::testing::{Unlock, create};
use crate::store::{Fact, Graph, STORE_FILE, Store};

const OLD: &str = "2026-01-01T00:00:00.000Z";
const CUI_BYTES: &[u8] = b"cui store bytes";

fn entity(id: &str, name: &str, kind: &str) -> Value {
    json!({ "id": id, "name": name, "kind": kind, "trust_label": "trusted", "confidence": 1, "created_at": OLD })
}

fn fact(id: &str, entity_id: &str, statement: &str, scope: &str, status: &str) -> Value {
    json!({ "id": id, "entity_id": entity_id, "statement": statement, "scope": scope, "trust_label": "trusted",
            "confidence": 0.8, "source_session_id": "s1", "status": status, "promoted_at": OLD })
}

fn graph_a() -> Graph {
    serde_json::from_value(json!({
        "entities": [entity("a1", "Editor", "user:preference"), entity("a2", "Rust", "user:skill"),
                     entity("a3", "LUCID", "user:goal"), entity("a4", "Coffee", "user:preference")],
        "facts": [fact("af1", "a1", "Prefers dark themes in every editor", "personal", ACTIVE),
                  fact("af2", "a2", "Writes Rust daily", "work", ACTIVE),
                  fact("af3", "a3", "Ship Lucid Mind Share v0", "work", ACTIVE),
                  fact("af4", "a4", "Drinks coffee   black", "personal", FORGOTTEN),
                  fact("af5", "a2", "Program detail that must never leave", "cui", ACTIVE)],
        "links": [{ "id": "al1", "from_entity_id": "a2", "to_entity_id": "a3", "relation": "used_for", "created_at": OLD }],
        "exports": [],
    }))
    .unwrap()
}

fn graph_b() -> Graph {
    serde_json::from_value(json!({
        "entities": [entity("b1", "Keyboard", "user:preference"), entity("b2", "Windows", "user:skill"),
                     entity("b3", "LUCID", "user:goal"), entity("b4", "Coffee", "user:preference")],
        "facts": [fact("bf1", "b1", "Uses a split keyboard", "personal", ACTIVE),
                  fact("bf2", "b2", "Builds on FastPC with Windows", "work", ACTIVE),
                  fact("bf3", "b3", "Ship Lucid Mind Share v0", "work", ACTIVE),
                  fact("bf4", "b4", "Drinks coffee black", "personal", ACTIVE)],
        "links": [],
    }))
    .unwrap()
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

/// Two homes and a shared folder in a temporary directory.
struct World {
    dir: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
    share: String,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, share) = (dir.path().join("a"), dir.path().join("b"), dir.path().join("share"));
        std::fs::create_dir_all(&share).unwrap();
        create(&a, "pw", &graph_a(), Unlock::Protectors);
        create(&b, "pw", &graph_b(), Unlock::Envelope);
        std::fs::write(a.join("lucid-cui.kg.enc"), CUI_BYTES).unwrap();
        Self {
            a,
            b,
            share: share.to_str().unwrap().to_owned(),
            dir,
        }
    }

    fn ctx(home: &Path, passphrase: Option<&str>, code: Option<&str>) -> Context {
        Context {
            omp_home: home.to_path_buf(),
            passphrase: passphrase.map(str::to_owned),
            code: code.map(str::to_owned),
        }
    }

    fn cli(ctx: &Context, args: &[&str]) -> String {
        let args = strings(args);
        let mut out: Vec<u8> = Vec::new();
        run(&args, ctx, &mut out).unwrap_or_else(|e| panic!("{args:?} failed: {e}"));
        String::from_utf8(out).unwrap()
    }

    fn fails(ctx: &Context, args: &[&str]) -> bool {
        run(&strings(args), ctx, &mut Vec::<u8>::new()).is_err()
    }

    /// `init` on A (code to a file), `join` on B; returns the code.
    fn enroll(&self) -> String {
        let code_file = self.dir.path().join("code.txt");
        let code_arg = code_file.to_str().unwrap();
        let share = self.share.as_str();
        let init = ["init", "--name", "Mac", "--folder", share, "--kind", "laptop", "--code-out", code_arg];
        let out = Self::cli(&Self::ctx(&self.a, Some("pw"), None), &init);
        assert!(out.contains("Recovery code written to"), "{out}");
        assert!(!out.contains("Recovery code: "), "with --code-out the code is not printed");
        let code = std::fs::read_to_string(code_file).unwrap().trim().to_owned();
        assert!(Self::fails(&Self::ctx(&self.a, Some("pw"), None), &["init", "--name", "Again"]), "a second init is refused");
        let zeros = "0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000-0000";
        let join = ["join", "--name", "FastPC", "--folder", share, "--kind", "desktop"];
        assert!(Self::fails(&Self::ctx(&self.b, Some("pw"), Some(zeros)), &join), "join refuses a wrong code");
        Self::cli(&Self::ctx(&self.b, Some("pw"), Some(&code)), &join);
        code
    }

    fn sync(home: &Path) -> String {
        Self::cli(&Self::ctx(home, Some("pw"), None), &["sync", "--force"])
    }
}

fn statements(graph: &Graph, status: &str) -> Vec<String> {
    let mut list: Vec<String> = graph
        .facts
        .iter()
        .filter(|f| f.status == status && f.scope != "cui")
        .map(|f| f.statement.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    list.sort();
    list
}

fn assert_converged(world: &World) {
    let union = [
        "Builds on FastPC with Windows",
        "Prefers dark themes in every editor",
        "Ship Lucid Mind Share v0",
        "Uses a split keyboard",
        "Writes Rust daily",
    ];
    for home in [&world.a, &world.b] {
        let graph = Store::open(home, "pw").unwrap().graph;
        assert_eq!(statements(&graph, ACTIVE), union, "{}", home.display());
        assert_eq!(statements(&graph, FORGOTTEN), ["Drinks coffee black"], "{}", home.display());
        assert_eq!(graph.facts.iter().filter(|f| f.statement.starts_with("Ship")).count(), 1, "the shared fact once");
        assert_eq!(graph.links.len(), 1);
    }
    let a = Store::open(&world.a, "pw").unwrap().graph;
    assert_eq!(a.facts.iter().filter(|f| f.scope == "cui").count(), 1, "the CUI fact stays where it was");
    let b = Store::open(&world.b, "pw").unwrap().graph;
    assert!(b.facts.iter().all(|f| f.scope != "cui"), "CUI never reaches the other machine");
    let imported: Vec<&Fact> = b.facts.iter().filter(|f| f.statement == "Writes Rust daily").collect();
    assert_eq!(imported[0].confidence, json!(0.8));
    assert!(imported[0].extra.is_empty(), "no source_session_id on an imported fact");
    assert_eq!(std::fs::read(world.a.join("lucid-cui.kg.enc")).unwrap(), CUI_BYTES);
    assert!(world.b.join("mindshare/backups").read_dir().unwrap().next().is_some(), "a backup was taken");
}

fn assert_public_views(world: &World) {
    let ctx = World::ctx(&world.a, None, None);
    let listing: Value = serde_json::from_str(&World::cli(&ctx, &["devices", "--json"])).unwrap();
    assert_eq!(listing.as_array().unwrap().len(), 2);
    assert_eq!(listing[0]["name"], "Mac");
    assert_eq!(listing[0]["this_device"], true);
    assert_eq!(listing[1]["status"], "active");
    let page = world.dir.path().join("machines.html");
    World::cli(&ctx, &["devices", "--html", page.to_str().unwrap()]);
    let html = std::fs::read_to_string(page).unwrap();
    assert!(html.contains("Mac") && html.contains("FastPC"));
    let status = World::cli(&ctx, &["status"]);
    assert!(status.contains("unlock needed for pending count"), "{status}");
    let status = World::cli(&World::ctx(&world.a, Some("pw"), None), &["status"]);
    assert!(status.contains("Pending export: 0 records"), "{status}");
}

#[test]
fn two_devices_converge_forgotten_stays_forgotten_and_cui_never_moves() {
    let world = World::new();
    let envelope_b: Value = serde_json::from_slice(&std::fs::read(world.b.join(STORE_FILE)).unwrap()).unwrap();
    let code = world.enroll();

    let dry = World::cli(&World::ctx(&world.a, Some("pw"), None), &["sync", "--dry-run"]);
    assert!(dry.contains("would merge: +2 facts"), "{dry}");
    assert!(dry.contains("user:preference | Keyboard | Uses a split keyboard"), "{dry}");
    let out_a = World::sync(&world.a);
    assert!(out_a.contains("+2 facts, ~0 forgotten, +0 links from FastPC"), "{out_a}");
    let out_b = World::sync(&world.b);
    assert!(out_b.contains("+2 facts, ~1 forgotten, +1 links from Mac"), "{out_b}");
    let again = World::sync(&world.a);
    assert!(again.contains("+0 facts, ~0 forgotten, +0 links (nothing new"), "{again}");

    assert_converged(&world);
    let envelope_after: Value = serde_json::from_slice(&std::fs::read(world.b.join(STORE_FILE)).unwrap()).unwrap();
    for field in ["v", "custody", "kdf", "wrappedDek"] {
        assert_eq!(envelope_b[field], envelope_after[field], "{field} is kept");
    }
    assert_public_views(&world);

    // Revoke FastPC: its later segments are not applied on the Mac.
    World::cli(&World::ctx(&world.a, Some("pw"), Some(&code)), &["revoke", "FastPC"]);
    let store = Store::open(&world.b, "pw").unwrap();
    let mut graph = store.graph.clone();
    let mut late: Fact = graph.facts[0].clone();
    late.id = "late".to_owned();
    late.statement = "Written after the revocation".to_owned();
    graph.facts.push(late);
    store.save(&graph, &world.b.join("mindshare/backups")).unwrap();
    World::sync(&world.b);
    let after = World::sync(&world.a);
    assert!(after.contains("+0 facts"), "{after}");
    let listing: Value =
        serde_json::from_str(&World::cli(&World::ctx(&world.a, None, None), &["devices", "--json"])).unwrap();
    assert_eq!(listing[1]["status"], "revoked");
}
