// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for timeline (see tests/differential.rs).
use std::collections::HashMap;

use lucid_media::timeline::*;
use lucid_media::tts_backend::WavFormat;
use serde_json::{Value, json};

fn cases<'a>(f: &'a Value, name: &str) -> &'a Vec<Value> {
    f["timeline"][name]
        .as_array()
        .unwrap_or_else(|| panic!("missing cases {name}"))
}

fn from<T: serde::de::DeserializeOwned>(v: &Value) -> T {
    serde_json::from_value(v.clone()).expect("case input")
}

/// JSON equality with numbers compared by value: Rust writes `100.0` where TS writes `100`.
fn same(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| same(x, y)))
        }
        _ => got == want,
    }
}

pub(crate) fn unhex(v: &Value) -> Vec<u8> {
    let s = v.as_str().expect("hex");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex byte"))
        .collect()
}

#[track_caller]
pub(crate) fn check(got: &Value, want: &Value, what: &Value) {
    assert!(same(got, want), "got  {got}\nwant {want}\nfor  {what}");
}

fn apply(doc: &TimelineDoc, op: &Value) -> OpResult {
    let ids: Vec<String> = from(&op["ids"]);
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let ms = op["ms"].as_f64().expect("ms");
    let head = op["head"].as_f64().expect("head");
    match op["kind"].as_str().expect("kind") {
        "split" => split_item(doc, ids[0], ms),
        "lock" => set_item_lock(doc, ids[0], op["locked"] == true),
        "trim" => trim_clip(
            doc,
            op["clip"].as_str().expect("clip"),
            head,
            op["tail"].as_f64().expect("tail"),
        ),
        "replace" => replace_span(
            doc,
            &ids,
            &ReplaceSpanInput {
                source_id: "retake".into(),
                duration_ms: head,
                prompt: "  again  ".into(),
                src_start_ms: None,
                gain: None,
            },
        ),
        "delete" => delete_span(doc, &ids),
        "move" => move_span(doc, &ids, ms),
        "bind" => lock_to_text(doc),
        other => Err(format!("unknown op {other}")),
    }
}

pub(crate) fn run(fixture: &Value) {
    for c in cases(fixture, "deriveAlignment") {
        let i = &c["in"];
        let audio = usize::try_from(i["audio"].as_u64().expect("audio")).expect("usize");
        let data = unhex(&cases(fixture, "audios")[audio]);
        let fmt: WavFormat = from(&i["fmt"]);
        let text = i["text"].as_str().expect("text");
        let got = derive_alignment(text, &data, fmt, EnergyOptions::default());
        let energy = frame_energy(&data, fmt, 20.0);
        let runs = speech_runs(&energy, EnergyOptions::default());
        check(
            &json!({ "items": got.items, "runs": runs, "note": got.note, "energy": energy }),
            &c["out"],
            i,
        );
    }
    for c in cases(fixture, "alignFromMeasured") {
        let i = &c["in"];
        let words: Vec<MeasuredWord> = from(&i["words"]);
        let got = align_from_measured(
            i["text"].as_str().expect("text"),
            &words,
            i["durationMs"].as_f64().expect("duration"),
            "Whistle",
        );
        check(&json!(got), &c["out"], i);
    }
    for c in cases(fixture, "alignFromVendor") {
        let i = &c["in"];
        let text = i["text"].as_str().expect("text");
        let chars: Vec<CharTiming> = from(&i["chars"]);
        check(
            &json!({ "items": align_from_vendor(text, &chars), "tokens": tokenize_words(text) }),
            &c["out"],
            i,
        );
    }
    for c in cases(fixture, "edits") {
        let mut doc: TimelineDoc = from(&c["in"]);
        let list: Vec<(String, Value)> = from(&c["sources"]);
        let fmt = doc_format(&doc);
        let sources: HashMap<String, SourceAudio> = list
            .into_iter()
            .map(|(id, data)| {
                let data = unhex(&data);
                (id, SourceAudio { fmt, data })
            })
            .collect();
        for step in c["steps"].as_array().expect("steps") {
            let got = match apply(&doc, &step["op"]) {
                Ok(next) => {
                    doc = next;
                    json!({ "ok": true, "doc": doc })
                }
                Err(error) => json!({ "ok": false, "error": error }),
            };
            check(&got, &step["result"], &step["op"]);
            check(&json!(validate_doc(&doc)), &step["problems"], &step["op"]);
            match render_timeline(&doc, &sources) {
                Ok(wav) => assert_eq!(wav, unhex(&step["render"]), "{}", step["op"]),
                Err(error) => check(&json!(error), &step["render"], &step["op"]),
            }
        }
    }
    for c in cases(fixture, "waveformPeaks") {
        let i = &c["in"];
        let data = unhex(&i["data"]);
        let buckets = usize::try_from(i["buckets"].as_u64().expect("buckets")).expect("usize");
        check(
            &json!(waveform_peaks(&data, from(&i["fmt"]), buckets)),
            &c["out"],
            i,
        );
    }
    for c in cases(fixture, "durationOfWav") {
        let wav = unhex(&c["in"]);
        let got = duration_of_wav(&wav).expect("wav").duration_ms;
        check(&json!(got), &c["out"], &c["in"]);
    }
}
