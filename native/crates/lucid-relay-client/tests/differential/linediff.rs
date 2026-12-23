// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check for `linediff`: runs the Rust port on every fixture input.
use lucid_relay_client::linediff::{DiffStat, diff_stat, line_diff, patch_line_type, patch_stat};
use serde_json::{Value, json};

fn stat(s: DiffStat) -> Value {
    json!({"add": s.add, "del": s.del})
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fixture case names its fn");
        let input = &c["input"];
        let got = match f {
            "lineDiff" => {
                let rows = line_diff(
                    input[0].as_str().expect("old text"),
                    input[1].as_str().expect("new text"),
                );
                let list: Vec<Value> = rows
                    .iter()
                    .map(|r| json!({"type": r.kind.as_str(), "text": r.text}))
                    .collect();
                json!({"rows": list, "stat": stat(diff_stat(&rows))})
            }
            "patchLineType" => {
                json!(patch_line_type(input.as_str().expect("line")).as_str())
            }
            "patchStat" => stat(patch_stat(input.as_str().expect("patch"))),
            other => panic!("linediff case {i}: unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "linediff {f} case {i}");
    }
}
