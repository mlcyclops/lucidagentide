// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Replays `native/fixtures/lucid-ui/ask_lucid/dock_golden.json` (written by `dock_export.ts` from
//! `desktop/renderer/dock.ts` and `dock_genie.ts`) against the Rust port, and ports `dock_genie.test.ts`.

use lucid_ui::areas::ask_lucid::dock::{
    DOCK_LIMITS, DockState, GENIE_MAX_LOAD_PCT, GENIE_TRANSFORM_ORIGIN, GenieBox, MachineLoad,
    RawDockState, RawRect, Rect, Row, STORAGE_KEY, SnapEdge, Viewport, clamp_bottom, clamp_float,
    clamp_right, default_float, genie_allowed, genie_frames, move_float, normalize_dock_state,
    page_zoom, parse_dock_state, place_float, reserved_inside, reserves_space, resize_float,
    serialize_dock_state, settle_rows, snap_zone,
};
use serde_json::{Map, Value as Json};

const GOLDEN: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/dock_golden.json");

fn at<'a>(v: &'a Json, k: &str) -> &'a Json {
    v.get(k).unwrap_or_else(|| panic!("missing {k}"))
}

fn n(v: &Json) -> f64 {
    v.as_f64()
        .unwrap_or_else(|| panic!("expected number, got {v:?}"))
}

fn opt_n(v: Option<&Json>) -> Option<f64> {
    v.and_then(Json::as_f64)
}

fn opt_s(v: &Json) -> Option<&str> {
    v.as_str()
}

/// A number as `JSON.stringify` writes it: non-finite values become `null`.
fn num(v: f64) -> Json {
    serde_json::Number::from_f64(v).map_or(Json::Null, Json::Number)
}

fn jstr(v: impl Into<String>) -> Json {
    Json::String(v.into())
}

fn vp(v: &Json) -> Viewport {
    Viewport {
        w: n(at(v, "w")),
        h: n(at(v, "h")),
    }
}

fn rect(v: &Json) -> Rect {
    Rect {
        x: n(at(v, "x")),
        y: n(at(v, "y")),
        w: n(at(v, "w")),
        h: n(at(v, "h")),
    }
}

fn raw_rect(v: &Json) -> RawRect {
    RawRect {
        x: opt_n(v.get("x")),
        y: opt_n(v.get("y")),
        w: opt_n(v.get("w")),
        h: opt_n(v.get("h")),
    }
}

fn gbox(v: &Json) -> GenieBox {
    GenieBox {
        left: n(at(v, "left")),
        top: n(at(v, "top")),
        width: n(at(v, "width")),
        height: n(at(v, "height")),
    }
}

fn obj(kv: &[(&str, Json)]) -> Json {
    Json::Object(
        kv.iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect::<Map<_, _>>(),
    )
}

fn rect_json(r: Rect) -> Json {
    obj(&[
        ("x", num(r.x)),
        ("y", num(r.y)),
        ("w", num(r.w)),
        ("h", num(r.h)),
    ])
}

fn state_json(s: &DockState) -> Json {
    obj(&[
        ("mode", jstr(s.mode.to_string())),
        ("minimized", Json::Bool(s.minimized)),
        ("w", num(s.w)),
        ("hb", num(s.hb)),
        ("fx", num(s.fx)),
        ("fy", num(s.fy)),
        ("fw", num(s.fw)),
        ("fh", num(s.fh)),
        ("fp", Json::Bool(s.fp)),
    ])
}

/// Structural equality; numbers compare as `f64` (serde keeps `3` and `3.0` apart).
fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Object(x), Json::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        (Json::Array(x), Json::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same(v, w))
        }
        (Json::Number(x), Json::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

fn run(fun: &str, a: &[Json]) -> Json {
    let gap = |i: usize| a.get(i).map_or(16.0, n);
    match fun {
        "clampRight" => num(clamp_right(opt_n(Some(&a[0])), vp(&a[1]))),
        "clampBottom" => num(clamp_bottom(opt_n(Some(&a[0])), vp(&a[1]))),
        "clampFloat" => rect_json(clamp_float(raw_rect(&a[0]), vp(&a[1]))),
        "defaultFloat" => rect_json(default_float(rect(&a[0]), vp(&a[1]), gap(2))),
        "placeFloat" => place_float(rect(&a[0]), n(&a[1]), vp(&a[2]), n(&a[3]), gap(4))
            .map_or(Json::Null, rect_json),
        "settleRows" => {
            let Json::Array(rows) = &a[1] else {
                panic!("rows")
            };
            let rows: Vec<Row> = rows
                .iter()
                .map(|r| Row {
                    t: n(at(r, "t")),
                    b: n(at(r, "b")),
                })
                .collect();
            rect_json(settle_rows(
                rect(&a[0]),
                &rows,
                n(&a[2]),
                n(&a[3]),
                n(&a[4]),
                n(&a[5]),
            ))
        }
        "normalizeDockState" => state_json(&normalize_dock_state(
            &RawDockState::from_json(&a[0]),
            vp(&a[1]),
        )),
        "parseDockState" => state_json(&parse_dock_state(opt_s(&a[0]), vp(&a[1]))),
        "serializeDockState" => jstr(serialize_dock_state(&dock_state(&a[0]))),
        "snapZone" => match snap_zone(
            n(&a[0]),
            n(&a[1]),
            vp(&a[2]),
            a.get(3).map_or(DOCK_LIMITS.snap, n),
        ) {
            Some(SnapEdge::Right) => jstr("right"),
            Some(SnapEdge::Bottom) => jstr("bottom"),
            None => Json::Null,
        },
        "resizeFloat" => rect_json(resize_float(
            rect(&a[0]),
            opt_s(&a[1]).expect("dir"),
            n(&a[2]),
            n(&a[3]),
            vp(&a[4]),
        )),
        "moveFloat" => rect_json(move_float(rect(&a[0]), n(&a[1]), n(&a[2]), vp(&a[3]))),
        "reservesSpace" => {
            let mode = opt_s(&a[0]).and_then(|m| m.parse().ok()).expect("mode");
            let shown = a[1] == Json::Bool(true);
            let r = reserves_space(mode, shown, vp(&a[2]));
            obj(&[
                ("right", Json::Bool(r.right)),
                ("bottom", Json::Bool(r.bottom)),
            ])
        }
        "pageZoom" => num(page_zoom(opt_s(&a[0]))),
        "reservedInside" => num(reserved_inside(n(&a[0]), n(&a[1]))),
        "genieAllowed" => {
            let load = match &a[0] {
                Json::Null => None,
                l => Some(MachineLoad {
                    cpu_pct: opt_n(l.get("cpuPct")),
                    mem_pct: opt_n(l.get("memPct")),
                }),
            };
            Json::Bool(genie_allowed(load, a[1] == Json::Bool(true)))
        }
        "genieFrames" => genie_frames(gbox(&a[0]), gbox(&a[1])).map_or(Json::Null, |fr| {
            Json::Array(fr.iter().map(frame_json).collect())
        }),
        other => panic!("unknown fn {other}"),
    }
}

fn dock_state(s: &Json) -> DockState {
    DockState {
        mode: opt_s(at(s, "mode"))
            .and_then(|m| m.parse().ok())
            .expect("mode"),
        minimized: *at(s, "minimized") == Json::Bool(true),
        w: n(at(s, "w")),
        hb: n(at(s, "hb")),
        fx: n(at(s, "fx")),
        fy: n(at(s, "fy")),
        fw: n(at(s, "fw")),
        fh: n(at(s, "fh")),
        fp: *at(s, "fp") == Json::Bool(true),
    }
}

fn frame_json(f: &lucid_ui::areas::ask_lucid::dock::GenieFrame) -> Json {
    let mut kv = vec![
        ("offset", num(f.offset)),
        ("transformOrigin", jstr(GENIE_TRANSFORM_ORIGIN)),
        ("transform", jstr(f.transform.clone())),
        ("clipPath", jstr(f.clip_path.clone())),
        ("opacity", num(f.opacity)),
    ];
    if let Some(e) = f.easing {
        kv.push(("easing", jstr(e)));
    }
    obj(&kv)
}

#[test]
fn golden_cases_match_typescript() {
    let golden: Json = serde_json::from_str(GOLDEN).expect("golden parses");
    let Some(Json::Array(cases)) = golden.get("cases") else {
        panic!("no cases")
    };
    assert!(cases.len() > 3000, "only {} cases", cases.len());
    let mut fails = Vec::new();
    for c in cases {
        let fun = opt_s(at(c, "fn")).expect("fn");
        let Json::Array(args) = at(c, "args") else {
            panic!("args")
        };
        let got = run(fun, args);
        if !same(&got, at(c, "out")) {
            fails.push(format!(
                "{fun}({args:?}): got {got:?}, want {:?}",
                *at(c, "out")
            ));
        }
    }
    assert!(
        fails.is_empty(),
        "{} of {} cases differ:\n{}",
        fails.len(),
        cases.len(),
        fails[..fails.len().min(20)].join("\n")
    );
}

#[test]
fn storage_key_matches_electron() {
    assert_eq!(STORAGE_KEY, "lucid.asklucid.dock.v1");
}

// dock_genie.test.ts: genieAllowed (P-FLEET.MIN1)

#[test]
fn genie_allowed_os_reduced_motion_always_wins() {
    assert!(!genie_allowed(
        Some(MachineLoad {
            cpu_pct: Some(5.0),
            mem_pct: Some(5.0)
        }),
        true
    ));
}

#[test]
fn genie_allowed_high_cpu_or_memory_skips_just_under_keeps() {
    assert!(!genie_allowed(
        Some(MachineLoad {
            cpu_pct: Some(GENIE_MAX_LOAD_PCT),
            mem_pct: Some(10.0)
        }),
        false
    ));
    assert!(!genie_allowed(
        Some(MachineLoad {
            cpu_pct: Some(10.0),
            mem_pct: Some(97.0)
        }),
        false
    ));
    let under = Some(GENIE_MAX_LOAD_PCT - 1.0);
    assert!(genie_allowed(
        Some(MachineLoad {
            cpu_pct: under,
            mem_pct: under
        }),
        false
    ));
}

#[test]
fn genie_allowed_unknown_load_never_blocks() {
    assert!(genie_allowed(None, false));
    assert!(genie_allowed(Some(MachineLoad::default()), false));
}

// dock_genie.test.ts: genieFrames (P-FLEET.MIN1)

const DOCK: GenieBox = GenieBox {
    left: 300.0,
    top: 40.0,
    width: 900.0,
    height: 600.0,
};
const PILL: GenieBox = GenieBox {
    left: 1320.0,
    top: 870.0,
    width: 90.0,
    height: 24.0,
};

fn nums(t: &str) -> Vec<f64> {
    t.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter_map(|s| s.parse().ok())
        .collect()
}

#[test]
fn genie_frames_last_frame_lands_on_pill() {
    let frames = genie_frames(DOCK, PILL).expect("frames");
    let v = nums(&frames[2].transform);
    assert!((DOCK.left + v[0] - PILL.left).abs() < 0.5);
    assert!((DOCK.top + v[1] - PILL.top).abs() < 0.5);
    assert!((DOCK.width * v[2] - PILL.width).abs() < 0.5);
    assert!((DOCK.height * v[3] - PILL.height).abs() < 0.5);
}

#[test]
fn genie_frames_pill_beyond_right_edge_points_spout_right_never_pinched() {
    let frames = genie_frames(DOCK, PILL).expect("frames");
    let v = nums(&frames[1].clip_path);
    let (r, l) = (v[4], v[6]);
    assert_eq!(r, 100.0);
    assert!(r - l >= 30.0);
}

#[test]
fn genie_frames_no_size_no_animation() {
    assert!(genie_frames(GenieBox { width: 0.0, ..DOCK }, PILL).is_none());
    assert!(
        genie_frames(
            DOCK,
            GenieBox {
                height: 0.0,
                ..PILL
            }
        )
        .is_none()
    );
}
