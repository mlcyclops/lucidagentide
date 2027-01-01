// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `ooxml_text` against what the TS original did (`diff/cases_ooxml_text.ts`).

#[path = "support/zip.rs"]
#[expect(dead_code, reason = "this file builds packages and never patches one")]
mod zip_support;

use lucid_attach::ooxml_text::{
    OOXML_LIMITS, OoxmlFormat, OoxmlLimits, OoxmlText, column_index, decode_xml_entities,
    extract_ooxml_text, resolve_part_path, xml_attrs,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/ooxml_text.json")).expect("fixture json")
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().expect("array")
}

fn st(v: &Value) -> &str {
    v.as_str().expect("string")
}

/// The same shape the TS `attempt` wrote. zlib words its own inflate errors, so those are cut at the colon.
fn outcome<E: std::fmt::Display>(r: Result<Value, E>) -> Value {
    match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "error": e.to_string() }),
    }
}

fn same(rust: &Value, ts: &Value, what: &dyn std::fmt::Display) {
    const INFLATE: &str = "could not be inflated";
    let cut = |v: &Value| {
        let e = v["error"].as_str()?;
        e.split_once(INFLATE).map(|(head, _)| head.to_owned())
    };
    match (cut(rust), cut(ts)) {
        (Some(a), Some(b)) => assert_eq!(a, b, "{what}"),
        _ => assert_eq!(rust, ts, "{what}"),
    }
}

fn text(t: &OoxmlText) -> Value {
    json!({ "text": t.text, "parts": t.parts })
}

#[test]
fn diff_ooxml_text_markup() {
    let f = fixture();
    assert!(arr(&f["markup"]).len() > 300);
    for (i, c) in arr(&f["markup"]).iter().enumerate() {
        let files: Vec<(&str, &str)> = arr(&c["files"])
            .iter()
            .map(|p| (st(&p[0]), st(&p[1])))
            .collect();
        let format = match st(&c["format"]) {
            "docx" => OoxmlFormat::Docx,
            "xlsx" => OoxmlFormat::Xlsx,
            _ => OoxmlFormat::Pptx,
        };
        let limits = OoxmlLimits {
            max_chars: usize::try_from(c["maxChars"].as_u64().expect("max")).expect("usize"),
            ..OOXML_LIMITS
        };
        let got = extract_ooxml_text(format, &zip_support::pkg(&files), &limits).map(|t| text(&t));
        same(
            &outcome(got),
            &c["out"],
            &format_args!("case {i}: {files:?}"),
        );
    }
}

#[test]
fn diff_ooxml_text_damaged_archives() {
    let f = fixture();
    let hex = st(&f["base"]).as_bytes();
    let base: Vec<u8> = hex
        .chunks(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).expect("ascii"), 16).expect("hex"))
        .collect();
    let n = |v: &Value| usize::try_from(v.as_u64().expect("number")).expect("usize");
    for c in arr(&f["damaged"]) {
        let mut data = base[..n(&c["len"])].to_vec();
        for set in arr(&c["set"]) {
            if let Some(b) = data.get_mut(n(&set[0])) {
                *b = u8::try_from(n(&set[1])).expect("byte");
            }
        }
        let got = extract_ooxml_text(OoxmlFormat::Docx, &data, &OOXML_LIMITS).map(|t| text(&t));
        same(&outcome(got), &c["out"], &format_args!("{c}"));
    }
}

#[test]
fn diff_ooxml_text_helpers() {
    let f = fixture();
    for c in arr(&f["entities"]) {
        let got = decode_xml_entities(st(&c["s"])).map(|s| json!(s));
        same(&outcome(got), &c["out"], &c["s"]);
    }
    for c in arr(&f["attrs"]) {
        let got = xml_attrs(st(&c["s"])).map(|a| {
            let mut pairs: Vec<_> = a.into_iter().collect();
            pairs.sort();
            json!(pairs)
        });
        same(&outcome(got), &c["out"], &c["s"]);
    }
    for c in arr(&f["columns"]) {
        assert_eq!(json!(column_index(st(&c["s"]))), c["out"], "{}", c["s"]);
    }
    for c in arr(&f["parts"]) {
        let got = resolve_part_path(st(&c["dir"]), st(&c["target"])).map(|s| json!(s));
        same(&outcome(got), &c["out"], &c["target"]);
    }
}
