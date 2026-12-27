// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `preview_curtain.test.ts`, the chip half.

use lucid_ui::preview_chip::{
    ChipPhase, ChipState, CurtainEntry, CurtainMotion, MotionPreference, PerfTier, ReadyPage, Rect,
    chip_after_hide, chip_target, chip_text, chip_view, curtain_label, curtain_motion,
    drop_curtain, head_chip, probe_concurrency, settle_curtain, swing_origin, upsert_curtain,
};

fn entry(key: &str, path: &str, seq: u64) -> CurtainEntry {
    let label = path.rsplit('/').next().unwrap_or(path).to_owned();
    CurtainEntry {
        key: key.into(),
        path: path.into(),
        label,
        phase: ChipPhase::Loading,
        seq,
        title: None,
        thumb: None,
    }
}

fn a() -> CurtainEntry {
    entry("agent", "/w/a.html", 1)
}

fn b() -> CurtainEntry {
    entry("lane:x", "/w/b.html", 2)
}

fn keys(l: &[CurtainEntry]) -> Vec<&str> {
    l.iter().map(|e| e.key.as_str()).collect()
}

fn state(phase: ChipPhase, path: &str) -> ChipState {
    ChipState {
        phase,
        label: path.into(),
        path: path.into(),
        title: None,
        thumb: None,
        more: 0,
    }
}

#[test]
fn newest_first_one_entry_per_tab() {
    let l = upsert_curtain(&upsert_curtain(&[], a()), b());
    assert_eq!(keys(&l), ["lane:x", "agent"]);
    let again = CurtainEntry {
        path: "/w/a2.html".into(),
        phase: ChipPhase::Ready,
        seq: 3,
        ..a()
    };
    let l = upsert_curtain(&l, again);
    assert_eq!(
        l.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
        ["/w/a2.html", "/w/b.html"]
    );
    assert!(l.iter().all(|e| e.phase == ChipPhase::Loading));
}

#[test]
fn ready_keeps_blank_retires_superseded_is_ignored() {
    let l = upsert_curtain(&upsert_curtain(&[], a()), b());
    let l = settle_curtain(
        &l,
        "agent",
        "/w/a.html",
        Some(&ReadyPage {
            title: "Game".into(),
            thumb: String::new(),
        }),
    );
    let agent = l.iter().find(|e| e.key == "agent").expect("kept");
    assert_eq!(
        (agent.phase, agent.title.as_deref(), agent.thumb.as_deref()),
        (ChipPhase::Ready, Some("Game"), None)
    );
    assert_eq!(
        keys(&settle_curtain(&l, "lane:x", "/w/b.html", None)),
        ["agent"]
    );
    assert_eq!(settle_curtain(&l, "agent", "/w/old.html", None), l);
    assert_eq!(settle_curtain(&l, "nope", "/w/a.html", None), l);
}

#[test]
fn a_ready_entry_outranks_a_newer_spinner() {
    let l = settle_curtain(
        &upsert_curtain(&[], a()),
        "agent",
        "/w/a.html",
        Some(&ReadyPage::default()),
    );
    let l = upsert_curtain(&l, b());
    let v = chip_view(&l);
    assert_eq!(
        (v.head.map(|e| e.key.as_str()), v.more, v.ready),
        (Some("agent"), 1, 1)
    );
    let empty = drop_curtain(&drop_curtain(&l, "agent"), "lane:x");
    let v = chip_view(&empty);
    assert_eq!((v.head, v.more, v.ready), (None, 0, 0));
}

#[test]
fn head_chip_carries_the_count() {
    assert_eq!(head_chip(&[]), None);
    let first = head_chip(&upsert_curtain(&[], a())).expect("one");
    assert_eq!(
        first,
        ChipState {
            label: "a.html".into(),
            ..state(ChipPhase::Loading, "/w/a.html")
        }
    );
    let page = ReadyPage {
        title: "Game".into(),
        thumb: "data:image/png;base64,AA".into(),
    };
    let l = settle_curtain(&upsert_curtain(&[], a()), "agent", "/w/a.html", Some(&page));
    let head = head_chip(&upsert_curtain(&l, b())).expect("two");
    assert_eq!(
        head,
        ChipState {
            phase: ChipPhase::Ready,
            label: "a.html".into(),
            path: "/w/a.html".into(),
            title: Some("Game".into()),
            thumb: Some("data:image/png;base64,AA".into()),
            more: 1,
        }
    );
}

#[test]
fn labels_name_the_file_or_host() {
    assert_eq!(curtain_label(r"C:\work\game\index.html"), "index.html");
    assert_eq!(curtain_label("/tmp/x.pdf"), "x.pdf");
    assert_eq!(curtain_label("http://localhost:5173/app"), "localhost:5173");
    assert_eq!(
        curtain_label("  HTTPS://user:pw@Example.COM:443?q=1  "),
        "example.com"
    );
    assert_eq!(curtain_label("/w/dir/"), "dir");
    assert_eq!(curtain_label("http://"), "http://");
    assert_eq!(curtain_label(""), "");
}

#[test]
fn tier_and_motion() {
    assert_eq!(probe_concurrency(PerfTier::Full), 3);
    assert_eq!(probe_concurrency(PerfTier::Ultra), 3);
    assert_eq!(probe_concurrency(PerfTier::Cinematic), 3);
    assert_eq!(probe_concurrency(PerfTier::Reduced), 2);
    assert_eq!(probe_concurrency(PerfTier::Minimal), 1);
    assert_eq!(
        curtain_motion(PerfTier::Full, MotionPreference::Reduce),
        CurtainMotion::Still
    );
    assert_eq!(
        curtain_motion(PerfTier::Minimal, MotionPreference::NoPreference),
        CurtainMotion::Still
    );
    assert_eq!(
        curtain_motion(PerfTier::Reduced, MotionPreference::NoPreference),
        CurtainMotion::Calm
    );
    assert_eq!(
        curtain_motion(PerfTier::Ultra, MotionPreference::NoPreference),
        CurtainMotion::Full
    );
}

#[test]
fn a_tab_key_names_its_chip_target() {
    assert_eq!(chip_target("agent"), Some("main"));
    assert_eq!(chip_target("lane:abc"), Some("abc"));
    for key in ["lane:", "yours", "plugin:x", "asklucid"] {
        assert_eq!(chip_target(key), None, "{key}");
    }
}

#[test]
fn one_wording() {
    let ready = chip_text(&ChipState {
        title: Some("Game".into()),
        more: 2,
        ..state(ChipPhase::Ready, "a.html")
    });
    assert_eq!(
        (ready.k, ready.name.as_str(), ready.tip_title),
        ("Preview ready", "Game", "Open the preview")
    );
    assert_eq!(ready.aria, "Open the preview of Game, 2 more waiting");
    assert_eq!(
        ready.tip_desc,
        "Game rendered. Click to swing the Preview panel out on its own tab. 2 more waiting."
    );
    let loading = chip_text(&state(ChipPhase::Loading, "a.html"));
    assert_eq!(
        (loading.k, loading.name.as_str(), loading.tip_title),
        ("Preparing preview", "a.html", "Preparing a preview")
    );
    assert_eq!(loading.aria, "Preparing a preview of a.html");
    assert_eq!(
        loading.tip_desc,
        "a.html is loading out of sight. It appears here only if it renders; a blank or failed page is never shown."
    );
    assert_eq!(
        chip_text(&state(ChipPhase::Ready, "b.html")).aria,
        "Open the preview of b.html"
    );
}

#[test]
fn a_hidden_lane_chip_stays_hidden_for_the_same_page() {
    let hidden = Some("games/a.html");
    for phase in [ChipPhase::Loading, ChipPhase::Ready] {
        assert_eq!(
            chip_after_hide(hidden, Some(state(phase, "games/a.html"))),
            (None, hidden)
        );
    }
    let other = state(ChipPhase::Ready, "games/b.html");
    assert_eq!(
        chip_after_hide(hidden, Some(other.clone())),
        (Some(other), None)
    );
    assert_eq!(chip_after_hide(hidden, None), (None, hidden));
    let same = state(ChipPhase::Ready, "games/a.html");
    assert_eq!(
        chip_after_hide(None, Some(same.clone())),
        (Some(same), None)
    );
}

#[test]
fn the_swing_hinges_near_the_chip() {
    let panel = Rect {
        left: 600.0,
        top: 40.0,
        width: 500.0,
        height: 700.0,
    };
    let chip = |left, top, width, height| {
        Some(Rect {
            left,
            top,
            width,
            height,
        })
    };
    assert_eq!(
        swing_origin(chip(520.0, 60.0, 60.0, 40.0), panel),
        (0.0, 40.0)
    );
    assert_eq!(
        swing_origin(chip(700.0, 300.0, 20.0, 20.0), panel),
        (110.0, 270.0)
    );
    assert_eq!(
        swing_origin(chip(5000.0, 5000.0, 1.0, 1.0), panel),
        (500.0, 700.0)
    );
    assert_eq!(swing_origin(None, panel), (0.0, 0.0));
    assert_eq!(
        swing_origin(
            chip(700.0, 300.0, 20.0, 20.0),
            Rect {
                width: 0.0,
                ..panel
            }
        ),
        (0.0, 0.0)
    );
}
