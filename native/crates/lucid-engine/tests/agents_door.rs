// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The group `agent-builder` behind the front door beside the modules of `harness/agent` run by bun, each in a
//! workspace of its own: the validator's words, the files written byte for byte, and what is read back. The routes
//! as `desktop/dev.ts` answers them are compared by `real_agents.ts`.

mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Conn, Door, Folder, bun_at, door_with, repo, up};
use lucid_engine::agents::AgentBuilder;
use lucid_engine::owners::OwnerTable;
use lucid_engine::proxy::Limits;
use serde_json::{Value, json};

const TOKEN: &str = "ui-token-ui-token-ui-token-ui-to";

const TYPESCRIPT: &str = r#"
const store = await import("./harness/agent/file_store.ts");
const { validateSpec } = await import("./harness/agent/spec.ts");
const { exportPortableAgent, setupInstructions } = await import("./harness/agent/portable.ts");
const { buildAgent } = await import("./harness/agent/compiler.ts");
const { exportBundle } = await import("./harness/agent/export.ts");
const { specToN8n, n8nToSpec } = await import("./harness/agent/n8n.ts");
const { listTraces, loadTrace } = await import("./harness/agent/trace.ts");
const fs = await import("node:fs");
const { ws, steps } = await Bun.stdin.json();
const out = [];
for (const s of steps) {
  let v = null;
  if (s.op === "validate") v = validateSpec(s.spec).errors;
  else if (s.op === "save") { try { store.saveSpecFile(ws, s.spec); v = true; } catch { v = false; } }
  else if (s.op === "list") v = store.listSpecFiles(ws);
  else if (s.op === "load") v = store.loadSpecFile(ws, s.id);
  else if (s.op === "history") v = store.listSpecHistory(ws, s.id);
  else if (s.op === "bundle") {
    const bundle = exportBundle(buildAgent(s.spec), s.target);
    const dir = `${ws}/.omp/agent-exports/${s.spec.spec_id}/${s.target}`;
    fs.mkdirSync(dir, { recursive: true });
    for (const f of bundle.files) fs.writeFileSync(`${dir}/${f.path}`, f.content);
    v = bundle.manifest.digest;
  } else if (s.op === "share") {
    const file = exportPortableAgent(s.spec, s.at);
    v = { json: JSON.stringify(file, null, 2) + "\n", setup: setupInstructions(s.spec) };
  } else if (s.op === "n8n") {
    const portable = JSON.stringify(exportPortableAgent(s.spec, s.at), null, 2) + "\n";
    v = JSON.stringify(specToN8n(s.spec, portable), null, 2) + "\n";
  } else if (s.op === "import") v = n8nToSpec(s.workflow, s.at);
  else if (s.op === "traces") v = listTraces(ws, s.spec);
  else if (s.op === "trace") v = loadTrace(ws, s.id);
  out.push(v);
}
console.log(JSON.stringify(out));
process.exit(0);
"#;

struct Side {
    home: Folder,
    ws: PathBuf,
}

impl Side {
    fn new() -> Self {
        let home = Folder::new();
        let ws = home.0.join("ws");
        std::fs::create_dir(&ws).expect("made");
        std::fs::write(
            home.0.join("gui.json"),
            json!({ "workspace": ws }).to_string(),
        )
        .expect("written");
        Self { home, ws }
    }

    async fn front(&self, env: HashMap<String, String>) -> Door {
        let group = Arc::new(AgentBuilder::new(
            &self.home.0,
            &repo(),
            self.home.0.join("gui.json"),
            env,
        ));
        let owners = OwnerTable::embedded()
            .with_owners(r#"{"agent-builder":"rust"}"#)
            .expect("a table");
        door_with(
            up("127.0.0.1:1".parse().expect("an address")),
            owners,
            Limits::default(),
            |door| door.with_locals(TOKEN.to_owned(), vec![group]),
        )
        .await
    }

    fn typescript(&self, steps: &[Value]) -> Vec<Value> {
        let out = bun_at(
            &self.home.0,
            TYPESCRIPT,
            &json!({ "ws": self.ws, "steps": steps }),
        );
        out.as_array().expect("a list").clone()
    }
}

fn environment() -> HashMap<String, String> {
    std::env::vars().collect()
}

async fn ask(door: &Door, method: &str, path: &str, token: &str, body: &str) -> (u16, Vec<u8>) {
    let addr = door.addr;
    let (status, _, body) = Conn::open(addr)
        .await
        .ask(format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nx-lucid-token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ))
        .await;
    (status, body)
}

async fn post(door: &Door, path: &str, body: &Value) -> Value {
    let (status, body) = ask(door, "POST", path, TOKEN, &body.to_string()).await;
    assert_eq!(status, 200, "{path}: {}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).expect("JSON")
}

async fn get(door: &Door, path: &str) -> Value {
    let (status, body) = ask(door, "GET", path, TOKEN, "").await;
    assert_eq!(status, 200, "{path}");
    serde_json::from_slice::<Value>(&body).expect("JSON")["data"].clone()
}

/// Every file under `ws/.omp` with its bytes.
fn files(ws: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut folders = vec![ws.join(".omp")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let text = std::fs::read_to_string(&path).expect("text");
                out.insert(path.strip_prefix(ws).expect("inside").to_owned(), text);
            }
        }
    }
    out
}

fn good(id: &str, at: u64) -> Value {
    json!({
        "spec_id": id,
        "spec_version": 2,
        "name": "Triage é \u{1f600} bot",
        "description": " sorts issues ",
        "persona": "short",
        "mode": "built-agent",
        "selfEdit": "off",
        "tools": ["read", "search"],
        "egress": ["example.com"],
        "secrets": [
            { "name": "PLAIN", "kind": "apikey", "purpose": "reads" },
            { "name": "TYPED", "kind": "basic", "provisioning": { "method": "user-input", "instructions": "ask" } },
            { "name": "ticket.ref", "kind": "jwt", "provisioning": {
                "method": "jit-ticket",
                "instructions": "file it",
                "provider": { "kind": "vault", "ref": "vault:kv/x" },
                "ticket": { "system": "Desk", "rationale": "needed", "template": { "b": "2", "10": "ten", "2": "two" } },
            } },
        ],
        "nodes": [
            { "id": "z", "kind": "branch", "label": "which", "x": 1.5, "retry": { "max": 2, "backoffMs": 0 } },
            { "id": "a", "kind": "tool", "label": "look", "tool": "read", "timeoutMs": 5000 },
            { "id": "b", "kind": "prompt", "label": "say", "prompt": "  Say it.  " },
            { "id": "c", "kind": "subagent", "label": "ask", "subagentSpecId": "other" },
            { "id": "d", "kind": "approval", "label": "ok?" },
        ],
        "edges": [
            { "id": "e1", "from": "z", "to": "b", "label": "yes" },
            { "id": "e2", "from": "z", "to": "a" },
            { "id": "e3", "from": "a", "to": "c" },
            { "id": "e4", "from": "b", "to": "d" },
        ],
        "kept": { "whole": 3.0, "big": 1e21, "small": 1e-7 },
        "created_at": 1_700_000_000_000_u64,
        "updated_at": at,
    })
}

fn bad() -> Vec<Value> {
    let change = |key: &str, value: Value| {
        let mut spec = good("x", 1);
        spec[key] = value;
        spec
    };
    vec![
        json!(null),
        json!(7),
        json!([]),
        json!({}),
        change("spec_id", json!("  ")),
        change("spec_version", json!("2")),
        change("mode", json!("other")),
        change("description", json!(3)),
        change("tools", json!([1])),
        change("tools", json!([])),
        change("secrets", json!({})),
        change(
            "secrets",
            json!([1, {}, { "name": "a b", "kind": "x", "value": "v" }]),
        ),
        change(
            "secrets",
            json!([
                { "name": "A", "kind": "pem", "provisioning": 4 },
                { "name": "A", "kind": "pem", "provisioning": { "method": "no", "instructions": 1, "secret": "s", "provider": { "kind": "aws-sm", "ref": "gcp:x" }, "ticket": { "system": "", "rationale": 2, "template": { "a": 1 } } } },
            ]),
        ),
        change("nodes", json!([])),
        change(
            "nodes",
            json!([1, { "id": "a", "kind": "tool", "label": "" }, { "id": "a", "kind": "branch", "retry": 1, "timeoutMs": 1 }]),
        ),
        change("edges", json!(null)),
        change(
            "edges",
            json!([2, { "id": "e", "from": "a", "to": "a", "label": 1 }, { "id": "e", "from": "q" }]),
        ),
        change(
            "edges",
            json!([
                { "id": "1", "from": "z", "to": "a" }, { "id": "2", "from": "z", "to": "b" },
                { "id": "3", "from": "a", "to": "c" }, { "id": "4", "from": "c", "to": "a" },
            ]),
        ),
    ]
}

#[tokio::test]
async fn specs_are_checked_saved_and_read_as_typescript_does() {
    let (mine, theirs) = (Side::new(), Side::new());
    let door = mine.front(environment()).await;

    let checks: Vec<Value> = bad()
        .into_iter()
        .map(|spec| json!({ "op": "validate", "spec": spec }))
        .collect();
    for (step, errors) in checks.iter().zip(theirs.typescript(&checks)) {
        let answer = post(&door, "/api/agent", &json!({ "spec": step["spec"] })).await;
        assert_eq!(answer["data"]["errors"], errors, "{step}");
        assert_eq!(answer["ok"], false);
    }
    assert!(files(&mine.ws).is_empty());

    // Saves with more revisions than are kept, and one that embeds a made-up key.
    let mut leaking = good("leak", 5);
    leaking["persona"] = json!(format!("use AKIA{}", "ABCDEFGHIJKLMNOP"));
    let mut saves: Vec<Value> = (1..=23).map(|at| good("one", at * 1000)).collect();
    saves.push(good("two-2", 500));
    saves.push(good("../up", 5));
    saves.push(leaking);
    let mut steps: Vec<Value> = saves
        .iter()
        .map(|spec| json!({ "op": "save", "spec": spec }))
        .collect();
    let kept = theirs.typescript(&steps);
    for (spec, ok) in saves.iter().zip(kept) {
        let answer = post(&door, "/api/agent", &json!({ "spec": spec })).await;
        assert_eq!(answer["ok"], ok, "{answer}");
    }
    assert_eq!(files(&mine.ws), files(&theirs.ws));

    steps = vec![
        json!({ "op": "list" }),
        json!({ "op": "load", "id": "one" }),
        json!({ "op": "load", "id": "none" }),
        json!({ "op": "load", "id": "../up" }),
        json!({ "op": "history", "id": "one" }),
        json!({ "op": "history", "id": ".." }),
    ];
    let read = theirs.typescript(&steps);
    assert_eq!(get(&door, "/api/agent").await["specs"], read[0]);
    assert_eq!(get(&door, "/api/agent?id=one").await["spec"], read[1]);
    assert_eq!(get(&door, "/api/agent?id=none").await["spec"], read[2]);
    assert_eq!(get(&door, "/api/agent?id=..%2Fup").await["spec"], read[3]);
    assert_eq!(
        get(&door, "/api/agent/history?id=one").await["revisions"],
        read[4]
    );
    assert_eq!(
        get(&door, "/api/agent/history?id=..").await["revisions"],
        read[5]
    );

    let restored = post(
        &door,
        "/api/agent/history/restore",
        &json!({ "id": "one", "ts": "5000" }),
    )
    .await;
    assert_eq!(restored["data"]["spec"]["name"], good("one", 1)["name"]);
    assert!(restored["data"]["spec"]["updated_at"].as_u64() > Some(23_000));
    for ts in [
        json!(1000),
        json!(null),
        json!(-1),
        json!("x"),
        json!(5000.5),
    ] {
        let answer = post(
            &door,
            "/api/agent/history/restore",
            &json!({ "id": "one", "ts": ts }),
        )
        .await;
        assert_eq!(answer["error"], "unknown or corrupted revision", "{ts}");
    }

    let trust = |id: &str| json!({ "id": id });
    assert_eq!(
        post(&door, "/api/agent/trust", &trust("none")).await["error"],
        "unknown agent id"
    );
    assert_eq!(
        post(&door, "/api/agent/trust", &trust("one")).await["data"]["trustLabel"],
        "trusted"
    );
    // A label that cannot be read blocks, and no approval lifts it.
    let sidecar = mine.ws.join(".omp/agents/one.trust.json");
    std::fs::write(&sidecar, "{").expect("written");
    let listed = get(&door, "/api/agent").await;
    assert_eq!(listed["specs"][0]["trust_label"], "quarantined");
    assert_eq!(
        post(&door, "/api/agent/trust", &trust("one")).await["ok"],
        false
    );

    assert_eq!(
        post(&door, "/api/agent/delete", &trust("../one")).await["data"]["deleted"],
        false
    );
    assert_eq!(
        post(&door, "/api/agent/delete", &trust("one")).await["data"]["deleted"],
        true
    );
    assert!(!mine.ws.join(".omp/agents/one.json").exists());
    assert!(mine.ws.join(".omp/agents/history/one").is_dir());
    assert_eq!(restored_label(&door, "one", "5000").await, "quarantined");
}

/// The label of the deleted agent `id` once its revision `ts` is brought back from the history.
async fn restored_label(door: &Door, id: &str, ts: &str) -> Value {
    let back = json!({ "id": id, "ts": ts });
    let answer = post(door, "/api/agent/history/restore", &back).await;
    assert_eq!(answer["ok"], true, "{answer}");
    get(door, "/api/agent").await["specs"]
        .as_array()
        .and_then(|specs| specs.iter().find(|s| s["spec_id"] == id))
        .expect("listed")["trust_label"]
        .clone()
}

/// The portable file of `spec`, as the share route writes it.
async fn shared(door: &Door, spec: &Value) -> Value {
    post(door, "/api/agent/share", &json!({ "spec": spec })).await["data"].clone()
}

#[tokio::test]
async fn every_string_of_an_imported_agent_is_scanned() {
    let mine = Side::new();
    let door = mine.front(environment()).await;
    let hidden = "no\u{202e}\u{200b}yes";
    for (at, field) in [
        "/edges/0/label",
        "/nodes/3/subagentSpecId",
        "/egress/0",
        "/kept/big",
    ]
    .into_iter()
    .enumerate()
    {
        let mut spec = good(&format!("hidden-{at}"), 1);
        *spec.pointer_mut(field).expect("a field") = json!(hidden);
        let file = shared(&door, &spec).await;
        let answer = post(&door, "/api/agent/import", &json!({ "raw": file["json"] })).await;
        assert_eq!(
            answer["data"]["trustLabel"], "quarantined",
            "{field}: {answer}"
        );
    }
}

#[tokio::test]
async fn an_import_keeps_the_users_version_of_an_equal_updated_at() {
    let mine = Side::new();
    let door = mine.front(environment()).await;
    let own = good("one", 5000);
    post(&door, "/api/agent", &json!({ "spec": own })).await;
    let mut theirs = own.clone();
    theirs["name"] = "Theirs".into();
    let file = shared(&door, &theirs).await;
    let raw = json!({ "raw": file["json"] });
    for _ in 0..2 {
        let answer = post(&door, "/api/agent/import", &raw).await;
        assert_eq!(answer["ok"], true, "{answer}");
    }
    let history = get(&door, "/api/agent/history?id=one").await;
    let revisions = history["revisions"].as_array().expect("a list");
    assert_eq!(revisions.len(), 2, "{history}");
    let kept = revisions
        .iter()
        .find(|r| r["name"] == own["name"])
        .expect("the user's version");
    let back = json!({ "id": "one", "ts": kept["updated_at"] });
    let answer = post(&door, "/api/agent/history/restore", &back).await;
    assert_eq!(answer["data"]["spec"]["name"], own["name"], "{answer}");
}

#[tokio::test]
async fn a_failed_import_leaves_the_users_agent_and_its_label() {
    let mine = Side::new();
    let door = mine.front(environment()).await;
    let agents = mine.ws.join(".omp/agents");
    let label = json!({ "trustLabel": "trusted", "reason": "approved" }).to_string();
    let import = async |id: &str| {
        let mut theirs = good(id, 1);
        theirs["name"] = "Theirs".into();
        let file = shared(&door, &theirs).await;
        post(&door, "/api/agent/import", &json!({ "raw": file["json"] })).await
    };

    // The history cannot be written: a file stands where its folder goes.
    std::fs::create_dir_all(&agents).expect("made");
    std::fs::write(agents.join("history"), "in the way").expect("written");
    let own = good("one", 1).to_string();
    std::fs::write(agents.join("one.json"), &own).expect("written");
    let answer = import("one").await;
    assert_eq!(answer["ok"], false, "{answer}");
    let now = std::fs::read_to_string(agents.join("one.json")).expect("kept");
    assert_eq!(now, own);
    assert!(!agents.join("one.trust.json").exists());

    // The spec cannot be written: a folder stands in its place.
    std::fs::create_dir_all(agents.join("two.json/in the way")).expect("made");
    std::fs::write(agents.join("two.trust.json"), &label).expect("written");
    let answer = import("two").await;
    assert_eq!(answer["ok"], false, "{answer}");
    let now = std::fs::read_to_string(agents.join("two.trust.json")).expect("kept");
    assert_eq!(now, label);
}

#[tokio::test]
async fn a_save_keeps_a_hand_edit_as_typescript_does() {
    let (mine, theirs) = (Side::new(), Side::new());
    let door = mine.front(environment()).await;
    let own = good("one", 5000);
    let changed = |name: &str, at: u64| {
        let mut spec = good("one", at);
        spec["name"] = name.into();
        spec
    };
    let edit = |side: &Side| {
        let file = side.ws.join(".omp/agents/one.json");
        std::fs::write(file, changed("By hand", 5000).to_string()).expect("written");
    };
    let names = |revisions: &Value| {
        let mut names: Vec<String> = revisions
            .as_array()
            .expect("a list")
            .iter()
            .map(|r| r["name"].as_str().expect("a name").to_owned())
            .collect();
        names.sort();
        names
    };

    post(&door, "/api/agent", &json!({ "spec": own })).await;
    edit(&mine);
    post(
        &door,
        "/api/agent",
        &json!({ "spec": changed("Next", 5000) }),
    )
    .await;
    let history = get(&door, "/api/agent/history?id=one").await;
    theirs.typescript(&[json!({ "op": "save", "spec": own })]);
    edit(&theirs);
    let out = theirs.typescript(&[
        json!({ "op": "save", "spec": changed("Next", 5000) }),
        json!({ "op": "history", "id": "one" }),
    ]);
    assert_eq!(names(&history["revisions"]), ["By hand", "Next"]);
    assert_eq!(names(&out[1]), names(&history["revisions"]));

    // A restore replaces the file too.
    edit(&mine);
    let back = json!({ "id": "one", "ts": 5000 });
    post(&door, "/api/agent/history/restore", &back).await;
    let history = get(&door, "/api/agent/history?id=one").await;
    assert_eq!(names(&history["revisions"]), ["By hand", "Next", "Next"]);
}

#[tokio::test]
async fn a_second_agent_of_the_same_name_gets_its_own_share_files() {
    let mine = Side::new();
    let door = mine.front(environment()).await;
    let (first, second) = (good("first", 1), good("second", 1));
    for route in ["/api/agent/share", "/api/agent/n8n-export"] {
        let write =
            async |spec: &Value| post(&door, route, &json!({ "spec": spec })).await["data"].clone();
        let (a, b) = (write(&first).await, write(&second).await);
        let again = write(&first).await;
        assert_ne!(a["path"], b["path"], "{route}");
        assert_eq!(a["path"], again["path"], "{route}");
        let kept = std::fs::read_to_string(a["path"].as_str().expect("a path")).expect("kept");
        assert!(
            kept.contains("first") && !kept.contains("second"),
            "{route}"
        );
    }
}

#[tokio::test]
async fn bundles_shares_and_workflows_are_the_bytes_typescript_writes() {
    let (mine, theirs) = (Side::new(), Side::new());
    let door = mine.front(environment()).await;
    let spec = good("one", 9);

    let mut steps = Vec::new();
    for target in ["electron", "web", "cloud"] {
        let answer = post(
            &door,
            "/api/agent/export",
            &json!({ "spec": spec, "target": target }),
        )
        .await;
        assert_eq!(answer["data"]["files"], 5, "{answer}");
        steps.push(json!({ "op": "bundle", "spec": spec, "target": target }));
        let digest = theirs.typescript(&steps[steps.len() - 1..]);
        assert_eq!(answer["data"]["digest"], digest[0], "{target}");
    }
    assert_eq!(files(&mine.ws), files(&theirs.ws));
    let mut outside = spec.clone();
    outside["spec_id"] = json!("../../out");
    let answer = post(&door, "/api/agent/export", &json!({ "spec": outside })).await;
    assert_eq!(
        answer,
        json!({ "ok": false, "error": "could not export the agent bundle" })
    );

    let shared = post(&door, "/api/agent/share", &json!({ "spec": spec })).await["data"].clone();
    let file: Value = serde_json::from_str(shared["json"].as_str().expect("text")).expect("JSON");
    let flow = post(&door, "/api/agent/n8n-export", &json!({ "spec": spec })).await["data"].clone();
    let text = flow["json"].as_str().expect("text");
    let stamp = text.split_once("\\\"exported_at\\\": ").expect("a stamp").1;
    let stamp: u64 = stamp
        .split(',')
        .next()
        .expect("a number")
        .parse()
        .expect("a number");
    let read = theirs.typescript(&[
        json!({ "op": "share", "spec": spec, "at": file["exported_at"] }),
        json!({ "op": "n8n", "spec": spec, "at": stamp }),
    ]);
    assert_eq!(shared["json"], read[0]["json"]);
    assert_eq!(shared["setup"], read[0]["setup"]);
    assert_eq!(flow["json"], read[1]);

    // The portable file comes back as the spec, never trusted.
    let back = post(
        &door,
        "/api/agent/import",
        &json!({ "raw": shared["json"] }),
    )
    .await["data"]
        .clone();
    assert_eq!(back["spec"], file["spec"], "{back}");
    assert_eq!(
        (&back["trustLabel"], &back["canRun"]),
        (&json!("untrusted"), &json!(false))
    );
    let again = post(&door, "/api/agent/import", &json!({ "raw": text })).await["data"].clone();
    assert_eq!(again["spec"], file["spec"], "{again}");
    let mut changed = file.clone();
    changed["spec"]["name"] = json!("other");
    let answer = post(
        &door,
        "/api/agent/import",
        &json!({ "raw": changed.to_string() }),
    )
    .await;
    assert_eq!(
        answer["error"],
        "portable agent digest mismatch \u{2014} the spec was modified after export"
    );
}

#[tokio::test]
async fn a_workflow_from_n8n_is_translated_as_typescript_does() {
    let (mine, theirs) = (Side::new(), Side::new());
    let door = mine.front(environment()).await;
    let node = |name: &str, kind: &str, parameters: Value| json!({ "name": name, "type": kind, "parameters": parameters });
    let mut fetch = node(
        "Fetch",
        "n8n-nodes-base.httpRequest",
        json!({ "url": "https://api.example.com:8443/x" }),
    );
    fetch["credentials"] =
        json!({ "httpBasicAuth": { "name": "my desk (prod)!" }, "oAuth2Api": { "name": "__" } });
    let workflow = json!({
        "name": "Flow",
        "nodes": [
            node("When", "n8n-nodes-base.manualTrigger", json!({})),
            fetch,
            node("Fetch2", "n8n-nodes-base.httpRequest", json!({ "url": "={{ $json.url }}" })),
            node("If", "n8n-nodes-base.if", json!({})),
            node("Lone", "n8n-nodes-base.switch", json!({})),
            node("Code", "n8n-nodes-base.code", json!({ "jsCode": format!("\u{1f600}{}", "é".repeat(600)), "n": 1.0 })),
            node("  ", "n8n-nodes-base.set", json!({})),
            node("Wait", "n8n-nodes-base.wait", json!({})),
            node("Sub", "n8n-nodes-base.executeWorkflow", json!({})),
            node("Note", "n8n-nodes-base.stickyNote", json!({ "content": "hi" })),
            { "name": "broken" },
        ],
        "connections": {
            "Fetch": { "main": [[{ "node": "Fetch2" }]] },
            "If": { "main": [[{ "node": "Code" }], [{ "node": "Wait" }], [{ "node": "Fetch" }]] },
            "Lone": { "main": [[{ "node": "Sub" }]] },
        },
    });
    let answer = post(
        &door,
        "/api/agent/import",
        &json!({ "raw": workflow.to_string() }),
    )
    .await["data"]
        .clone();
    let spec = &answer["spec"];
    let mut read = theirs.typescript(&[json!({
        "op": "import", "workflow": workflow, "at": spec["created_at"],
    })]);
    // Each side draws its own id.
    read[0]["spec"]["spec_id"] = spec["spec_id"].clone();
    assert_eq!(*spec, read[0]["spec"], "{answer}");
    assert_eq!(answer["notes"], read[0]["notes"]);
    let label = std::fs::read_to_string(mine.ws.join(".omp/agents").join(format!(
        "{}.trust.json",
        spec["spec_id"].as_str().expect("text")
    )))
    .expect("a label");
    assert!(
        label.contains(answer["trustLabel"].as_str().expect("text")),
        "{label}"
    );

    let nothing = post(&door, "/api/agent/import", &json!({ "raw": "{}" })).await;
    assert!(
        nothing["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("format must be lucid-agent; ")),
        "{nothing}"
    );
    let broken = post(&door, "/api/agent/import", &json!({ "raw": "no" })).await;
    assert_eq!(broken["error"], "not valid JSON");
}

#[tokio::test]
async fn traces_and_templates_are_listed() {
    let (mine, theirs) = (Side::new(), Side::new());
    for side in [&mine, &theirs] {
        let folder = side.ws.join(".omp/agent-runs/traces");
        std::fs::create_dir_all(&folder).expect("made");
        for (id, spec, at) in [("r1", "one", 5), ("r2", "two", 9), ("r3", "one", 7)] {
            let trace = json!({ "run_id": id, "spec_id": spec, "name": "n", "status": "done", "started_at": at, "finished_at": at + 1, "steps": [1, 2], "more": { "kept": 1.5 } });
            std::fs::write(folder.join(format!("{id}.json")), trace.to_string()).expect("written");
        }
        std::fs::write(folder.join("bad.json"), "{\"run_id\":1}").expect("written");
    }
    let door = mine.front(environment()).await;
    let read = theirs.typescript(&[
        json!({ "op": "traces" }),
        json!({ "op": "traces", "spec": "one" }),
        json!({ "op": "trace", "id": "r2" }),
        json!({ "op": "trace", "id": "bad" }),
        json!({ "op": "trace", "id": "../r2" }),
    ]);
    assert_eq!(get(&door, "/api/agent/traces").await["traces"], read[0]);
    assert_eq!(
        get(&door, "/api/agent/traces?spec=one").await["traces"],
        read[1]
    );
    assert_eq!(get(&door, "/api/agent/trace?id=r2").await["trace"], read[2]);
    assert_eq!(
        get(&door, "/api/agent/trace?id=bad").await["trace"],
        read[3]
    );
    assert_eq!(
        get(&door, "/api/agent/trace?id=..%2Fr2").await["trace"],
        read[4]
    );

    let templates = get(&door, "/api/agent/templates").await["templates"].clone();
    let file = templates[0]["file"].clone();
    assert_eq!(templates.as_array().map(Vec::len), Some(2), "{templates}");
    let used =
        post(&door, "/api/agent/template-use", &json!({ "file": file })).await["data"].clone();
    assert_eq!(used["trustLabel"], "untrusted", "{used}");
    assert!(
        used["spec"]["spec_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("agent_"))
    );
    assert_eq!(
        used["notes"][0],
        format!("created from template {}", file.as_str().expect("text"))
    );
    let unknown = post(&door, "/api/agent/template-use", &json!({ "file": "../x" })).await;
    assert_eq!(unknown["error"], "unknown template");
}

#[tokio::test]
async fn an_import_without_a_scanner_is_quarantined() {
    let side = Side::new();
    let mut env = environment();
    env.insert(
        "SCANNER_PYTHON".to_owned(),
        side.home.0.join("no-python").to_string_lossy().into_owned(),
    );
    let door = side.front(env).await;
    let templates = get(&door, "/api/agent/templates").await;
    let used = post(
        &door,
        "/api/agent/template-use",
        &json!({ "file": templates["templates"][0]["file"] }),
    )
    .await;
    assert_eq!(used["data"]["trustLabel"], "quarantined", "{used}");
    let id = &used["data"]["spec"]["spec_id"];
    let approval = post(&door, "/api/agent/trust", &json!({ "id": id })).await;
    assert_eq!(approval["ok"], false, "{approval}");
}

#[tokio::test]
async fn the_routes_need_the_ui_token() {
    let side = Side::new();
    let door = side.front(environment()).await;
    for path in [
        "/api/agent",
        "/api/agent/delete",
        "/api/agent/export",
        "/api/agent/share",
        "/api/agent/import",
        "/api/agent/history",
        "/api/agent/history/restore",
        "/api/agent/templates",
        "/api/agent/template-use",
        "/api/agent/n8n-export",
        "/api/agent/trust",
        "/api/agent/traces",
        "/api/agent/trace",
    ] {
        for token in ["no", ""] {
            let (status, body) = ask(&door, "POST", path, token, "{}").await;
            assert_eq!((status, &body[..]), (403, &b"forbidden"[..]), "{path}");
        }
    }
    assert!(files(&side.ws).is_empty());
}

/// Each of them finds the name taken by another agent, so none writes over another's file.
#[tokio::test]
async fn shares_of_two_agents_with_one_name_keep_both() {
    let side = Side::new();
    let door = side.front(environment()).await;
    let share = |id: &str| {
        let mut spec = good(id, 1);
        spec["name"] = "Report".into();
        spec
    };
    for round in 0..8 {
        let (a, b) = (share(&format!("a{round}")), share(&format!("b{round}")));
        let (a, b) = tokio::join!(shared(&door, &a), shared(&door, &b));
        let name = |answer: &Value| answer["fileName"].as_str().expect("a name").to_owned();
        assert_ne!(name(&a), name(&b), "round {round}");
        std::fs::remove_dir_all(side.ws.join(".omp/agent-shares")).expect("removed");
    }
}
