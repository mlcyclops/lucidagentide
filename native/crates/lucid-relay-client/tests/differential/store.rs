//! Differential check for `store`: runs the Rust port on every fixture input.
//!
//! Random ids, tokens, hashes and timestamps from `pair` are compared by shape; everything else (validation
//! messages, loaded pairings, lane bookkeeping, CRL advance, verify against a Bun-made argon2id hash, the
//! rewritten file) is compared exactly. Two TS behaviors the typed Rust model cannot carry are normalized out
//! of the TS side before comparing: unknown extra pairing fields (TS keeps and re-saves them) and an explicit
//! `"readOnly": false` (TS keeps it; the Rust `bool` writes the field only when true).
use lucid_relay_client::store::{self, Crl, PairOptions, Pairing, PairingStore, RemotePolicy};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "lrc-store-diff-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("create the temp dir");
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const KEYS: [&str; 10] = [
    "id",
    "name",
    "workspace",
    "hash",
    "createdAt",
    "lanes",
    "readOnly",
    "remote",
    "maxLanes",
    "spokeNode",
];

fn crl_json(c: &Crl) -> Value {
    let mut m = Map::new();
    m.insert("version".into(), json!(c.version));
    m.insert("serials".into(), json!(c.serials));
    if let Some(n) = c.next_update {
        m.insert("nextUpdate".into(), json!(n));
    }
    Value::Object(m)
}

fn pairing_json(p: &Pairing) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(p.id));
    m.insert("name".into(), json!(p.name));
    m.insert("workspace".into(), json!(p.workspace));
    m.insert("hash".into(), json!(p.hash));
    m.insert("createdAt".into(), json!(p.created_at));
    m.insert("lanes".into(), json!(p.lanes));
    if p.read_only {
        m.insert("readOnly".into(), json!(true));
    }
    if let Some(r) = &p.remote {
        let mut rm = Map::new();
        rm.insert("root".into(), json!(r.root));
        rm.insert("approvalHours".into(), json!(r.approval_hours));
        rm.insert("offTask".into(), json!(r.off_task));
        rm.insert("crl".into(), crl_json(&r.crl));
        if r.presence_required {
            rm.insert("presence".into(), json!("required"));
        }
        m.insert("remote".into(), Value::Object(rm));
    }
    if let Some(n) = p.max_lanes {
        m.insert("maxLanes".into(), json!(n));
    }
    if let Some(s) = &p.spoke_node {
        m.insert("spokeNode".into(), json!(s));
    }
    Value::Object(m)
}

fn opt_pairing_json(p: Option<&Pairing>) -> Value {
    p.map_or(Value::Null, pairing_json)
}

/// TS pairing JSON with the two untyped extras removed (see module doc).
fn normalize(v: &Value) -> Value {
    match v {
        Value::Object(m) if m.contains_key("lanes") => {
            let mut out: Map<String, Value> = m
                .iter()
                .filter(|(k, _)| KEYS.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if out.get("readOnly") == Some(&json!(false)) {
                out.remove("readOnly");
            }
            Value::Object(out)
        }
        Value::Object(m) => {
            Value::Object(m.iter().map(|(k, v)| (k.clone(), normalize(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
        other => other.clone(),
    }
}

fn mask(v: &Value) -> Value {
    let mut v = v.clone();
    v["id"] = json!("<id>");
    v["hash"] = json!("<hash>");
    v["createdAt"] = json!("<createdAt>");
    v
}

fn crl_from(v: &Value) -> Crl {
    Crl {
        extra: serde_json::Map::new(),
        version: v["version"].as_u64().expect("crl.version"),
        serials: v["serials"]
            .as_array()
            .expect("crl.serials is an array")
            .iter()
            .map(|s| s.as_str().expect("crl serial is a string").to_string())
            .collect(),
        next_update: v.get("nextUpdate").map(|n| n.as_u64().expect("nextUpdate")),
    }
}

fn remote_from(v: &Value) -> RemotePolicy {
    RemotePolicy {
        extra: serde_json::Map::new(),
        root: v["root"]
            .as_str()
            .expect("remote.root is a string")
            .to_string(),
        // Low 32 bits, as the former `as u32` truncation kept them.
        approval_hours: u32::try_from(
            v["approvalHours"]
                .as_u64()
                .expect("remote.approvalHours is a u64")
                & u64::from(u32::MAX),
        )
        .expect("masked to 32 bits"),
        off_task: v["offTask"].as_bool().expect("remote.offTask is a bool"),
        crl: crl_from(&v["crl"]),
        presence_required: v.get("presence") == Some(&json!("required")),
    }
}

fn read_json(path: &Path) -> Value {
    match std::fs::read_to_string(path) {
        Ok(t) => serde_json::from_str(&t).expect("store file is JSON"),
        Err(_) => Value::Null,
    }
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_iso_ms(s: &str) -> bool {
    let b = s.as_bytes();
    let shape = "dddd-dd-ddTdd:dd:dd.dddZ".as_bytes();
    b.len() == shape.len()
        && b.iter().zip(shape).all(|(c, p)| {
            if *p == b'd' {
                c.is_ascii_digit()
            } else {
                c == p
            }
        })
}

/// The TS rejected the pair call: the Rust error, file state and policy verdict must match.
fn check_pair_error(i: usize, err: &str, want: &Value, path: &Path, remote: Option<&RemotePolicy>) {
    assert_eq!(json!(err), want["error"], "pair case {i}: error");
    match &want["file"] {
        Value::Null => assert!(!path.exists(), "pair case {i}: no file written on error"),
        Value::String(s) => assert_eq!(
            &std::fs::read_to_string(path).expect("read the store file"),
            s,
            "pair case {i}: file untouched"
        ),
        other => panic!("pair case {i}: bad fixture {other}"),
    }
    if let Some(r) = remote
        && err == "invalid remote policy"
    {
        assert!(
            !store::is_remote_policy(r),
            "pair case {i}: is_remote_policy"
        );
    }
}

fn run_pair(i: usize, inp: &Value, want: &Value) {
    let dir = TempDir::new();
    let path = dir.0.join("sub").join("pairings.json");
    if let Some(existing) = inp["existing"].as_str() {
        std::fs::create_dir_all(dir.0.join("sub")).expect("create the store dir");
        std::fs::write(&path, existing).expect("write the existing store file");
    }
    let remote = (!inp["remote"].is_null()).then(|| remote_from(&inp["remote"]));
    let mut st = PairingStore::open(&path);
    let opts = PairOptions {
        remote: remote.clone(),
        max_lanes: inp
            .get("maxLanes")
            .map(|n| n.as_i64().expect("maxLanes is an integer")),
        spoke_node: inp
            .get("spokeNode")
            .map(|s| s.as_str().expect("spokeNode is a string").to_string()),
        read_only: inp
            .get("readOnly")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let got = st.pair(
        inp["name"].as_str().expect("name is a string"),
        inp["workspace"].as_str().expect("workspace is a string"),
        opts,
    );
    if want["ok"] == json!(false) {
        let err = match got {
            Err(e) => e,
            Ok(p) => panic!(
                "pair case {i}: expected {}, got {}",
                want["error"],
                pairing_json(&p.pairing)
            ),
        };
        check_pair_error(i, &err, want, &path, remote.as_ref());
        return;
    }
    let paired = got.unwrap_or_else(|e| panic!("pair case {i}: unexpected error {e}"));
    let p = &paired.pairing;
    assert_eq!(
        mask(&pairing_json(p)),
        normalize(&want["pairing"]),
        "pair case {i}: pairing"
    );
    assert!(is_hex(&p.id, 16), "pair case {i}: id {}", p.id);
    let prefix = format!("lucidctl_{}_", p.id);
    let secret = paired
        .token
        .strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("pair case {i}: token prefix"));
    assert!(
        secret.len() == 43
            && secret
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "pair case {i}: token secret"
    );
    assert!(
        p.hash.starts_with("$argon2id$"),
        "pair case {i}: hash {}",
        p.hash
    );
    assert!(
        is_iso_ms(&p.created_at),
        "pair case {i}: createdAt {}",
        p.created_at
    );
    for k in ["tokenOk", "idOk", "hashOk", "createdAtOk"] {
        assert_eq!(want[k], json!(true), "pair case {i}: TS {k}");
    }
    let mut file = read_json(&path);
    for x in file["pairings"]
        .as_array_mut()
        .expect("store file has a pairings array")
    {
        if x["id"] == json!(p.id) {
            *x = mask(x);
        }
    }
    assert_eq!(file, normalize(&want["file"]), "pair case {i}: file");
    if let Some(r) = &remote {
        assert!(
            store::is_remote_policy(r),
            "pair case {i}: is_remote_policy"
        );
    }
    if inp["verify"] == json!(true) {
        let v = st
            .verify(Some(&paired.token))
            .map_or(Value::Null, |x| json!(x.name));
        assert_eq!(v, want["verified"], "pair case {i}: verify");
    }
}

fn run_load(i: usize, inp: &Value, want: &Value) {
    let dir = TempDir::new();
    let path = dir.0.join("pairings.json");
    match inp {
        Value::Null => {}
        Value::String(s) => std::fs::write(&path, s).expect("write the store file"),
        Value::Object(_) => std::fs::create_dir(&path).expect("create a directory in its place"),
        other => panic!("load case {i}: bad input {other}"),
    }
    let st = PairingStore::open(&path);
    match want["broken"].as_str() {
        None => assert_eq!(st.broken(), None, "load case {i}"),
        Some(b) if b.starts_with("pairing store unreadable: ") => {
            let got = st
                .broken()
                .unwrap_or_else(|| panic!("load case {i}: expected unreadable"));
            assert!(
                got.starts_with("pairing store unreadable: "),
                "load case {i}: {got}"
            );
        }
        Some(b) => assert_eq!(st.broken(), Some(b), "load case {i}"),
    }
    for (id, p) in want["byId"].as_object().expect("byId is an object") {
        assert_eq!(
            opt_pairing_json(st.by_id(id)),
            normalize(p),
            "load case {i}: by_id({id})"
        );
    }
}

fn run_ops(i: usize, inp: &Value, want: &Value) {
    let dir = TempDir::new();
    let path = dir.0.join("pairings.json");
    let content = inp["content"].as_str().expect("content is a string");
    std::fs::write(&path, content).expect("write the store file");
    let mut st = PairingStore::open(&path);
    let s = |v: &Value| v.as_str().expect("op argument is a string").to_string();
    for (k, op) in inp["ops"]
        .as_array()
        .expect("ops is an array")
        .iter()
        .enumerate()
    {
        let a = op.as_array().expect("an op is an array");
        let got = match a[0].as_str().expect("op name is a string") {
            "addLane" => {
                st.add_lane(&s(&a[1]), &s(&a[2])).expect("addLane saves");
                Value::Null
            }
            "removeLane" => {
                st.remove_lane(&s(&a[1]), &s(&a[2]))
                    .expect("removeLane saves");
                Value::Null
            }
            "retainLanes" => {
                let keep: HashSet<String> = a[1]
                    .as_array()
                    .expect("retainLanes takes an array")
                    .iter()
                    .map(s)
                    .collect();
                st.retain_lanes(&keep).expect("retainLanes saves");
                Value::Null
            }
            "unpair" => opt_pairing_json(st.unpair(&s(&a[1])).expect("unpair saves").as_ref()),
            "byId" => opt_pairing_json(st.by_id(&s(&a[1]))),
            "pairingForLane" => opt_pairing_json(st.pairing_for_lane(&s(&a[1]))),
            "advanceCrl" => {
                st.advance_crl(&s(&a[1]), &crl_from(&a[2]))
                    .expect("advanceCrl saves");
                Value::Null
            }
            "verify" => st
                .verify(a[1].as_str())
                .map_or(Value::Null, |p| json!(p.id)),
            other => panic!("ops case {i}: unknown op {other}"),
        };
        assert_eq!(
            got,
            normalize(&want["results"][k]),
            "ops case {i}: op {k} {op}"
        );
    }
    let text = std::fs::read_to_string(&path).expect("read the store file");
    if want["rewritten"] == json!(true) {
        let file: Value = serde_json::from_str(&text).expect("store file is JSON");
        assert_eq!(file, normalize(&want["file"]), "ops case {i}: file");
    } else {
        assert_eq!(text, content, "ops case {i}: file must be untouched");
    }
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fn");
        let inp = &c["input"];
        let want = &c["output"];
        match f {
            "isSpokeNode" => assert_eq!(
                json!(store::is_spoke_node(
                    inp.as_str().expect("input is a string")
                )),
                *want,
                "{f} case {i}"
            ),
            "isPairingName" => assert_eq!(
                json!(store::is_pairing_name(
                    inp.as_str().expect("input is a string")
                )),
                *want,
                "{f} case {i}"
            ),
            "isLaneCount" => assert_eq!(
                json!(store::is_lane_count(
                    inp.as_i64().expect("input is an integer")
                )),
                *want,
                "{f} case {i}"
            ),
            "pair" => run_pair(i, inp, want),
            "load" => run_load(i, inp, want),
            "ops" => run_ops(i, inp, want),
            other => panic!("store case {i}: unknown fn {other}"),
        }
    }
}
