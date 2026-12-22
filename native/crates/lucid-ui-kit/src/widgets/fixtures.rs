// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Golden fixtures: every input and output `native/fixtures/lucid-ui-kit/widgets/gen.ts` recorded
//! from the TypeScript originals, asserted against the Rust ports.

use egui::{Rect, pos2, vec2};
use serde_json::Value;

use super::ctxmenu::{
    CtxTargetState, ReadonlyAct, ReadonlyCtxState, long_press_moved, menu_items_for,
    readonly_menu_items_for, splice_text,
};
use super::format::{clamp01, esc, fmt_num, fmt_usd, good_color, load_color, pct};
use super::icons::{icon_body, icon_names};
use super::linediff::{DiffKind, PatchLineType, diff_stat, line_diff, patch_line_type, patch_stat};
use super::palette_rank::{Rankable, rank_palette};
use super::popover_place::{PlaceOpts, Side, place_popover, popover_layer};
use super::scroll_jump::{
    JUMP_SHOW_PX, MsgBox, STICK_PX, ScrollAnchor, ScrollBox, ScrollMetrics, anchor_top, below_fold,
    chat_takes_up_scroll, next_follow, page_down_target, page_step, reading_anchor,
    should_show_jump,
};
use super::tip_text::{parse_tip, tip_esc, tip_name, tip_value};
use super::toast_stack::{Life, Phase, collapsed_slots, expanded_slots, overflow};

macro_rules! fixture {
    ($name:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!(
            "../../../../fixtures/lucid-ui-kit/widgets/",
            $name,
            ".json"
        )))
        .expect("fixture is JSON")
    };
}

/// A recorded JS number: `null` is Infinity, `"NaN"` is NaN.
fn n64(v: &Value) -> f64 {
    match v {
        Value::Null => f64::INFINITY,
        Value::String(s) if s == "NaN" => f64::NAN,
        v => v.as_f64().expect("a number"),
    }
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "fixture px values fit f32"
)]
fn n(v: &Value) -> f32 {
    n64(v) as f32
}

fn s(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn b(v: &Value) -> bool {
    v.as_bool().expect("a bool")
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().expect("an array")
}

fn close(a: f32, b: f32) -> bool {
    if a.is_infinite() || b.is_infinite() {
        return a.to_bits() == b.to_bits();
    }
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

fn eq64(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a - b).abs() < 1e-9
}

fn boxes(v: &Value) -> Vec<MsgBox<'_>> {
    arr(v)
        .iter()
        .map(|x| MsgBox::new(s(&x["key"]), n(&x["top"]), n(&x["height"])))
        .collect()
}

fn usize_of(v: &Value) -> usize {
    usize::try_from(v.as_u64().expect("an index")).expect("fits")
}

#[test]
fn popover_place_matches_typescript() {
    let f = fixture!("popover_place");
    for case in arr(&f["place"]) {
        let input = &case["input"];
        let edges = &input["anchor"];
        let left = n(&edges["left"]);
        let anchor = Rect::from_min_max(
            pos2(left, n(&edges["top"])),
            pos2(left + 1.0, n(&edges["bottom"])),
        );
        let card = vec2(n(&input["card"]["width"]), n(&input["card"]["height"]));
        let view = vec2(
            n(&input["viewport"]["width"]),
            n(&input["viewport"]["height"]),
        );
        let mut opts = PlaceOpts::prefer(if input["prefer"] == "above" {
            Side::Above
        } else {
            Side::Below
        });
        if let Some(gap) = input.get("gap") {
            opts.gap = n(gap);
        }
        if let Some(margin) = input.get("margin") {
            opts.margin = n(margin);
        }
        let got = place_popover(anchor, card, view, opts);
        let want = &case["output"];
        let side = if want["side"] == "above" {
            Side::Above
        } else {
            Side::Below
        };
        assert!(
            close(got.left, n(&want["left"]))
                && close(got.top, n(&want["top"]))
                && close(got.max_height, n(&want["maxHeight"]))
                && got.side == side,
            "{case}: got {got:?}"
        );
    }
    for c in arr(&f["layer"]) {
        let zs: Vec<Option<i32>> = arr(&c["input"])
            .iter()
            .map(|z| z.as_i64().and_then(|z| i32::try_from(z).ok()))
            .collect();
        let want = c["output"].as_i64().map(|z| i32::try_from(z).expect("z"));
        assert_eq!(popover_layer(&zs), want, "{c}");
    }
}

#[test]
fn tip_text_matches_typescript() {
    let f = fixture!("tip_text");
    for c in arr(&f["parse"]) {
        let raw = s(&c["raw"]);
        let t = parse_tip(raw);
        assert_eq!(
            (t.title.as_str(), t.desc.as_str()),
            (s(&c["title"]), s(&c["desc"])),
            "{c}"
        );
        assert_eq!(tip_name(raw), s(&c["name"]), "{c}");
        assert_eq!(tip_esc(raw), s(&c["esc"]), "{c}");
    }
    for c in arr(&f["value"]) {
        assert_eq!(
            tip_value(s(&c["title"]), c["desc"].as_str()),
            s(&c["value"]),
            "{c}"
        );
    }
}

#[test]
fn toast_stack_matches_typescript() {
    let f = fixture!("toast_stack");
    let check = |got: &[super::toast_stack::Slot], want: &Value, ctx: &Value| {
        let want = arr(want);
        assert_eq!(got.len(), want.len(), "{ctx}");
        for (g, w) in got.iter().zip(want) {
            assert!(
                close(g.y, n(&w["y"]))
                    && close(g.scale, n(&w["scale"]))
                    && close(g.opacity, n(&w["opacity"]))
                    && close(g.clip, n(&w["clip"]))
                    && g.hidden == b(&w["hidden"]),
                "{ctx}: {g:?} vs {w}"
            );
        }
    };
    let heights = |v: &Value| arr(v).iter().map(n).collect::<Vec<f32>>();
    for c in arr(&f["collapsed"]) {
        check(&collapsed_slots(&heights(&c["heights"])), &c["slots"], c);
    }
    for c in arr(&f["expanded"]) {
        check(
            &expanded_slots(&heights(&c["heights"]), n(&c["avail"])),
            &c["slots"],
            c,
        );
    }
    for c in arr(&f["overflow"]) {
        assert_eq!(overflow(usize_of(&c["alive"])), usize_of(&c["drop"]), "{c}");
    }
    let phase = |p: &str| match p {
        "live" => Phase::Live,
        "fading" => Phase::Fading,
        "sticky" => Phase::Sticky,
        "closing" => Phase::Closing,
        _ => Phase::Gone,
    };
    for c in arr(&f["lives"]) {
        let mut l = Life::start(c["timeout"].as_f64());
        let after = arr(&c["after"]);
        let mut steps = arr(&c["steps"]).iter();
        for want in after {
            assert!(
                l.phase == phase(s(&want["phase"]))
                    && l.total.to_bits() == n64(&want["total"]).to_bits()
                    && eq64(l.left, n64(&want["left"]))
                    && (l.fade - n64(&want["fade"])).abs() < 1e-9
                    && (l.fraction() - n64(&want["fraction"])).abs() < 1e-9
                    && l.ticking() == b(&want["ticking"]),
                "{c}: {l:?} vs {want}"
            );
            if let Some(step) = steps.next() {
                let st = arr(step);
                l = match s(&st[0]) {
                    "advance" => l.advance(n64(&st[1]), b(&st[2])),
                    "touch" => l.touch(),
                    _ => l.close(),
                };
            }
        }
    }
}

#[test]
fn ctxmenu_matches_typescript() {
    let f = fixture!("ctxmenu");
    for c in arr(&f["items"]) {
        let st = &c["state"];
        let got = menu_items_for(CtxTargetState {
            editable: b(&st["editable"]),
            has_selection: b(&st["hasSelection"]),
            secret: b(&st["secret"]),
        });
        let want = arr(&c["items"]);
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(
                (g.label, g.kbd, g.enabled),
                (s(&w["label"]), s(&w["kbd"]), b(&w["enabled"])),
                "{c}"
            );
        }
    }
    for c in arr(&f["readonly"]) {
        let st = &c["state"];
        let got = readonly_menu_items_for(ReadonlyCtxState {
            in_code: b(&st["inCode"]),
            has_selection: b(&st["hasSelection"]),
            in_message: b(&st["inMessage"]),
        });
        let want = arr(&c["items"]);
        assert_eq!(got.len(), want.len(), "{c}");
        for (g, w) in got.iter().zip(want) {
            let act = match g.act {
                ReadonlyAct::Copy => "copy",
                ReadonlyAct::CopyCode => "copycode",
                ReadonlyAct::CopyMsg => "copymsg",
            };
            assert_eq!(
                (act, g.label, g.kbd, g.enabled),
                (s(&w["act"]), s(&w["label"]), s(&w["kbd"]), b(&w["enabled"])),
                "{c}"
            );
        }
    }
    for c in arr(&f["splice"]) {
        // Negative offsets clamp to 0 in the original; the Rust offsets are unsigned.
        let off = |v: &Value| usize::try_from(v.as_i64().expect("offset").max(0)).expect("fits");
        let got = splice_text(
            s(&c["value"]),
            off(&c["start"]),
            off(&c["end"]),
            s(&c["insert"]),
        );
        assert_eq!(
            (got.value.as_str(), got.caret),
            (s(&c["out"]["value"]), usize_of(&c["out"]["caret"])),
            "{c}"
        );
    }
    for c in arr(&f["longPress"]) {
        assert_eq!(
            long_press_moved(n(&c["dx"]), n(&c["dy"])),
            b(&c["moved"]),
            "{c}"
        );
    }
}

#[test]
fn icons_match_typescript() {
    let f = fixture!("icons");
    let want = arr(&f["icons"]);
    assert_eq!(icon_names().count(), want.len());
    for (name, w) in icon_names().zip(want) {
        assert_eq!((name, icon_body(name)), (s(&w["name"]), s(&w["body"])));
    }
    assert_eq!(icon_body("no-such-glyph"), s(&f["unknown"]));
}

#[test]
fn format_matches_typescript() {
    let f = fixture!("format");
    for c in arr(&f["fmtNum"]) {
        assert_eq!(fmt_num(n64(&c["n"])), s(&c["out"]), "{c}");
    }
    for c in arr(&f["fmtUSD"]) {
        assert_eq!(fmt_usd(n64(&c["n"])), s(&c["out"]), "{c}");
    }
    for c in arr(&f["ramps"]) {
        let x = n64(&c["f"]);
        assert!((clamp01(x) - n64(&c["clamp01"])).abs() < 1e-12, "{c}");
        assert_eq!(u64::from(pct(x)), c["pct"].as_u64().expect("pct"), "{c}");
        assert_eq!(format!("var(--{})", load_color(x)), s(&c["load"]), "{c}");
        assert_eq!(format!("var(--{})", good_color(x)), s(&c["good"]), "{c}");
    }
    for c in arr(&f["esc"]) {
        assert_eq!(esc(s(&c["s"])), s(&c["out"]), "{c}");
    }
}

#[test]
fn scroll_jump_matches_typescript() {
    let f = fixture!("scroll_jump");
    for c in arr(&f["metrics"]) {
        let v = arr(&c["m"]);
        let m = ScrollMetrics::new(n(&v[0]), n(&v[1]), n(&v[2]));
        assert!(close(below_fold(m), n(&c["below"])), "{c}");
        for t in arr(&c["show"]) {
            let th = if t["threshold"].is_null() {
                JUMP_SHOW_PX
            } else {
                n(&t["threshold"])
            };
            assert_eq!(should_show_jump(m, th), b(&t["out"]), "{c} {t}");
        }
        for p in arr(&c["pageDown"]) {
            assert!(
                close(page_down_target(m, n(&p["lineHeight"]), 80.0), n(&p["out"])),
                "{c} {p}"
            );
        }
        for fo in arr(&c["follow"]) {
            let got = next_follow(
                b(&fo["following"]),
                n(&fo["prevTop"]),
                m,
                b(&fo["user"]),
                STICK_PX,
            );
            assert_eq!(got, b(&fo["out"]), "{c} {fo}");
        }
    }
    for c in arr(&f["pageStep"]) {
        assert!(
            close(
                page_step(n(&c["clientHeight"]), n(&c["lineHeight"]), n(&c["minStep"])),
                n(&c["out"])
            ),
            "{c}"
        );
    }
    for c in arr(&f["upScroll"]) {
        let chain: Vec<ScrollBox<'_>> = arr(&c["chain"])
            .iter()
            .map(|x| {
                ScrollBox::new(
                    n(&x["scrollTop"]),
                    n(&x["scrollHeight"]),
                    n(&x["clientHeight"]),
                    s(&x["overflowY"]),
                )
            })
            .collect();
        assert_eq!(
            chat_takes_up_scroll(n(&c["chatTop"]), &chain),
            b(&c["out"]),
            "{c}"
        );
    }
    let a = &f["anchors"];
    let all = boxes(&a["boxes"]);
    for c in arr(&a["reading"]) {
        let got = reading_anchor(&all, n(&c["scrollTop"]));
        let want = (!c["out"].is_null()).then(|| {
            let o = &c["out"];
            ScrollAnchor::new(s(&o["key"]), usize_of(&o["index"]), n(&o["offset"]))
        });
        assert_eq!(got, want, "{c}");
    }
    for c in arr(&a["tops"]) {
        let an = &c["anchor"];
        let got = anchor_top(
            &boxes(&c["boxes"]),
            &ScrollAnchor::new(s(&an["key"]), usize_of(&an["index"]), n(&an["offset"])),
        );
        assert_eq!(got, c["out"].as_f64().map(|_| n(&c["out"])), "{c}");
    }
}

struct Item(Value);

impl Rankable for Item {
    fn title(&self) -> &str {
        s(&self.0["title"])
    }
    fn hint(&self) -> Option<&str> {
        self.0["hint"].as_str()
    }
    fn keywords(&self) -> Option<&str> {
        self.0["keywords"].as_str()
    }
}

#[test]
fn palette_rank_matches_typescript() {
    let f = fixture!("palette_rank");
    let items: Vec<Item> = arr(&f["items"]).iter().cloned().map(Item).collect();
    for c in arr(&f["cases"]) {
        let got: Vec<&str> = rank_palette(&items, s(&c["query"]))
            .iter()
            .map(|i| i.title())
            .collect();
        let want: Vec<&str> = arr(&c["titles"]).iter().map(s).collect();
        assert_eq!(got, want, "query {}", c["query"]);
    }
}

#[test]
fn linediff_matches_typescript() {
    let f = fixture!("linediff");
    for c in arr(&f["diffs"]) {
        let rows = line_diff(s(&c["old"]), s(&c["new"]));
        let got: Vec<(&str, &str)> = rows
            .iter()
            .map(|r| {
                let k = match r.kind {
                    DiffKind::Add => "add",
                    DiffKind::Del => "del",
                    DiffKind::Ctx => "ctx",
                };
                (k, r.text)
            })
            .collect();
        let want: Vec<(&str, &str)> = arr(&c["rows"])
            .iter()
            .map(|r| (s(&r["type"]), s(&r["text"])))
            .collect();
        assert_eq!(got, want, "{c}");
        let st = diff_stat(&rows);
        assert_eq!(
            (st.add, st.del),
            (usize_of(&c["stat"]["add"]), usize_of(&c["stat"]["del"])),
            "{c}"
        );
    }
    for c in arr(&f["lines"]) {
        let k = match patch_line_type(s(&c["line"])) {
            PatchLineType::Add => "add",
            PatchLineType::Del => "del",
            PatchLineType::Meta => "meta",
            PatchLineType::Ctx => "ctx",
        };
        assert_eq!(k, s(&c["type"]), "{c}");
    }
    for c in arr(&f["patches"]) {
        let st = patch_stat(s(&c["patch"]));
        assert_eq!(
            (st.add, st.del),
            (usize_of(&c["stat"]["add"]), usize_of(&c["stat"]["del"])),
            "{c}"
        );
    }
}
