// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What an update does with made-up lane sets, against `desktop/update_lanes.ts` itself (needs
//! Bun). The install gate has no TypeScript module of its own and is tested by itself.

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_features::lanes::update::{
    InstallDecision, InstallGate, LaneRow, Lanes, StopOutcome, UpdateCheck, UpdateChoice,
    UpdateEngine, decide_install, parse_update_check, stop_for_update, stop_ids, update_check,
    update_prompt,
};
use lucid_features::lanes::view::LaneStatus;
use serde_json::{Value, json};

const VERSION: &str = "2.6.0";

#[derive(Clone)]
struct Made {
    id: String,
    name: String,
    status: LaneStatus,
    stuck: bool,
    held: Option<&'static str>,
    parked: bool,
}

impl<'a> From<&'a Made> for LaneRow<'a> {
    fn from(m: &'a Made) -> Self {
        Self {
            id: &m.id,
            name: &m.name,
            status: m.status,
            stuck: m.stuck,
            held_runtime: m.held,
            last_activity_at: 1_700_000_000_000,
        }
    }
}

impl Made {
    /// The TypeScript `LaneView`, as far as the module reads it.
    fn view(&self) -> Value {
        let mut v = json!({
            "id": self.id, "name": self.name, "status": self.status.as_str(),
            "lastActivityAt": 1_700_000_000_000_i64, "parked": self.parked,
        });
        if let Some(held) = self.held {
            v["heldRuntime"] = json!(held);
        }
        let state = if self.stuck { "stuck" } else { "working" };
        v["progress"] = json!({ "liveness": { "state": state } });
        v
    }
}

/// Every status, stuck or not, with every held runtime, parked or not; then mixed sets.
fn sets() -> Vec<Vec<Made>> {
    let words = [
        "starting",
        "working",
        "needs-approval",
        "awaiting-input",
        "done",
        "error",
        "stopped",
    ];
    let mut all = Vec::new();
    for word in words {
        for stuck in [false, true] {
            for held in [None, Some("install"), Some("current"), Some("previous")] {
                for parked in [false, true] {
                    let i = all.len();
                    all.push(Made {
                        id: format!("lane-{i}"),
                        name: format!("agent {i} \u{e9}\"x"),
                        status: LaneStatus::parse(word).expect("status"),
                        stuck,
                        held,
                        parked,
                    });
                }
            }
        }
    }
    let mut sets = vec![Vec::new(), all.clone()];
    sets.extend(all.iter().map(|l| vec![l.clone()]));
    // A fixed linear congruential sequence: the same sets on every run.
    let mut seed = 7_u64;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from(seed >> 33).expect("fits") % n
    };
    for _ in 0..300 {
        let size = 1 + next(20);
        let mut set: Vec<Made> = Vec::new();
        for _ in 0..size {
            let lane = all[next(all.len())].clone();
            if set.iter().all(|l| l.id != lane.id) {
                set.push(lane);
            }
        }
        sets.push(set);
    }
    sets
}

/// A module as Bun loads it: Windows' `canonicalize` answers in the `\\?\` form, which Bun cannot.
fn bun_path(module: &Path) -> String {
    let real = fs::canonicalize(module).expect("module");
    lucid_workspace::agent_folder::plain(real.to_str().expect("text").to_owned())
}

fn typescript(script: &str, input: &Value) -> Value {
    // The tests of this program run side by side: a folder for each question.
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../desktop/update_lanes.ts");
    let dir = std::env::temp_dir().join(format!(
        "lucid-lane-update-{}-{}",
        std::process::id(),
        ASKED.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("dir");
    fs::write(dir.join("input.json"), input.to_string()).expect("input");
    let file = dir.join("ask.ts");
    fs::write(
        &file,
        format!(
            "const ts = await import({});\nconst input = JSON.parse(await Bun.file({}).text());\n{script}\nawait Bun.write({}, JSON.stringify(out));\n",
            json!(bun_path(&module)),
            json!(dir.join("input.json")),
            json!(dir.join("output.json")),
        ),
    )
    .expect("script");
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let out = Command::new(bun).arg(&file).output().expect("bun runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let answers = fs::read(dir.join("output.json")).expect("answers");
    let _ = fs::remove_dir_all(&dir);
    serde_json::from_slice(&answers).expect("json")
}

/// An engine with scripted answers that notes what it was asked.
struct Scripted {
    check: Option<UpdateCheck>,
    pending: Option<usize>,
    calls: RefCell<Vec<String>>,
}

impl UpdateEngine for Scripted {
    fn check(&self) -> Option<UpdateCheck> {
        self.calls.borrow_mut().push("check".into());
        self.check.clone()
    }
    fn stop(&self, lane_ids: &[String]) -> Option<StopOutcome> {
        self.calls
            .borrow_mut()
            .push(format!("stop {}", lane_ids.join(",")));
        None
    }
    fn commit(&self, on: bool) -> Option<usize> {
        self.calls.borrow_mut().push(format!("commit {on}"));
        self.pending
    }
}

fn decided(
    choice: Option<&UpdateChoice>,
    stop: &[String],
    check: Option<UpdateCheck>,
    pending: Option<usize>,
) -> Value {
    let engine = Scripted {
        check,
        pending,
        calls: RefCell::default(),
    };
    let decision = match decide_install(choice, stop, Some(&engine)) {
        InstallDecision::Install => json!({ "install": true }),
        InstallDecision::Waits(waits) => json!({ "install": false, "waits": waits }),
    };
    json!({ "decision": decision, "calls": engine.calls.into_inner() })
}

/// What `commit` and the final read answer in turn for a set.
const COMMITS: [Option<usize>; 4] = [Some(0), Some(1), Some(3), None];

#[test]
fn the_same_as_typescript() {
    let sets = sets();
    let input: Vec<Value> = sets
        .iter()
        .enumerate()
        .map(|(i, set)| {
            // Every other lane, and one that is gone.
            let mut ids: Vec<&str> = set
                .iter()
                .step_by(1 + i % 2)
                .map(|l| l.id.as_str())
                .collect();
            ids.push("gone");
            json!({
                "lanes": set.iter().map(Made::view).collect::<Vec<_>>(),
                "ids": ids,
                "pending": COMMITS[i % COMMITS.len()],
                "answered": i % 5 != 0,
            })
        })
        .collect();
    let theirs = typescript(
        r#"const out = [];
for (const { lanes, ids, pending, answered } of input) {
  const check = ts.updateCheck(lanes);
  const prompt = ts.updatePrompt("2.6.0", check);
  const decisions = [];
  for (const choice of [undefined, ...prompt.choices]) {
    const calls = [];
    const decision = await ts.decideInstall(choice, prompt.stop, {
      check: async () => { calls.push("check"); return answered ? check : null; },
      stop: async (x) => { calls.push(`stop ${x.join(",")}`); return null; },
      commit: async (on) => { calls.push(`commit ${on}`); return pending === null ? null : { pending }; },
    });
    decisions.push({ decision, calls });
  }
  // The fleet refuses every lane whose id ends in 7.
  const stop = ts.stopForUpdate(ids, lanes, (id) => ({ ok: !id.endsWith("7") }));
  out.push({ check, prompt, decisions, stop });
}"#,
        &json!(input),
    );
    let theirs = theirs.as_array().expect("answers");
    assert_eq!(theirs.len(), sets.len());
    for ((set, input), theirs) in sets.iter().zip(&input).zip(theirs) {
        let check = update_check(set);
        let prompt = update_prompt(VERSION, Lanes::Known(&check));
        let answered = input["answered"] == true;
        let pending = input["pending"]
            .as_u64()
            .map(|n| usize::try_from(n).expect("small"));
        let decisions: Vec<Value> = std::iter::once(None)
            .chain(prompt.choices.iter().map(Some))
            .map(|choice| {
                let last = answered.then(|| check.clone());
                decided(choice, &prompt.stop, last, pending)
            })
            .collect();
        let ids = stop_ids(&json!({ "laneIds": input["ids"] }));
        let stop = stop_for_update(&ids, set, |id| !id.ends_with('7'));
        assert_eq!(
            json!({ "check": check, "prompt": prompt, "decisions": decisions, "stop": stop }),
            *theirs,
            "{input}"
        );
        assert_eq!(parse_update_check(&json!(check)), Some(check));
    }
}

#[test]
fn the_same_reading_of_answers() {
    let row = json!({ "id": "a", "name": "n".repeat(90), "status": "newer", "group": "idle", "held": true, "blocksInstall": true, "lastActivityAt": 2.5 });
    let mut answers = vec![
        Value::Null,
        json!(7),
        json!([]),
        json!({}),
        json!({ "lanes": "nope" }),
        json!({ "lanes": [] }),
        json!({ "lanes": [row] }),
    ];
    for bad in [Value::Null, json!("row"), json!(7), json!([])] {
        answers.push(json!({ "lanes": [row, bad] }));
    }
    for key in row.as_object().expect("row").keys() {
        for value in [None, Some(json!(null)), Some(json!("busy")), Some(json!(1))] {
            let mut broken = row.clone();
            match value {
                Some(value) => broken[key] = value,
                None => {
                    broken.as_object_mut().expect("row").remove(key);
                }
            }
            answers.push(json!({ "lanes": [row, broken] }));
        }
    }
    let theirs = typescript(
        r#"const out = input.map((v) => [ts.parseUpdateCheck(v), ts.updatePrompt("2.6.0", null), ts.updatePrompt("2.6.0", "unavailable")]);"#,
        &json!(answers),
    );
    for (answer, theirs) in answers.iter().zip(theirs.as_array().expect("answers")) {
        let ours = json!([
            parse_update_check(answer),
            update_prompt(VERSION, Lanes::NoFleet),
            update_prompt(VERSION, Lanes::Unavailable),
        ]);
        assert_eq!(ours, *theirs, "{answer}");
    }
}

#[test]
fn a_committed_install_refuses_new_starts_and_counts_the_ones_under_way() {
    let gate = InstallGate::default();
    let first = gate.start().expect("not committed");
    assert_eq!(gate.commit(true), 1);
    assert!(gate.start().is_none());
    assert_eq!(gate.commit(true), 1, "a refused start is not counted");
    drop(first);
    assert_eq!(gate.commit(true), 0);
    assert_eq!(gate.commit(false), 0);
    assert!(gate.start().is_some());
}

#[test]
fn only_the_first_two_hundred_strings_are_lane_ids() {
    let mut ids = vec![json!(1), json!(null)];
    ids.extend((0..205).map(|i| json!(i.to_string())));
    let read = stop_ids(&json!({ "laneIds": ids }));
    assert_eq!((read.len(), read[199].as_str()), (200, "199"));
    assert_eq!(stop_ids(&json!({ "laneIds": "a" })), Vec::<String>::new());
}
