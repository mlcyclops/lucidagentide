// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for figma_client (see tests/differential.rs).
use lucid_media::figma_client::*;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["figma_client"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "parseFigmaFileKey") {
        assert_eq!(
            json!(parse_figma_file_key(
                c["in"].as_str().expect("input string")
            )),
            c["out"],
            "{c}"
        );
    }
    for c in cases(fixture, "collectTopFrames") {
        let doc: Option<FigmaNode> =
            serde_json::from_value(c["in"]["document"].clone()).expect("document");
        let cap = usize::try_from(c["in"]["cap"].as_u64().expect("cap")).expect("cap fits usize");
        assert_eq!(
            json!(collect_top_frames(doc.as_ref(), cap)),
            c["out"],
            "{c}"
        );
    }
    for c in cases(fixture, "figmaBoardHtml") {
        let frames: Vec<BoardFrame> =
            serde_json::from_value(c["in"]["frames"].clone()).expect("frames");
        assert_eq!(
            json!(figma_board_html(
                c["in"]["fileName"].as_str().expect("fileName"),
                &frames
            )),
            c["out"],
            "{c}"
        );
    }
}
