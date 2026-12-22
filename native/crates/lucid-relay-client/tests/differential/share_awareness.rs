//! Differential check for `share_awareness`: runs the Rust port on every fixture input.
use lucid_relay_client::share_awareness::{ShareCounts, access_counts, build_share_awareness};
use serde_json::{Value, json};

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fixture case names its fn");
        let input = &c["input"];
        match f {
            "accessCounts" => {
                let access: Vec<Option<&str>> = input
                    .as_array()
                    .expect("accessCounts input is an array")
                    .iter()
                    .map(|v| v.as_str())
                    .collect();
                let got = access_counts(&access);
                assert_eq!(
                    json!({"view": got.view, "edit": got.edit}),
                    c["output"],
                    "share_awareness {f} case {i}"
                );
            }
            "buildShareAwareness" => {
                let counts = if input.is_null() {
                    None
                } else {
                    Some(ShareCounts {
                        view: input["view"].as_i64().expect("view is an integer"),
                        edit: input["edit"].as_i64().expect("edit is an integer"),
                    })
                };
                assert_eq!(
                    json!(build_share_awareness(counts)),
                    c["output"],
                    "share_awareness {f} case {i}"
                );
            }
            other => panic!("share_awareness case {i}: unknown fn {other}"),
        }
    }
}
