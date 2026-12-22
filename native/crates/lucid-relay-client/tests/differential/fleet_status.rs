//! Differential check for `fleet_status`: runs the Rust port on every fixture input.
use std::collections::HashSet;

use lucid_relay_client::fleet_status::{
    DisplayLane, LANE_STATUS_ORDER, RollupLane, StuckLane, display_status, lane_is_attention,
    lane_rollup, lane_status_word, newly_stuck,
};
use serde_json::{Value, json};

fn s(v: &Value) -> String {
    v.as_str().expect("string").to_string()
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(String::from)
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fn");
        let input = &c["input"];
        let got = match f {
            "LANE_STATUS_ORDER" => json!(LANE_STATUS_ORDER),
            "laneStatusWord" => json!(lane_status_word(input.as_str().expect("status"))),
            "laneIsAttention" => json!(lane_is_attention(input.as_str().expect("status"))),
            "displayStatus" => json!(display_status(&DisplayLane {
                status: s(&input["status"]),
                stuck: input["stuck"].as_bool() == Some(true),
                liveness_state: opt(&input["livenessState"]),
            })),
            "newlyStuck" => {
                let before: HashSet<String> = input["before"]
                    .as_array()
                    .expect("before")
                    .iter()
                    .map(s)
                    .collect();
                let lanes: Vec<StuckLane> = input["lanes"]
                    .as_array()
                    .expect("lanes")
                    .iter()
                    .map(|l| StuckLane {
                        id: s(&l["id"]),
                        status: s(&l["status"]),
                        liveness_state: opt(&l["livenessState"]),
                    })
                    .collect();
                let r = newly_stuck(&before, &lanes);
                json!({
                    "now": r.now.iter().collect::<Vec<_>>(),
                    "fresh": r.fresh.iter().map(|l| json!({ "id": l.id, "status": l.status, "livenessState": l.liveness_state })).collect::<Vec<_>>(),
                })
            }
            "laneRollup" => {
                let lanes: Vec<RollupLane> = input
                    .as_array()
                    .expect("lanes")
                    .iter()
                    .map(|l| RollupLane {
                        status: s(&l["status"]),
                        name: opt(&l["name"]),
                        id: opt(&l["id"]),
                    })
                    .collect();
                let r = lane_rollup(&lanes);
                json!({
                    "counts": r.counts.iter().map(|c| json!({ "status": c.status, "count": c.count, "names": c.names, "attention": c.attention })).collect::<Vec<_>>(),
                    "attention": r.attention,
                    "busy": r.busy,
                    "summary": r.summary,
                    "lines": r.lines,
                })
            }
            other => panic!("fleet_status case {i}: unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "fleet_status {f} case {i} input {input}");
    }
}
