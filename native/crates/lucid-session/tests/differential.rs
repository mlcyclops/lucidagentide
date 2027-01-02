//! Differential check: every case in fixtures/differential.json was produced by the original TS
//! (regenerate with `bun native/crates/lucid-session/diff/gen.ts` from the repo root). The Rust port must
//! produce the same output. Not differentially checkable (see PORTING.md): `chat_gate` (threads),
//! `chat_stream` Response/AbortSignal, real-HOME paths, the wall-clock `at` stamps, Snowflake ids.
mod common;
use common::TempDir;
use lucid_session::*;
use serde_json::{Map, Value, json};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

fn fixture() -> Map<String, Value> {
    let raw = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    ))
    .expect("fixture (run bun native/crates/lucid-session/diff/gen.ts)");
    serde_json::from_str::<Value>(&raw)
        .expect("fixture is valid JSON")
        .as_object()
        .expect("fixture is a JSON object")
        .clone()
}

/// Structural equality where 1 and 1.0 are the same number and object key order is irrelevant.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

fn check(name: &str, mut run: impl FnMut(&Value) -> Value) {
    let fx = fixture();
    let cases = fx
        .get(name)
        .unwrap_or_else(|| panic!("no fixture {name}"))
        .as_array()
        .expect("fixture cases are an array");
    assert!(cases.len() >= 10, "{name}: only {} cases", cases.len());
    for (i, c) in cases.iter().enumerate() {
        let got = run(&c["in"]);
        assert!(
            same(&got, &c["out"]),
            "{name} case {i}\n in:  {}\n ts:  {}\n rust: {}",
            c["in"],
            c["out"],
            got
        );
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn os(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}
fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}
fn strip(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.remove("id");
        o.remove("ts");
    }
    v
}
fn put(o: &mut Map<String, Value>, k: &str, v: Option<String>) {
    if let Some(v) = v {
        o.insert(k.into(), Value::String(v));
    }
}

// ---------- ailoc ----------

fn sample_json(x: &ailoc_read::AiLocSample) -> Value {
    let mut o = Map::new();
    o.insert("id".into(), json!(x.id));
    o.insert("ts".into(), json!(x.ts));
    o.insert("model".into(), json!(x.model));
    o.insert("identity".into(), json!(x.identity));
    o.insert("identitySource".into(), json!(x.identity_source));
    o.insert("repo".into(), json!(x.repo));
    o.insert("filePath".into(), json!(x.file_path));
    o.insert("tool".into(), json!(x.tool));
    o.insert("added".into(), json!(x.added));
    o.insert("removed".into(), json!(x.removed));
    put(&mut o, "sessionId", x.session_id.clone());
    Value::Object(o)
}
fn sample_from(v: &Value) -> ailoc_read::AiLocSample {
    ailoc_read::AiLocSample {
        id: s(&v["id"]).into(),
        ts: f(&v["ts"]),
        model: s(&v["model"]).into(),
        identity: s(&v["identity"]).into(),
        identity_source: s(&v["identitySource"]).into(),
        repo: s(&v["repo"]).into(),
        file_path: os(&v["filePath"]),
        tool: s(&v["tool"]).into(),
        added: f(&v["added"]),
        removed: f(&v["removed"]),
        session_id: os(&v["sessionId"]),
    }
}

#[test]
fn diff_read_ailoc_samples() {
    check("read_ailoc_samples", |i| {
        let d = TempDir::new("d");
        let p = d.path().join("l.jsonl");
        if let Some(t) = i["text"].as_str() {
            std::fs::write(&p, t).unwrap();
        }
        Value::Array(
            ailoc_read::read_ailoc_samples(Some(&p))
                .iter()
                .map(sample_json)
                .collect(),
        )
    });
}

#[test]
fn diff_aggregate_ailoc() {
    check("aggregate_ailoc", |i| {
        let samples: Vec<_> = i["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(sample_from)
            .collect();
        match ailoc_read::aggregate_ailoc(&samples, s(&i["now"])) {
            None => Value::Null,
            Some(g) => json!({
                "totals": {"added": g.totals.added, "removed": g.totals.removed, "edits": g.totals.edits, "models": g.totals.models, "repos": g.totals.repos},
                "byModel": g.by_model.iter().map(|m| json!({"model": m.model, "added": m.added, "removed": m.removed, "edits": m.edits})).collect::<Vec<_>>(),
                "rows": g.rows.iter().map(|r| json!({"model": r.model, "repo": r.repo, "identity": r.identity, "identitySource": r.identity_source, "edits": r.edits, "added": r.added, "removed": r.removed})).collect::<Vec<_>>(),
                "identities": g.identities,
                "generatedAt": g.generated_at,
            }),
        }
    });
}

#[test]
fn diff_is_internal_uri() {
    check("is_internal_uri", |i| {
        json!(ailoc_log::is_internal_uri(s(&i["uri"])))
    });
}

#[test]
fn diff_record_ailoc() {
    check("record_ailoc", |i| {
        let c = &i["capture"];
        let cap = ailoc_log::AiLocCapture {
            model: s(&c["model"]).into(),
            identity: s(&c["identity"]).into(),
            identity_source: s(&c["identitySource"]).into(),
            repo: s(&c["repo"]).into(),
            file_path: os(&c["filePath"]),
            tool: s(&c["tool"]).into(),
            added: f(&c["added"]),
            removed: f(&c["removed"]),
            session_id: os(&c["sessionId"]),
        };
        let d = TempDir::new("d");
        let p = d.path().join("sub").join("l.jsonl");
        let r = ailoc_log::record_ailoc(&cap, Some(&p));
        let file: Vec<Value> = std::fs::read_to_string(&p)
            .map(|t| {
                t.lines()
                    .filter(|l| !l.is_empty())
                    .map(|l| strip(serde_json::from_str(l).unwrap()))
                    .collect()
            })
            .unwrap_or_default();
        json!({"sample": r.map(|x| strip(sample_json(&x))), "file": file})
    });
}

// ---------- chat_bg ----------

fn bg_json(b: &chat_bg::ChatBg) -> Value {
    json!({"image": b.image, "mode": b.mode.as_str(), "opacity": b.opacity})
}

#[test]
fn diff_load_chat_bg() {
    check("load_chat_bg", |i| {
        let d = TempDir::new("d");
        if let Some(t) = i["file"].as_str() {
            std::fs::write(d.path().join("lucid-chatbg.json"), t).unwrap();
        }
        bg_json(&chat_bg::load_chat_bg_in(d.path()))
    });
}

#[test]
fn diff_save_chat_bg() {
    check("save_chat_bg", |i| {
        let d = TempDir::new("d");
        let file = d.path().join("lucid-chatbg.json");
        if let Some(t) = i["file"].as_str() {
            std::fs::write(&file, t).unwrap();
        }
        let results: Vec<Value> = i["patches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let image = match &p["image"] {
                    Value::String(x) => Some(x.clone()),
                    Value::Object(o) => {
                        let r = o["repeat"].as_array().unwrap();
                        Some(
                            r[0].as_str().unwrap().repeat(
                                usize::try_from(r[1].as_u64().unwrap())
                                    .expect("repeat count fits usize"),
                            ),
                        )
                    }
                    _ => None,
                };
                let patch = chat_bg::ChatBgPatch {
                    image,
                    mode: os(&p["mode"]),
                    opacity: p["opacity"].as_f64(),
                };
                let r = chat_bg::save_chat_bg_in(d.path(), &patch);
                let mut o = Map::new();
                o.insert("ok".into(), json!(r.ok));
                put(&mut o, "error", r.error);
                if let Some(b) = r.data {
                    o.insert("data".into(), bg_json(&b));
                }
                Value::Object(o)
            })
            .collect();
        let after = if i["patches"].as_array().unwrap().is_empty() {
            Value::Null
        } else {
            std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or(Value::Null)
        };
        json!({"results": results, "fileAfter": after})
    });
}

// ---------- chat_stream ----------

#[test]
fn diff_ndjson_stream() {
    check("ndjson_stream", |i| {
        let mut st = chat_stream::NdjsonStream::new(Vec::new(), 0);
        for e in i["events"].as_array().unwrap() {
            st.emit(e, 0);
        }
        if i["throws"].as_bool().unwrap() {
            st.fail("diff", &"secret", 0);
        } else {
            st.close();
        }
        Value::String(String::from_utf8(st.into_inner()).unwrap())
    });
}

// ---------- preamble / owner ----------

#[test]
fn diff_build_user_turn_preamble() {
    check("build_user_turn_preamble", |i| {
        let st = preamble::PreambleState {
            persona: os(&i["persona"]),
            skill: os(&i["skill"]),
            profile: s(&i["profile"]).into(),
            design_invariants: os(&i["designInvariants"]),
            spoken_reply: os(&i["spokenReply"]),
            creator_mode: os(&i["creatorMode"]),
            memory_recall: os(&i["memoryRecall"]),
            memory_recall_delivered: i["memoryRecallDelivered"].as_bool().unwrap(),
        };
        let r = preamble::build_user_turn_preamble(&st);
        json!({"preamble": r.preamble, "memoryRecallDelivered": r.memory_recall_delivered})
    });
}

fn lanes_from(v: &Value) -> Vec<session_owner::OwnerLane> {
    v.as_array()
        .expect("lanes are an array")
        .iter()
        .map(|l| session_owner::OwnerLane {
            id: s(&l["id"]).into(),
            name: s(&l["name"]).into(),
            session_id: os(&l["sessionId"]),
            status: s(&l["status"]).into(),
        })
        .collect()
}
fn main_from(v: &Value) -> session_owner::MainState {
    session_owner::MainState {
        session_id: os(&v["sessionId"]),
        busy: v["busy"].as_bool().expect("busy is a bool"),
    }
}
fn live_json(l: Option<session_owner::SessionLive>) -> Value {
    match l {
        None => Value::Null,
        Some(session_owner::SessionLive::Main { busy }) => json!({"where": "main", "busy": busy}),
        Some(session_owner::SessionLive::Spoke {
            lane_id,
            name,
            status,
        }) => json!({"where": "spoke", "laneId": lane_id, "name": name, "status": status}),
    }
}

#[test]
fn diff_lane_holds_session() {
    check("lane_holds_session", |i| {
        json!(session_owner::lane_holds_session(s(&i["status"])))
    });
}
#[test]
fn diff_session_live() {
    check("session_live", |i| {
        live_json(session_owner::session_live(
            s(&i["id"]),
            &main_from(&i["main"]),
            &lanes_from(&i["lanes"]),
        ))
    });
}
#[test]
fn diff_with_live_state() {
    check("with_live_state", |i| {
        let rows: Vec<(String, String)> = i["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (s(&r["id"]).into(), s(&r["title"]).into()))
            .collect();
        let out = session_owner::with_live_state(
            rows,
            |r| r.0.as_str(),
            &main_from(&i["main"]),
            &lanes_from(&i["lanes"]),
        );
        Value::Array(
            out.into_iter()
                .map(|((id, title), live)| {
                    let mut o = json!({"id": id, "title": title});
                    if live.is_some() {
                        o["live"] = live_json(live);
                    }
                    o
                })
                .collect(),
        )
    });
}

// ---------- session_steps ----------

fn turns_json(t: &[session_steps::RestoredTurn]) -> Value {
    Value::Array(t.iter().map(|g| {
        json!({
            "turn": g.turn, "thinking": g.thinking, "thinkingTruncated": g.thinking_truncated,
            "tools": g.tools.iter().map(|x| json!({"name": x.name, "detail": x.detail})).collect::<Vec<_>>(),
            "fails": g.fails.iter().map(|x| {
                let mut o = Map::new();
                o.insert("tool".into(), json!(x.tool));
                o.insert("reason".into(), json!(x.reason));
                put(&mut o, "command", x.command.clone());
                put(&mut o, "detail", x.detail.clone());
                Value::Object(o)
            }).collect::<Vec<_>>(),
        })
    }).collect())
}

#[test]
fn diff_fold_steps() {
    check("fold_steps", |i| {
        let lines: Vec<&str> = i["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        turns_json(&session_steps::fold_steps(&lines))
    });
}

#[test]
fn diff_step_recorder() {
    use session_steps::*;
    check("step_recorder", |i| {
        let dir = TempDir::new("d");
        // SAFETY: only this test in the binary touches LUCID_STEPS_DIR.
        unsafe { std::env::set_var("LUCID_STEPS_DIR", dir.path()) };
        reset_steps_for_test();
        let mut reads = vec![];
        for o in i["ops"].as_array().unwrap() {
            let sid = o["sid"].as_str();
            match s(&o["op"]) {
                "begin" => begin_step_turn(sid),
                "end" => end_step_turn(sid),
                "sync" => sync_step_turns(sid, o["n"].as_f64().unwrap_or(f64::NAN)),
                "reset" => reset_steps_for_test(),
                "delete" => delete_steps(sid),
                "read" => reads.push(turns_json(&read_turn_steps(sid))),
                "event" => {
                    let e = &o["e"];
                    note_step_event(
                        sid,
                        &StepEventLike {
                            event_type: s(&e["type"]).into(),
                            text: os(&e["text"]),
                            name: os(&e["name"]),
                            detail: os(&e["detail"]),
                            tool: os(&e["tool"]),
                            reason: os(&e["reason"]),
                            command: os(&e["command"]),
                            quarantined: e["quarantined"].as_bool(),
                        },
                    );
                }
                x => panic!("{x}"),
            }
        }
        // SAFETY: only this test in the binary touches LUCID_STEPS_DIR.
        unsafe { std::env::remove_var("LUCID_STEPS_DIR") };
        Value::Array(reads)
    });
}

// ---------- subagent_activity ----------

use subagent_activity::*;

struct Mem {
    files: HashMap<String, String>,
    list: Vec<String>,
    dir: String,
    mtime_md: f64,
    mtime_jsonl: f64,
    fail_read: Option<String>,
}
fn mem(v: &Value) -> Mem {
    Mem {
        files: v["files"]
            .as_object()
            .expect("files is an object")
            .iter()
            .map(|(k, x)| (k.clone(), s(x).to_string()))
            .collect(),
        list: v["list"]
            .as_array()
            .expect("list is an array")
            .iter()
            .map(|x| s(x).to_string())
            .collect(),
        dir: s(&v["dir"]).into(),
        mtime_md: v["mtimeMd"].as_f64().unwrap_or(1234.0),
        mtime_jsonl: v["mtimeJsonl"].as_f64().unwrap_or(1234.0),
        fail_read: os(&v["failRead"]),
    }
}
impl SubagentIo for Mem {
    fn exists(&self, p: &str) -> bool {
        self.files.contains_key(p) || p == self.dir
    }
    fn read_text(&self, p: &str) -> std::io::Result<String> {
        if self.fail_read.as_deref().is_some_and(|n| p.contains(n)) {
            return Err(std::io::Error::other("locked"));
        }
        self.files
            .get(p)
            .cloned()
            .ok_or_else(|| std::io::Error::other("ENOENT"))
    }
    fn list(&self, _: &str) -> std::io::Result<Vec<String>> {
        Ok(self.list.clone())
    }
    #[expect(
        clippy::case_sensitive_file_extension_comparisons,
        reason = "mirrors the TS mock, which compares the extension case-sensitively"
    )]
    fn mtime(&self, p: &str) -> f64 {
        if p.ends_with(".md") {
            self.mtime_md
        } else {
            self.mtime_jsonl
        }
    }
    fn size(&self, p: &str) -> u64 {
        self.files.get(p).map_or(0, |x| {
            u64::try_from(x.encode_utf16().count()).expect("size fits u64")
        })
    }
}
fn steps_json(st: &[SubagentStep]) -> Value {
    Value::Array(
        st.iter()
            .map(|x| {
                let mut o = Map::new();
                o.insert("kind".into(), json!(x.kind.as_str()));
                put(&mut o, "tool", x.tool.clone());
                o.insert("label".into(), json!(x.label));
                Value::Object(o)
            })
            .collect(),
    )
}

#[test]
fn diff_parse_subagent_transcript() {
    check("parse_subagent_transcript", |i| {
        let p = parse_subagent_transcript(
            s(&i["jsonl"]),
            usize::try_from(i["max"].as_u64().unwrap()).expect("max fits usize"),
        );
        json!({"assignment": p.assignment, "model": p.model, "tools": p.tools, "steps": steps_json(&p.steps)})
    });
}
#[test]
fn diff_transcript_started_at() {
    check("transcript_started_at", |i| {
        json!(transcript_started_at(s(&i["jsonl"])))
    });
}
#[test]
fn diff_subagent_artifacts_dir() {
    check("subagent_artifacts_dir", |i| {
        json!(subagent_artifacts_dir(i["file"].as_str()))
    });
}
#[test]
fn diff_list_subagent_runs() {
    check("list_subagent_runs", |i| {
        let runs = list_subagent_runs(i["sessionFile"].as_str(), &mem(&i["spec"]));
        Value::Array(runs.iter().map(|r| json!({
            "name": r.name, "done": r.done, "lastAt": r.last_at, "startedAt": r.started_at, "endedAt": r.ended_at,
            "assignment": r.assignment, "model": r.model, "tools": r.tools, "steps": steps_json(&r.steps),
        })).collect())
    });
}
#[test]
fn diff_subagent_pulse() {
    check("subagent_pulse", |i| {
        let p = subagent_pulse(i["sessionFile"].as_str(), f(&i["since"]), &mem(&i["spec"]));
        json!({"lastWriteAt": p.last_write_at, "live": p.live})
    });
}
#[test]
fn diff_read_subagent_result() {
    check("read_subagent_result", |i| {
        json!(read_subagent_result(
            i["sessionFile"].as_str(),
            s(&i["name"]),
            usize::try_from(i["max"].as_u64().unwrap()).expect("max fits usize"),
            &mem(&i["spec"])
        ))
    });
}

// ---------- tool_* ----------

#[test]
fn diff_tool_code() {
    check("tool_code", |i| {
        let r = tool_code::tool_code(
            &i["u"],
            &|p| format!("/w/{p}"),
            usize::try_from(i["cap"].as_u64().unwrap()).expect("cap fits usize"),
        );
        match r {
            None => Value::Null,
            Some(t) => {
                let mut o = Map::new();
                o.insert("path".into(), json!(t.path));
                put(&mut o, "content", t.content);
                put(&mut o, "oldText", t.old_text);
                put(&mut o, "newText", t.new_text);
                put(&mut o, "patch", t.patch);
                Value::Object(o)
            }
        }
    });
}
#[test]
fn diff_tool_failure_message() {
    check("tool_failure_message", |i| {
        json!(tool_failure::tool_failure_message(i))
    });
}
#[test]
fn diff_tool_failure_detail() {
    check("tool_failure_detail", |i| {
        json!(tool_failure::tool_failure_detail(i))
    });
}
#[test]
fn diff_tool_failure_command() {
    check("tool_failure_command", |i| {
        json!(tool_failure::tool_failure_command(i))
    });
}
#[test]
fn diff_tool_failure_reason() {
    check("tool_failure_reason", |i| {
        let r = tool_failure::tool_failure_reason(i);
        json!({"didRun": r.did_run, "reason": r.reason})
    });
}
#[test]
fn diff_tool_input() {
    check("tool_input", |i| {
        json!(tool_input::tool_input(
            &i["u"],
            usize::try_from(i["cap"].as_u64().unwrap()).expect("cap fits usize")
        ))
    });
}
#[test]
fn diff_tool_intent() {
    check("tool_intent", |i| json!(tool_input::tool_intent(i)));
}

// ---------- turn_pending ----------

fn tasks_json(t: Option<Vec<turn_pending::TaskCallItem>>) -> Value {
    match t {
        None => Value::Null,
        Some(v) => Value::Array(
            v.iter()
                .map(|x| json!({"agent": x.agent, "name": x.name, "task": x.task}))
                .collect(),
        ),
    }
}
#[test]
fn diff_pending_label() {
    check("pending_label", |i| json!(turn_pending::pending_label(i)));
}
#[test]
fn diff_parse_task_call() {
    check("parse_task_call", |i| {
        tasks_json(turn_pending::parse_task_call(i))
    });
}
#[test]
fn diff_pending_tracker() {
    use turn_pending::*;
    check("pending_tracker", |i| {
        let mut open = OpenCalls::default();
        let mut snaps = vec![];
        for o in i["ops"].as_array().unwrap() {
            match s(&o["op"]) {
                "track" => track_tool_call(&mut open, &o["u"], f(&o["now"])),
                "settle" => settle_tool_call(&mut open, &o["u"]),
                _ => {
                    let cap = o["cap"]
                        .as_u64()
                        .map_or(6, |c| usize::try_from(c).expect("cap fits usize"));
                    let v = pending_snapshot(&open, f(&o["now"]), cap);
                    snaps.push(json!({"size": open.len(), "snap": v.iter().map(|p| json!({"label": p.label, "elapsedMs": p.elapsed_ms})).collect::<Vec<_>>()}));
                }
            }
        }
        Value::Array(snaps)
    });
}

// ---------- turn_recovery ----------

#[derive(Clone)]
struct Ev(Value);
impl turn_recovery::TurnEventData for Ev {
    fn event_type(&self) -> &str {
        self.0["type"].as_str().unwrap_or("")
    }
    fn id(&self) -> Option<&str> {
        self.0["id"].as_str()
    }
}
fn event_json(e: &turn_recovery::TurnEvent<Ev>) -> Value {
    use turn_recovery::TurnEvent::*;
    match e {
        Live(x) => x.0.clone(),
        Snapshot(sn) => json!({"type": "turn-snapshot", "snapshot": snap_json(sn)}),
        Done { text, end } => {
            let mut o = Map::new();
            o.insert("type".into(), json!("done"));
            o.insert("text".into(), json!(text));
            put(&mut o, "model", end.model.clone());
            if let Some(u) = end.usage_limit {
                o.insert("usageLimit".into(), json!(u));
            }
            Value::Object(o)
        }
    }
}
fn snap_json(sn: &turn_recovery::TurnSnapshot) -> Value {
    json!({
        "turnId": "T", "sessionId": sn.session_id, "startedAt": 0, "running": sn.running, "prompt": sn.prompt, "text": sn.text,
        "pending": sn.pending.iter().map(|p| json!({"label": p.label, "elapsedMs": p.elapsed_ms})).collect::<Vec<_>>(),
    })
}

#[test]
fn diff_live_turn() {
    use turn_pending::PendingView;
    check("live_turn", |i| {
        let sc = &i["scenario"];
        let pending: Vec<PendingView> = sc["pending"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| PendingView {
                label: s(&p["label"]).into(),
                elapsed_ms: f(&p["elapsedMs"]),
            })
            .collect();
        let mut t: turn_recovery::LiveTurn<Ev> = turn_recovery::LiveTurn::new(
            s(&sc["prompt"]),
            sc["sid"].as_str(),
            Box::new(move || pending.clone()),
            sc["req"].as_str(),
        );
        let mut logs: Map<String, Value> = Map::new();
        let mut cells: HashMap<String, Arc<Mutex<Vec<Value>>>> = HashMap::new();
        let mut atts: HashMap<String, turn_recovery::Attachment> = HashMap::new();
        let mut probes = vec![];
        for o in sc["ops"].as_array().unwrap() {
            match s(&o["op"]) {
                "attach" => {
                    let name = s(&o["name"]).to_string();
                    let cell: Arc<Mutex<Vec<Value>>> = Arc::default();
                    cells.insert(name.clone(), Arc::clone(&cell));
                    let throw_on = os(&o["throwOn"]);
                    let a = t.attach(Box::new(move |e| {
                        let j = event_json(e);
                        let ty = j["type"].as_str().unwrap_or("").to_string();
                        cell.lock().expect("log").push(j);
                        match &throw_on {
                            Some(w) if *w == ty || (w == "snapshot" && ty == "turn-snapshot") => {
                                Err(())
                            }
                            _ => Ok(()),
                        }
                    }));
                    atts.insert(name, a);
                }
                "detach" => {
                    let a = *atts.get(s(&o["name"])).unwrap();
                    t.detach(&a);
                }
                "emit" => t.emit(Ev(o["ev"].clone())),
                "text" => t.text = s(&o["text"]).into(),
                "setsid" => t.session_id = os(&o["sid"]),
                "resolve" => t.resolve_permission(s(&o["id"])),
                "finish" => {
                    let end = o.get("end").map(|e| turn_recovery::TurnEnd {
                        model: os(&e["model"]),
                        usage_limit: e["usageLimit"].as_bool(),
                        provider_status: None,
                    });
                    t.finish(end);
                }
                "count" => probes
                    .push(json!({"subscribers": t.subscriber_count(), "running": t.running()})),
                "snap" => {
                    let st = t.status();
                    probes.push(json!({"snapshot": snap_json(&t.snapshot()), "status": {"turnId": "T", "sessionId": st.session_id, "startedAt": 0, "running": st.running}}));
                }
                "matches" => {
                    let own = t.turn_id.clone();
                    let tid = match &o["turnId"] {
                        Value::String(x) if x == "own" => Some(own),
                        Value::String(x) => Some(x.clone()),
                        _ => None,
                    };
                    probes.push(
                        json!({"matches": t.matches(tid.as_deref(), o["requestId"].as_str())}),
                    );
                }
                x => panic!("{x}"),
            }
        }
        probes.push(json!({"subscribers": t.subscriber_count(), "running": t.running()}));
        for (k, c) in cells {
            logs.insert(k, Value::Array(c.lock().expect("log").clone()));
        }
        json!({"logs": logs, "probes": probes})
    });
}

#[test]
fn diff_interject_store() {
    use lucid_session::interject_store::{InterjectStore, PeerNote, PeerReply, TargetState};
    use std::time::Duration;
    fn text(v: &Value) -> String {
        match v {
            Value::Array(a) => {
                let n = usize::try_from(a[1].as_u64().unwrap()).unwrap();
                format!("{}{}", s(&a[0]).repeat(n), s(&a[2]))
            }
            v => s(v).into(),
        }
    }
    fn note(n: Option<PeerNote>) -> Value {
        n.map_or(
            Value::Null,
            |n| json!({"from": n.from, "name": n.name, "text": n.text}),
        )
    }
    check("interject_store", |input| {
        let store = InterjectStore::new();
        let mut pending: HashMap<u64, PeerReply<'_>> = HashMap::new();
        let mut out = vec![];
        for o in input["ops"].as_array().unwrap() {
            let t = s(&o["t"]);
            let from = s(&o["from"]);
            match s(&o["op"]) {
                "add" => {
                    let state = o.get("state").map(|st| TargetState {
                        running: st["running"].as_bool(),
                        live: st["live"].as_bool().unwrap(),
                    });
                    out.push(match store.add_interject(t, &text(&o["text"]), state) {
                        Ok(()) => json!({"ok": true}),
                        Err(e) => json!({"ok": false, "code": e.code(), "reason": e.to_string()}),
                    });
                }
                "drain" => out.push(json!(store.drain_interjects(t))),
                "carry" => out.push(json!(store.carry_pending_notes(t))),
                "count" => out.push(json!(store.pending_interject_count(t))),
                "peer" => out.push(
                    match store.add_peer_note(t, from, s(&o["name"]), &text(&o["text"])) {
                        Ok(()) => json!({"ok": true}),
                        Err(e) => json!({"ok": false, "reason": e.to_string()}),
                    },
                ),
                "drainPeer" => out.push(Value::Array(
                    store
                        .drain_peer_notes(t)
                        .into_iter()
                        .map(|n| note(Some(n)))
                        .collect(),
                )),
                "await" => out.push(note(store.await_peer_reply(t, from).wait(Duration::ZERO))),
                "expect" => {
                    pending.insert(o["key"].as_u64().unwrap(), store.await_peer_reply(t, from));
                }
                "take" => {
                    let reply = pending.remove(&o["key"].as_u64().unwrap()).unwrap();
                    out.push(note(reply.wait(Duration::ZERO)));
                }
                x => panic!("{x}"),
            }
        }
        Value::Array(out)
    });
}
