// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `preview_pick` against what the TS original did (`diff/cases_preview_pick.ts`).

use lucid_attach::preview_pick::{
    FrameBox, LayerBox, PICK_CORE_JS, PICK_MODE_JS, PickContext, PickKey, PickRect, PickedElement,
    WinRect, intersect_rect, is_pick_shortcut, map_frame_rect, parse_pick_rect, parse_pick_result,
    pick_context_doc, pick_file_name, pick_hover_text, pick_shot_name, to_layer_rect,
};
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/preview_pick.json")).expect("fixture json")
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().expect("array")
}

fn st(v: &Value) -> &str {
    v.as_str().expect("string")
}

fn f(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

/// Numbers as f64, so that `300` and `300.0` compare equal.
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(a) => a.iter().map(norm).collect(),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), norm(v))).collect()),
        other => other.clone(),
    }
}

/// Numeric members equal within float parsing error: `serde_json` reads the fixture's decimals to within an ulp.
fn close(got: &Value, ts: &Value, what: &Value) {
    let ts = ts.as_object().expect("object");
    assert_eq!(got.as_object().expect("object").len(), ts.len(), "{what}");
    for (k, v) in ts {
        let (a, b) = (f(&got[k]), f(v));
        assert!(
            (a - b).abs() <= b.abs() * 1e-12,
            "{k}: {a} != {b} for {what}"
        );
    }
}

fn pick_rect(r: PickRect) -> Value {
    json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h})
}

fn win(r: WinRect) -> Value {
    json!({"x": r.x, "y": r.y, "width": r.width, "height": r.height})
}

fn win_of(v: &Value) -> WinRect {
    WinRect {
        x: f(&v["x"]),
        y: f(&v["y"]),
        width: f(&v["width"]),
        height: f(&v["height"]),
    }
}

fn element(p: &PickedElement) -> Value {
    let styles: Vec<Value> = p
        .styles
        .iter()
        .map(|(g, props)| json!([g.as_str(), props]))
        .collect();
    json!({
        "selector": p.selector, "unique": p.unique, "tag": p.tag, "label": p.label, "text": p.text,
        "html": p.html, "htmlChars": p.html_chars, "htmlTruncated": p.html_truncated, "styles": styles,
        "rect": pick_rect(p.rect), "scroll": {"x": p.scroll.x, "y": p.scroll.y},
        "viewport": {"w": p.viewport.w, "h": p.viewport.h}, "hash": p.hash,
    })
}

/// The two edits the Rust crate makes to the in-frame strings, so that no message carries a lone surrogate.
#[test]
fn diff_preview_pick_in_frame_strings_are_the_ts_ones_plus_the_surrogate_guard() {
    fn once(s: &str, from: &str, to: &str) -> String {
        assert_eq!(s.matches(from).count(), 1, "{from}");
        s.replacen(from, to, 1)
    }
    fn body(js: &str) -> String {
        js.lines().skip(2).flat_map(|l| [l, "\n"]).collect()
    }
    let fx = fixture();
    let core = once(
        st(&fx["core"]),
        "function pickTag(el)",
        "function pickWell(s){ return String(s).replace(/[\\uD800-\\uDBFF][\\uDC00-\\uDFFF]|[\\uD800-\\uDFFF]/g, function(m){ return m.length===2?m:'\\uFFFD'; }); }\nfunction pickTag(el)",
    );
    let core = once(
        &core,
        "return s.length>60?s.slice(0,60)+'\\u2026':s;",
        "return pickWell(s.length>60?s.slice(0,60)+'\\u2026':s);",
    );
    let mode = once(
        st(&fx["mode"]),
        "window.parent.postMessage(m,'*');",
        "window.parent.postMessage(pickClean(m),'*');",
    );
    let mode = once(
        &mode,
        "function pickPost(m)",
        "function pickClean(v){ if(typeof v==='string') return pickWell(v); if(v&&typeof v==='object') for(var k in v) if(Object.prototype.hasOwnProperty.call(v,k)) v[k]=pickClean(v[k]); return v; }\nfunction pickPost(m)",
    );
    assert_eq!(body(PICK_CORE_JS), core);
    assert_eq!(body(PICK_MODE_JS), mode);
}

#[test]
fn diff_preview_pick_results_and_documents() {
    let fx = fixture();
    let cases = arr(&fx["results"]);
    let mut accepted = 0;
    for c in cases {
        let got = parse_pick_result(&c["raw"]);
        let got_json = got.as_ref().map_or(Value::Null, element);
        assert_eq!(norm(&got_json), norm(&c["out"]), "{}", c["raw"]);
        let Some(p) = got else { continue };
        accepted += 1;
        let ctx = PickContext {
            page: st(&c["ctx"]["page"]),
            note: st(&c["ctx"]["note"]),
            shot: st(&c["ctx"]["shot"]),
        };
        assert_eq!(pick_context_doc(&p, &ctx), st(&c["doc"]), "{}", c["raw"]);
    }
    assert!(accepted > 100 && accepted < cases.len(), "{accepted}");
}

#[test]
fn diff_preview_pick_geometry_keys_and_names() {
    let fx = fixture();
    for c in arr(&fx["rects"]) {
        let r = parse_pick_rect(&c["raw"]);
        assert_eq!(norm(&pick_rect(r)), norm(&c["out"]), "{}", c["raw"]);
        assert_eq!(pick_hover_text("a.b", &r), st(&c["hover"]), "{}", c["raw"]);
    }
    for c in arr(&fx["mapped"]) {
        let (r, b) = (&c["r"], &c["f"]);
        let r = PickRect {
            x: f(&r["x"]),
            y: f(&r["y"]),
            w: f(&r["w"]),
            h: f(&r["h"]),
        };
        let b = FrameBox {
            left: f(&b["left"]),
            top: f(&b["top"]),
            width: f(&b["width"]),
            offset_width: f(&b["offsetWidth"]),
            client_left: f(&b["clientLeft"]),
            client_top: f(&b["clientTop"]),
        };
        close(&win(map_frame_rect(&r, &b)), &c["out"], c);
    }
    for c in arr(&fx["layered"]) {
        let l = &c["layer"];
        let layer = LayerBox {
            left: f(&l["left"]),
            top: f(&l["top"]),
            width: f(&l["width"]),
            offset_width: f(&l["offsetWidth"]),
        };
        let got = to_layer_rect(win_of(&c["r"]), &layer);
        close(&win(got), &c["out"], c);
    }
    for c in arr(&fx["overlaps"]) {
        let got = intersect_rect(win_of(&c["a"]), win_of(&c["b"]));
        close(&win(got), &c["out"], c);
    }
    for c in arr(&fx["keys"]) {
        let flag = |k: &str| c[k].as_bool().expect("flag");
        let key = PickKey {
            key: st(&c["key"]),
            ctrl: flag("ctrlKey"),
            meta: flag("metaKey"),
            alt: flag("altKey"),
            shift: flag("shiftKey"),
        };
        assert_eq!(json!(is_pick_shortcut(&key)), c["out"], "{c}");
    }
    for c in arr(&fx["names"]) {
        let n = u32::try_from(c["n"].as_u64().expect("n")).expect("u32");
        assert_eq!(pick_file_name(n), st(&c["file"]));
        assert_eq!(pick_shot_name(n), st(&c["shot"]));
    }
}
