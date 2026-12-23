// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential check for `answer_chips`: runs the Rust port on every fixture input.
use lucid_relay_client::answer_chips::{
    ChipCode, ToolChip, ToolMark, ToolOutcome, TurnPart, chips_interleave, classify_tool,
    interleave_chips, should_interleave, tool_chip,
};
use serde_json::{Value, json};

pub(crate) fn chip_json(c: &ToolChip) -> Value {
    json!({
        "kind": c.kind.as_str(),
        "k": c.k,
        "detail": c.detail,
        "diffstat": c.diffstat.map(|s| json!({"add": s.add, "del": s.del})),
        "failed": c.failed,
    })
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fixture case names its fn");
        let input = &c["input"];
        let got = match f {
            "classifyTool" => json!(classify_tool(input.as_str().expect("name")).as_str()),
            "toolChip" => {
                let code = input["code"].as_object().map(|o| {
                    let s = |k: &str| o.get(k).and_then(Value::as_str);
                    ChipCode {
                        content: s("content"),
                        old_text: s("oldText"),
                        new_text: s("newText"),
                        patch: s("patch"),
                    }
                });
                chip_json(&tool_chip(
                    input["name"].as_str().expect("name"),
                    input["detail"].as_str().expect("detail"),
                    code.as_ref(),
                    if input["failed"].as_bool().expect("failed") {
                        ToolOutcome::Failed
                    } else {
                        ToolOutcome::Ran
                    },
                ))
            }
            "interleaveChips" => {
                let chip = tool_chip("read", "f", None, ToolOutcome::Ran);
                let marks = input["offsets"]
                    .as_array()
                    .expect("offsets")
                    .iter()
                    .enumerate()
                    .map(|(data, offset)| ToolMark {
                        offset: usize::try_from(offset.as_u64().expect("offset")).expect("fits"),
                        chip: chip.clone(),
                        data,
                    })
                    .collect();
                let parts = interleave_chips(input["md"].as_str().expect("md"), marks);
                let list: Vec<Value> = parts
                    .iter()
                    .map(|p| match p {
                        TurnPart::Prose { md } => json!(md),
                        TurnPart::Chip { data, .. } => json!(data),
                    })
                    .collect();
                json!({
                    "parts": list,
                    "should": should_interleave(&parts),
                    "chips": chips_interleave(&parts),
                })
            }
            other => panic!("answer_chips case {i}: unknown fn {other}"),
        };
        assert_eq!(got, c["output"], "answer_chips {f} case {i}");
    }
}
