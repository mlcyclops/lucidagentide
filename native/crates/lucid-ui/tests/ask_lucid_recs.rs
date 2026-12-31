// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Ask Lucid's suggestions: the pure builders, ranker and learning against goldens from the real
//! `desktop/renderer/lucid_recs.ts` (`native/fixtures/lucid-ui/ask_lucid/recs_golden.json`), the
//! context read from the engine's GET routes, and the chip row driven through the panel.

use std::fmt;
use std::sync::Mutex;

use egui::accesskit::Role;
use egui::{Event, Id, Modifiers, PointerButton, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::ask_lucid::AskLucid;
use lucid_ui::areas::ask_lucid::recs::{
    CONTEXT_PATHS, Follow, REC_MEMORY_KEY, RankOptions, Rec, RecContext, RecKind, RecLane,
    RecMemory, RecOrbit, RecSurface, SOMETHING_ELSE_TIP, candidates, context_from_bodies,
    follow_mode, followup_recs, note_miss, note_own_question, note_used, parse_memory, push_trail,
    rank, trail_rec,
};
use lucid_ui::areas::ask_lucid::wire::{ASK_PATH, ASK_SUGGESTIONS};
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineReply, Method, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::{Value as Json, json};

const GOLDEN: &str = include_str!("../../../fixtures/lucid-ui/ask_lucid/recs_golden.json");
const WIDE: Vec2 = Vec2::new(900.0, 700.0);
const NARROW: Vec2 = Vec2::new(360.0, 700.0);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");

fn golden() -> Json {
    serde_json::from_str(GOLDEN).expect("golden parses")
}

fn s(v: &Json, k: &str) -> String {
    v.get(k)
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn rec_of(v: &Json) -> Rec {
    Rec {
        id: s(v, "id"),
        kind: RecKind::parse(&s(v, "kind")).expect("kind"),
        label: s(v, "label"),
        question: s(v, "question"),
    }
}

fn recs_of(v: &Json) -> Vec<Rec> {
    v.as_array().expect("array").iter().map(rec_of).collect()
}

fn strings(v: &Json) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| x.as_str().expect("string").to_owned())
        .collect()
}

fn surfaces_of(v: &Json) -> Vec<RecSurface> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| RecSurface {
            kind: s(x, "kind"),
            title: s(x, "title"),
        })
        .collect()
}

fn context_of(v: &Json) -> RecContext {
    RecContext {
        surfaces: surfaces_of(&v["surfaces"]),
        preview_title: v["previewTitle"].as_str().map(str::to_owned),
        lanes: v["lanes"]
            .as_array()
            .expect("lanes")
            .iter()
            .map(|l| RecLane {
                name: s(l, "name"),
                status: s(l, "status"),
                waiting: l["waiting"].as_bool().expect("waiting"),
            })
            .collect(),
        orbit: v["orbit"].as_object().map(|o| RecOrbit {
            title: o["title"].as_str().expect("title").to_owned(),
            status: o["status"].as_str().expect("status").to_owned(),
            blocked: o["blocked"].as_bool().expect("blocked"),
            tasks: usize::try_from(o["tasks"].as_u64().expect("tasks")).expect("tasks"),
        }),
        session_title: s(v, "sessionTitle"),
        streaming: v["streaming"].as_bool().expect("streaming"),
        other_sessions: usize::try_from(v["otherSessions"].as_u64().expect("n")).expect("n"),
        knowledge: v["knowledge"].as_bool().expect("knowledge"),
    }
}

/// `a` and `b` equal, weights to the last bits: `serde_json` reads a float literal to within one
/// ulp (no `float_roundtrip`), so a golden `0.9500000000000001` may read as `0.95`.
fn assert_memory(a: &RecMemory, b: &RecMemory, what: &str) {
    assert_eq!(
        (a.misses, &a.missed_ids),
        (b.misses, &b.missed_ids),
        "{what}"
    );
    for (x, y) in a.weights.iter().zip(&b.weights) {
        let close = match (x, y) {
            (Some(x), Some(y)) => (x - y).abs() < 1e-12,
            (None, None) => true,
            _ => false,
        };
        assert!(close, "{what}: {:?} vs {:?}", a.weights, b.weights);
    }
}

/// A memory in its TS shape, read the way storage is.
fn memory_of(v: &Json) -> RecMemory {
    parse_memory(Some(&v.to_string()))
}

#[test]
fn candidates_match_ts() {
    let g = golden();
    for c in g["candidates"].as_array().expect("cases") {
        let name = s(c, "sig");
        let close = c["close"].as_bool().expect("close");
        let got = candidates(&context_of(&g["signals"][&name]), close);
        assert_eq!(got, recs_of(&c["out"]), "{name} close={close}");
    }
}

#[test]
fn rank_matches_ts() {
    let g = golden();
    let fallback = recs_of(&g["fallback"]);
    let trail = strings(&g["trail"]);
    for c in g["rank"].as_array().expect("cases") {
        let (sig, mem, opts) = (s(c, "sig"), s(c, "memory"), s(c, "opts"));
        let o = match opts.as_str() {
            "none" => RankOptions::default(),
            "fallback" => RankOptions {
                fallback: &fallback,
                ..RankOptions::default()
            },
            "trail" => RankOptions {
                fallback: &fallback,
                trail: Some(&trail),
                ..RankOptions::default()
            },
            "max5" => RankOptions {
                max: Some(5),
                trail: Some(&trail),
                ..RankOptions::default()
            },
            other => panic!("{other}"),
        };
        let got = rank(
            &context_of(&g["signals"][&sig]),
            &memory_of(&g["memories"][&mem]),
            o,
        );
        assert_eq!(got, recs_of(&c["out"]), "{sig}/{mem}/{opts}");
    }
}

#[test]
fn learning_steps_match_ts() {
    let g = golden();
    let busy = context_of(&g["signals"]["busy"]);
    let fallback = recs_of(&g["fallback"]);
    let shown = recs_of(&g["shown"]);
    assert_eq!(
        rank(&busy, &RecMemory::default(), RankOptions::default()),
        shown
    );
    let mut m = RecMemory::default();
    for (i, st) in g["steps"].as_array().expect("steps").iter().enumerate() {
        let op = s(st, "op");
        let with_fallback = RankOptions {
            fallback: &fallback,
            ..RankOptions::default()
        };
        m = match (op.as_str(), i) {
            ("miss", 0 | 1) => note_miss(&m, &rank(&busy, &m, RankOptions::default())),
            ("miss", 5..=8) => note_miss(&m, &rank(&busy, &m, with_fallback)),
            ("miss", _) => note_miss(
                &m,
                &[Rec {
                    id: format!("x:{}", i - 22),
                    kind: RecKind::Orbit,
                    label: String::new(),
                    question: String::new(),
                }],
            ),
            ("miss_empty", _) => note_miss(&m, &[]),
            ("own" | "own_again", _) => note_own_question(&m),
            ("used", 9) => note_used(&m, &shown[0]),
            ("used", _) => note_used(&m, &shown[1]),
            (other, _) => panic!("{other}"),
        };
        assert_memory(&m, &memory_of(&st["memory"]), &format!("step {i} {op}"));
        assert_eq!(follow_mode(&m).as_str(), s(st, "follow"), "step {i}");
    }
}

#[test]
fn parse_memory_matches_ts() {
    for c in golden()["parse"].as_array().expect("cases") {
        let text = c["text"].as_str();
        let got = parse_memory(text);
        assert_memory(&got, &memory_of(&c["out"]), &format!("{text:?}"));
    }
}

#[test]
fn memory_round_trips_through_storage() {
    let g = golden();
    for st in g["steps"].as_array().expect("steps") {
        let m = memory_of(&st["memory"]);
        assert_memory(&parse_memory(Some(&m.to_json())), &m, "round trip");
    }
}

#[test]
fn trail_and_followups_match_ts() {
    let g = golden();
    for c in g["push"].as_array().expect("push") {
        assert_eq!(
            push_trail(&strings(&c["trail"]), &s(c, "kind")),
            strings(&c["out"])
        );
    }
    for c in g["trailRecs"].as_array().expect("trailRecs") {
        let want = (!c["out"].is_null()).then(|| rec_of(&c["out"]));
        assert_eq!(
            trail_rec(&strings(&c["trail"]), &surfaces_of(&c["open"])),
            want
        );
    }
    let qs = [
        "Why did lane tests fail?".to_owned(),
        "What should builder do next, and in which order should the three of them run? Tell me all of it now".to_owned(),
    ];
    assert_eq!(followup_recs(&qs), recs_of(&g["followups"]));
}

#[test]
fn constants_match_ts() {
    let g = golden();
    assert_eq!(g["key"], REC_MEMORY_KEY);
    assert_eq!(g["limits"]["shown"], 3);
    for k in RecKind::ALL {
        assert_eq!(
            g["base"][k.as_str()].as_f64(),
            Some(k.base_priority()),
            "{k:?}"
        );
    }
}

// ── the context from the engine ─────────────────────────────────────────────────────────────

fn bodies() -> [String; 5] {
    let ok = |d: Json| json!({ "ok": true, "data": d }).to_string();
    [
        ok(json!({ "lanes": [
            { "id": "l1", "name": "api", "status": "idle", "pendingApproval": { "tool": "bash" } },
            { "id": "l2", "name": "", "status": "Error: exited" },
            { "id": "l3", "name": "tests", "status": "working" }
        ], "resources": {} })),
        ok(
            json!({ "goal": { "title": "Ship it", "status": "active", "blockedReason": "waiting on CI", "tasks": [{}, {}] } }),
        ),
        ok(json!({ "kgs": [{ "id": "k" }], "activeId": "k" })),
        ok(
            json!({ "sessions": [{ "id": "s1", "title": "Port the dock" }, { "id": "s2", "title": "Other" }, { "id": "s3", "title": "Third" }] }),
        ),
        ok(json!({ "busy": null, "sessionId": "s1" })),
    ]
}

#[test]
fn context_reads_the_engine_routes() {
    let b = bodies();
    let got = context_from_bodies(b.each_ref().map(|s| Some(s.as_str()))).expect("context");
    assert_eq!(
        got.lanes,
        [
            RecLane {
                name: "api".into(),
                status: "idle".into(),
                waiting: true
            },
            RecLane {
                name: "an agent".into(),
                status: "Error: exited".into(),
                waiting: false
            },
            RecLane {
                name: "tests".into(),
                status: "working".into(),
                waiting: false
            },
        ]
    );
    assert_eq!(
        got.orbit,
        Some(RecOrbit {
            title: "Ship it".into(),
            status: "active".into(),
            blocked: true,
            tasks: 2
        })
    );
    assert!(got.knowledge);
    assert_eq!(got.session_title, "Port the dock");
    assert!(!got.streaming);
    assert_eq!(got.other_sessions, 2);
    assert!(got.surfaces.is_empty() && got.preview_title.is_none());
    // Failed calls and bodies that are not `{ data }` read as nothing.
    assert_eq!(
        context_from_bodies([None, Some("not json"), Some("{\"ok\":false}"), None, None]),
        Some(RecContext::default())
    );
    // A `lanes` the app's `.map` would throw on: no context, so no suggestions at all.
    for lanes in [r#"{"lanes":{}}"#, r#"{"lanes":"x"}"#, r#"{"lanes":[null]}"#] {
        let fleet = format!(r#"{{"ok":true,"data":{lanes}}}"#);
        assert_eq!(
            context_from_bodies([Some(&fleet), None, None, None, None]),
            None,
            "{lanes}"
        );
    }
}

// ── the chip row through the panel ───────────────────────────────────────────────────────────

/// The route's last NDJSON line (`stream: true`).
const REPLY: &str = r#"{"type":"reply","data":{"ok":true,"reply":"Two agents are on it.","model":"claude-haiku-4-5","followups":["Why did lane tests fail?","What should builder do next?"]}}"#;

/// Answers the context routes with [`bodies`] and every question with [`REPLY`].
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<EngineCall>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = match CONTEXT_PATHS.iter().position(|p| *p == call.path) {
            Some(i) => bodies()[i].clone(),
            None => REPLY.to_owned(),
        };
        self.calls.lock().expect("lock").push(call);
        reply(Ok(body));
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn questions(&self) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.method == Method::Post && c.path == ASK_PATH)
            .map(|c| {
                let v: Json = serde_json::from_str(c.body.as_deref().expect("body")).expect("json");
                s(&v, "text")
            })
            .collect()
    }

    /// Context reads (the attachment policy read is not one).
    fn gets(&self) -> usize {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.method == Method::Get && c.path != "/api/attachments/policy")
            .count()
    }
}

struct App {
    panel: AskLucid,
    /// The panel is hidden: only the window's per-frame flush runs, as in `window::show`.
    hidden: bool,
    engine: Fake,
    requests: Requests,
    palette: &'static Palette,
}

fn harness_with(palette: &'static Palette, size: Vec2) -> Harness<'static, App> {
    let app = App {
        panel: AskLucid::new(),
        hidden: false,
        engine: Fake::default(),
        requests: Requests::default(),
        palette,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut App| {
            theme::apply(ui.ctx(), app.palette);
            if app.hidden {
                app.panel.recs_mut().flush(ui);
                return;
            }
            let ctx = AreaCtx::new(app.palette, &app.requests, &app.engine);
            app.panel.show(ui, &ctx);
        },
        app,
    );
    h.run();
    h
}

fn harness() -> Harness<'static, App> {
    harness_with(theme::lucid_dark(), WIDE)
}

fn stored(h: &Harness<'_, App>) -> RecMemory {
    let text = h
        .ctx
        .data_mut(|d| d.get_persisted::<String>(Id::unique(REC_MEMORY_KEY)));
    parse_memory(text.as_deref())
}

fn has(h: &Harness<'_, App>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

#[test]
fn chips_follow_the_context_and_ask_their_question() {
    let mut h = harness();
    assert_eq!(h.state().engine.gets(), CONTEXT_PATHS.len());
    for label in [
        "What is api waiting on?",
        "Why did an agent fail?",
        "What is blocking the orbit goal?",
    ] {
        h.get_by_role_and_label(Role::Button, label);
    }
    h.get_by_role_and_label(Role::Button, "Something else");
    // The welcome lists the suggestions' questions first, then fixed ones up to four.
    h.get_by_role_and_label(
        Role::Button,
        "What is agent \"api\" waiting for, and should I approve it?",
    );
    h.get_by_role_and_label(Role::Button, ASK_SUGGESTIONS[0]);
    assert!(!has(&h, ASK_SUGGESTIONS[1]));

    h.get_by_role_and_label(Role::Button, "What is api waiting on?")
        .click();
    h.run();
    assert_eq!(
        h.state().engine.questions(),
        ["What is agent \"api\" waiting for, and should I approve it?"]
    );
    let m = stored(&h);
    assert_eq!(m.weight(RecKind::Approval), 1.15);
    assert_eq!(follow_mode(&m), Follow::Normal);
    // The reply's follow-ups replace the set.
    h.get_by_role_and_label(Role::Button, "Why did lane tests fail?");
    h.get_by_role_and_label(Role::Button, "What should builder do next?");
    assert!(!has(&h, "What is api waiting on?"));
    h.get_by_role_and_label(Role::Button, "Why did lane tests fail?")
        .click();
    h.run();
    assert_eq!(h.state().engine.questions()[1], "Why did lane tests fail?");
    assert_eq!(stored(&h).weight(RecKind::Followup), 1.15);
}

#[test]
fn something_else_is_a_miss_and_follows_closer() {
    let mut h = harness();
    let before = h.state().engine.gets();
    h.get_by_role_and_label(Role::Button, "Something else")
        .click();
    h.run();
    let m = stored(&h);
    assert_eq!(follow_mode(&m), Follow::Close);
    assert_eq!(
        m.missed_ids,
        ["approval:api", "failure:an-agent", "orbit:blocked-ship-it"]
    );
    assert_eq!(m.weight(RecKind::Approval), 0.9);
    assert_eq!(h.state().engine.gets(), before + CONTEXT_PATHS.len());
    assert!(
        !has(&h, "What is api waiting on?"),
        "a missed one is not reshown"
    );
    h.get_by_role_and_label(Role::Button, "What is my agent working on?");
    // Typing a question of one's own ends the run of misses, weights stay.
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Ask Lucid")
        .type_text("my own");
    h.run();
    h.get_by_role_and_label(Role::Button, "Ask").click();
    h.run();
    let m = stored(&h);
    assert_eq!((m.misses, m.missed_ids.len()), (0, 0));
    assert_eq!(m.weight(RecKind::Approval), 0.9);
}

#[test]
fn hiding_an_untouched_set_after_4_s_is_a_miss() {
    let mut h = harness();
    h.state_mut().panel.close();
    h.state_mut().hidden = true;
    h.run();
    assert_eq!(stored(&h).misses, 0, "hidden at once: not read, not a miss");
    h.state_mut().hidden = false;
    h.state_mut().panel.open();
    h.run();
    for _ in 0..20 {
        h.step();
    }
    h.state_mut().panel.close();
    h.state_mut().hidden = true;
    h.run();
    assert_eq!(stored(&h).misses, 1);
}

#[test]
fn memory_is_read_back_from_storage() {
    let mut h = harness();
    let m = RecMemory {
        misses: 3,
        ..RecMemory::default()
    };
    // A second panel in the same egui context starts from what the first stored.
    h.ctx.data_mut(|d| {
        d.insert_persisted(Id::unique(REC_MEMORY_KEY), m.to_json());
    });
    h.state_mut().panel = AskLucid::new();
    h.run();
    assert_eq!(h.state_mut().panel.recs_mut().follow(), Follow::Lost);
}

#[test]
fn a_chip_replaced_between_press_and_release_is_not_clicked() {
    let mut h = harness();
    let at = h
        .get_by_role_and_label(Role::Button, "What is api waiting on?")
        .rect()
        .left_center()
        + Vec2::new(8.0, 0.0);
    let button = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.input_mut().events.push(Event::PointerMoved(at));
    h.input_mut().events.push(button(true));
    h.run();
    // New suggestions arrive while the button is down; another one now sits under it.
    h.state_mut()
        .panel
        .recs_mut()
        .answered(&["Something new arrived?".to_owned()]);
    h.run();
    h.input_mut().events.push(button(false));
    h.run();
    assert_eq!(h.state().engine.questions(), Vec::<String>::new());
}

#[test]
fn chips_take_new_rows_and_nothing_leaves_a_narrow_panel() {
    let h = harness_with(theme::lucid_dark(), NARROW);
    let edge = NARROW.x;
    let mut rows: Vec<f32> = Vec::new();
    for label in [
        "What is api waiting on?",
        "Why did an agent fail?",
        "What is blocking the orbit goal?",
        "Something else",
    ] {
        let rect = h.get_by_role_and_label(Role::Button, label).rect();
        assert!(rect.min.x >= 0.0 && rect.max.x <= edge, "{label}: {rect:?}");
        assert!(rect.width() > 60.0, "{label} is squeezed: {rect:?}");
        rows.push(rect.min.y);
    }
    rows.dedup();
    assert!(rows.len() > 1, "one row holds all chips: {rows:?}");
    // The row under them kept its width too: "Ask" is reachable.
    let ask = h.get_by_role_and_label(Role::Button, "Ask").rect();
    assert!(ask.max.x <= edge, "Ask ends at {}", ask.max.x);
}

#[test]
fn a_pipe_in_a_question_stays_in_the_tooltip_body() {
    let mut h = harness();
    h.state_mut()
        .panel
        .recs_mut()
        .answered(&["Is a|b done?".to_owned()]);
    h.run();
    h.query_all_by_label("Is a|b done?")
        .last()
        .expect("chip")
        .hover();
    for _ in 0..4 {
        h.step();
    }
    h.run();
    assert!(!has(&h, "Is a"), "the text before | is not a title");
}

#[test]
fn something_else_explains_itself() {
    let mut h = harness();
    h.get_by_role_and_label(Role::Button, "Something else")
        .hover();
    for _ in 0..4 {
        h.step();
    }
    h.run();
    assert!(
        h.query_all_by_label_contains(&SOMETHING_ELSE_TIP[..20])
            .next()
            .is_some()
    );
}

fn evidence(
    row: &str,
    theme_id: &str,
    size: Vec2,
    setup: fn(&mut Harness<'_, App>),
) -> SnapshotResults {
    let palette = theme::palette(theme_id).expect("theme");
    let mut h = harness_with(palette, size);
    setup(&mut h);
    let width = if size.x > 500.0 { "wide" } else { "narrow" };
    let name = format!("{row}-after-{theme_id}-{width}");
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
    h.take_snapshot_results()
}

fn followed_up(h: &mut Harness<'_, App>) {
    h.get_by_role_and_label(Role::Button, "What is api waiting on?")
        .click();
    h.run();
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for size in [WIDE, NARROW] {
            results.extend(evidence("ASK-020", theme_id, size, |_| {}));
            results.extend(evidence("ASK-032", theme_id, size, followed_up));
        }
    }
    results.unwrap();
}

/// "Dialog" and "Window" are what the screen reader calls an unnamed region, not places to offer.
#[test]
fn unnamed_regions_are_not_offered_by_name() {
    for region in ["Dialog", "Window"] {
        let trail = vec![region.to_owned(); 3];
        assert_eq!(trail_rec(&trail, &[]), None, "{region}");
    }
    let ctx = RecContext {
        surfaces: vec![RecSurface {
            kind: "Dialog".to_owned(),
            title: String::new(),
        }],
        ..RecContext::default()
    };
    let labels: Vec<String> = candidates(&ctx, false)
        .into_iter()
        .map(|r| r.label)
        .collect();
    assert!(
        labels.contains(&"Explain this dialog".to_owned()),
        "{labels:?}"
    );
}
