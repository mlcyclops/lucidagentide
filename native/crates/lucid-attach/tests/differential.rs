// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential tests: the Rust port against fixtures the TS originals produced (diff/gen.ts).
//! Regenerate with `bun native/crates/lucid-attach/diff/gen.ts` from the repo root.

use lucid_attach::attach_kinds::{
    ATTACH_LIMITS, attach_ext, attach_kind_of, attach_refusal, ext_table, format_bytes,
    refused_table,
};
use lucid_attach::fs_browse::{FsDeps, FsListing, Platform, list_dir};
use lucid_attach::preview_activity::{
    PreviewActivityKind, is_preview_activity, preview_activity_label, preview_activity_label_for,
};
use lucid_attach::preview_inspect_relay::{InspectCommand, InspectRelay};
use lucid_attach::viz_artifact_gate::{
    ARTIFACT_GONE_DOC, ArtifactScanVerdict, VIZ_ARTIFACT_CSP, VIZ_ARTIFACT_KEEP,
    VIZ_ARTIFACT_MAX_CHARS, VIZ_ARTIFACT_SANDBOX, VIZ_ARTIFACT_TTL_MS, VizArtifactGate,
    VizArtifactStore, artifact_frame_doc, artifact_frame_headers, artifact_shape_problem,
    gate_viz_artifact,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::Receiver;

fn load(src: &str) -> Value {
    serde_json::from_str(src).expect("fixture json")
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().expect("array")
}

fn st(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

// ---------- attach_kinds ----------

#[test]
fn diff_attach_kinds_tables_and_limits() {
    let f = load(include_str!("fixtures/attach_kinds.json"));
    let rows: Vec<Value> = ext_table()
        .iter()
        .map(|(e, k, l, x)| json!([e, k.as_str(), l, x.as_str()]))
        .collect();
    assert_eq!(Value::Array(rows), f["ext_table"]);
    let refused: Vec<Value> = refused_table().iter().map(|(e, r)| json!([e, r])).collect();
    assert_eq!(Value::Array(refused), f["refused_table"]);
    let l = &f["limits"];
    assert_eq!(l["files"], ATTACH_LIMITS.files);
    assert_eq!(l["bytes"], ATTACH_LIMITS.bytes);
    assert_eq!(l["promptCharsPerFile"], ATTACH_LIMITS.prompt_chars_per_file);
    assert_eq!(l["promptCharsTotal"], ATTACH_LIMITS.prompt_chars_total);
    assert_eq!(l["extractChars"], ATTACH_LIMITS.extract_chars);
    assert_eq!(l["retentionDays"], ATTACH_LIMITS.retention_days);
    assert_eq!(l["folderFiles"], ATTACH_LIMITS.folder_files);
}

#[test]
fn diff_attach_kinds_names() {
    let f = load(include_str!("fixtures/attach_kinds.json"));
    assert!(arr(&f["names"]).len() >= 10);
    for c in arr(&f["names"]) {
        let name = st(&c["name"]);
        assert_eq!(attach_ext(name), st(&c["ext"]), "ext {name:?}");
        let i = attach_kind_of(name);
        assert_eq!(
            json!({"kind": i.kind.as_str(), "label": i.label, "extract": i.extract.as_str()}),
            c["info"],
            "kind {name:?}"
        );
        assert_eq!(
            attach_refusal(name),
            c["refusal"].as_str(),
            "refusal {name:?}"
        );
    }
}

#[test]
fn diff_attach_kinds_format_bytes() {
    let f = load(include_str!("fixtures/attach_kinds.json"));
    assert!(arr(&f["bytes"]).len() >= 10);
    for c in arr(&f["bytes"]) {
        let n = match &c["n"] {
            Value::String(s) => match s.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                other => panic!("unknown number token {other}"),
            },
            v => v.as_f64().expect("number"),
        };
        assert_eq!(format_bytes(n), st(&c["out"]), "{n}");
    }
}

// ---------- fs_browse ----------

fn listing_json(d: &FsListing) -> Value {
    let dirs: Vec<Value> = d
        .dirs
        .iter()
        .map(|e| json!({"name": e.name, "path": e.path, "isGit": e.is_git}))
        .collect();
    json!({"path": d.path, "parent": d.parent, "home": d.home, "isGit": d.is_git, "dirs": dirs})
}

#[test]
fn diff_fs_browse_cases() {
    let f = load(include_str!("fixtures/fs_browse.json"));
    assert_eq!(st(&f["computer"]), lucid_attach::fs_browse::COMPUTER);
    let cases = arr(&f["cases"]);
    assert!(cases.len() >= 10);
    for c in cases {
        let name = st(&c["name"]);
        let fs = &c["fs"];
        let exists_set: HashSet<&str> = arr(&fs["dirs"])
            .iter()
            .chain(arr(&fs["files"]))
            .map(st)
            .collect();
        let dir_set: HashSet<&str> = arr(&fs["dirs"]).iter().map(st).collect();
        let children: HashMap<&str, Vec<String>> = fs["children"]
            .as_object()
            .expect("children")
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str(),
                    arr(v).iter().map(|s| st(s).to_string()).collect(),
                )
            })
            .collect();
        let drives: Vec<String> = arr(&fs["drives"])
            .iter()
            .map(|s| st(s).to_string())
            .collect();
        let exists = |p: &str| exists_set.contains(p);
        let is_dir = |p: &str| dir_set.contains(p);
        let readdir = |p: &str| children.get(p).cloned().unwrap_or_default();
        let drives_fn = || drives.clone();
        let deps = FsDeps {
            platform: Some(if st(&c["platform"]) == "win32" {
                Platform::Win32
            } else {
                Platform::Posix
            }),
            home: opt(&c["home"]),
            exists: Some(&exists),
            is_dir: Some(&is_dir),
            readdir: Some(&readdir),
            drives: Some(&drives_fn),
            allowed_roots: c
                .get("allowedRoots")
                .map(|r| arr(r).iter().map(|s| st(s).to_string()).collect()),
        };
        let got = list_dir(c["want"].as_str(), &deps);
        assert_eq!(listing_json(&got), c["out"], "{name}");
    }
}

// ---------- preview_activity ----------

#[test]
fn diff_preview_activity_labels() {
    let f = load(include_str!("fixtures/preview_activity.json"));
    let kinds = [
        ("open", PreviewActivityKind::Open),
        ("screenshot", PreviewActivityKind::Screenshot),
        ("inspect", PreviewActivityKind::Inspect),
        ("act", PreviewActivityKind::Act),
    ];
    assert_eq!(arr(&f["kinds"]).len(), 4);
    for row in arr(&f["kinds"]) {
        let k = kinds
            .iter()
            .find(|(n, _)| *n == st(&row[0]))
            .expect("kind")
            .1;
        assert_eq!(preview_activity_label_for(k), st(&row[1]));
    }
    assert!(arr(&f["titles"]).len() >= 10);
    for c in arr(&f["titles"]) {
        let t = st(&c["t"]);
        assert_eq!(preview_activity_label(t), c["label"].as_str(), "{t:?}");
        assert_eq!(
            is_preview_activity(t),
            c["is"].as_bool().expect("bool"),
            "{t:?}"
        );
    }
}

// ---------- preview_inspect_relay ----------

fn command(v: &Value) -> InspectCommand {
    InspectCommand {
        selector: opt(&v["selector"]),
        what: opt(&v["what"]),
        action: opt(&v["action"]),
        value: opt(&v["value"]),
    }
}

fn command_json(c: &InspectCommand) -> Value {
    let mut m = serde_json::Map::new();
    for (k, v) in [
        ("selector", &c.selector),
        ("what", &c.what),
        ("action", &c.action),
        ("value", &c.value),
    ] {
        if let Some(s) = v {
            m.insert(k.to_string(), json!(s));
        }
    }
    Value::Object(m)
}

#[test]
fn diff_preview_inspect_relay_scripts() {
    let f = load(include_str!("fixtures/preview_inspect_relay.json"));
    assert!(arr(&f["scripts"]).len() >= 10);
    for s in arr(&f["scripts"]) {
        let name = st(&s["name"]);
        let mut relay: InspectRelay<String> = InspectRelay::new();
        let mut waiters: Vec<(String, Receiver<String>)> = Vec::new();
        let mut out = Vec::new();
        for o in arr(&s["ops"]) {
            out.push(match st(&o["op"]) {
                "enqueue" => {
                    let (id, rx) = relay.enqueue(&command(&o["command"]));
                    waiters.push((id.clone(), rx));
                    json!({"id": id})
                }
                "next" => json!({"next": relay.next().map(|q| json!({"id": q.id, "command": command_json(&q.command)}))}),
                "resolve" => json!({"ok": relay.resolve(st(&o["id"]), st(&o["result"]).to_string())}),
                "abandon" => {
                    relay.abandon(st(&o["id"]), st(&o["result"]).to_string());
                    json!({})
                }
                "stats" => {
                    let t = relay.stats();
                    json!({"stats": {"queued": t.queued, "waiting": t.waiting}})
                }
                other => panic!("unknown op {other}"),
            });
        }
        assert_eq!(Value::Array(out), s["out"], "{name} out");
        let delivered: serde_json::Map<String, Value> = waiters
            .iter()
            .map(|(id, rx)| (id.clone(), rx.try_recv().map_or(Value::Null, Value::String)))
            .collect();
        assert_eq!(Value::Object(delivered), s["delivered"], "{name} delivered");
    }
}

/// Not in the fixtures (a lone surrogate is not valid JSON): the port cuts before a split pair.
#[test]
fn diff_preview_inspect_relay_truncation_never_splits_a_surrogate_pair() {
    let mut r: InspectRelay<String> = InspectRelay::new();
    let sel = format!("{}\u{1F600}tail", "x".repeat(399));
    let _rx = r.enqueue(&InspectCommand {
        selector: Some(sel),
        ..InspectCommand::default()
    });
    assert_eq!(
        r.next().expect("queued").command.selector,
        Some("x".repeat(399))
    );
}

// ---------- viz_artifact_gate ----------

fn expand(h: &Value) -> Option<String> {
    match h {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        o => Some(format!(
            "{}{}{}",
            st(&o["pre"]),
            st(&o["fill"])
                .repeat(usize::try_from(o["n"].as_u64().expect("n")).expect("n fits usize")),
            st(&o["post"])
        )),
    }
}

#[test]
fn diff_viz_artifact_gate_consts_and_headers() {
    let f = load(include_str!("fixtures/viz_artifact_gate.json"));
    let c = &f["consts"];
    assert_eq!(st(&c["csp"]), VIZ_ARTIFACT_CSP);
    assert_eq!(st(&c["sandbox"]), VIZ_ARTIFACT_SANDBOX);
    assert_eq!(c["max_chars"], VIZ_ARTIFACT_MAX_CHARS);
    assert_eq!(c["ttl_ms"], VIZ_ARTIFACT_TTL_MS);
    assert_eq!(c["keep"], VIZ_ARTIFACT_KEEP);
    assert_eq!(st(&c["gone_doc"]), ARTIFACT_GONE_DOC);
    let h: Vec<Value> = artifact_frame_headers()
        .iter()
        .map(|(k, v)| json!([k, v]))
        .collect();
    assert_eq!(Value::Array(h), f["headers"]);
}

#[test]
fn diff_viz_artifact_gate_gate_cases() {
    let f = load(include_str!("fixtures/viz_artifact_gate.json"));
    assert!(arr(&f["gate_cases"]).len() >= 10);
    for c in arr(&f["gate_cases"]) {
        let name = st(&c["name"]);
        let html = expand(&c["html"]);
        assert_eq!(
            artifact_shape_problem(html.as_deref()),
            c["shape"].as_str().map(String::from),
            "{name} shape"
        );
        let scanned = Cell::new(0u32);
        let scan = &c["scan"];
        let got = gate_viz_artifact(html.as_deref(), |_| {
            scanned.set(scanned.get() + 1);
            match scan {
                Value::String(s) if s == "pass" => Ok(Some(ArtifactScanVerdict {
                    block: false,
                    reason: String::new(),
                })),
                Value::String(s) if s == "none" => Ok(None),
                Value::String(s) if s == "throw" => Err(()),
                v => Ok(Some(ArtifactScanVerdict {
                    block: v["block"].as_bool().expect("block"),
                    reason: st(&v["reason"]).to_string(),
                })),
            }
        });
        let got_json = match got {
            VizArtifactGate::Ok => json!({"ok": true}),
            VizArtifactGate::Blocked { reason } => json!({"ok": false, "reason": reason}),
        };
        assert_eq!(got_json, c["out"], "{name} out");
        assert_eq!(
            scanned.get(),
            u32::try_from(c["scanned"].as_u64().expect("scanned")).expect("scanned fits u32"),
            "{name} scanned"
        );
    }
}

#[test]
fn diff_viz_artifact_gate_store_scripts() {
    let f = load(include_str!("fixtures/viz_artifact_gate.json"));
    assert!(arr(&f["store_scripts"]).len() >= 10);
    for s in arr(&f["store_scripts"]) {
        let name = st(&s["name"]);
        let now = Rc::new(Cell::new(0u64));
        let n = Rc::new(Cell::new(0u32));
        let (now2, n2) = (Rc::clone(&now), Rc::clone(&n));
        let mut store = VizArtifactStore::new(
            Box::new(move || now2.get()),
            Box::new(move || {
                n2.set(n2.get() + 1);
                format!("id-{}", n2.get())
            }),
        );
        let mut out = Vec::new();
        for o in arr(&s["ops"]) {
            out.push(match st(&o["op"]) {
                "time" => {
                    now.set(o["t"].as_u64().expect("t"));
                    json!({})
                }
                "put" => json!({"id": store.put(st(&o["html"]))}),
                "get" => json!({"html": store.get(st(&o["id"]))}),
                "drop" => json!({"dropped": store.drop_id(st(&o["id"]))}),
                other => panic!("unknown op {other}"),
            });
        }
        assert_eq!(Value::Array(out), s["out"], "{name}");
    }
}

#[test]
fn diff_viz_artifact_gate_frame_docs() {
    let f = load(include_str!("fixtures/viz_artifact_gate.json"));
    assert!(arr(&f["frames"]).len() >= 10);
    for c in arr(&f["frames"]) {
        assert_eq!(
            artifact_frame_doc(st(&c["html"])),
            st(&c["out"]),
            "{:?}",
            c["html"]
        );
    }
}

/// Known, documented difference (spec): JS `trim` strips U+FEFF, Rust `trim` does not, so a BOM-only file
/// is "no HTML file" in TS and "does not look like HTML" here. Excluded from the fixtures.
#[test]
fn diff_viz_artifact_gate_bom_only_differs_from_js_trim() {
    assert_eq!(
        artifact_shape_problem(Some("\u{feff}")).as_deref(),
        Some("the file does not look like an HTML document")
    );
}
