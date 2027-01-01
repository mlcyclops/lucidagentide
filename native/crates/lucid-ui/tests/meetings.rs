// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Meetings panel (`openMeetings`, app.ts) driven through the `meetings` area against a fake
//! engine (COLLAB-221..228, 230..244, APPA-142..145, APPB-469, APPB-477).

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Requests,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::ToastStack;
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(520.0, 820.0);
const NARROW: Vec2 = Vec2::new(376.0, 600.0);
const FILE: &str = "2026-09-18_14-05_zoom.json.enc";
const TASK: &str = "Operator to draft the pricing page";
const OLD_TASK: &str = "Send the draft to legal";
/// The pairing bearer the fake Hub hands out.
const TOKEN: &str = "mt_b3arer_s3cret_0000";

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Held(EngineReply, String);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

#[derive(Debug, Default)]
struct World {
    /// Keys merged over the list view.
    over: Value,
    /// Keys merged over the detail reply.
    detail: Value,
    /// `error` of a refused claim.
    refuse_pair: Option<&'static str>,
    refuse_store: bool,
    refuse_mark: Option<&'static str>,
    /// The path that answers HTTP 500.
    broken: Option<&'static str>,
    /// Keep the next answer of this path instead of giving it.
    hold: Option<&'static str>,
    held: Vec<Held>,
    calls: Vec<(String, String)>,
    marked: bool,
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<World>>);

fn merge(mut base: Value, over: &Value) -> Value {
    if let Value::Object(over) = over {
        for (k, v) in over {
            base[k] = v.clone();
        }
    }
    base
}

impl World {
    fn view(&self) -> Value {
        let open = if self.marked {
            json!([])
        } else {
            json!([{"id": "t1", "todo": TASK, "meetingDate": "2026-09-18", "app": "zoom",
                    "meetingFile": FILE, "done": false}])
        };
        merge(
            json!({"installed": true, "paired": true, "locked": false, "total": 1, "limit": 50,
                   "offset": 0, "openTodos": open, "upcoming": null, "error": null,
                   "dashboardUrl": "http://127.0.0.1:5123/",
                   "rows": [{"filename": FILE, "date": "2026-09-18 14:05", "app": "zoom",
                             "title": "Pricing sync", "duration": "42m", "todos": 2,
                             "hasVideo": true}]}),
            &self.over,
        )
    }

    fn detail(&self) -> Value {
        merge(
            json!({"ok": true, "locked": false, "error": null, "meeting": {
                "filename": FILE, "app": "zoom", "title": "Pricing sync",
                "start": "2026-09-18T14:05:00", "end": "2026-09-18T14:47:00",
                "notes": "## Summary\nWe agreed the new tiering.\n\n## Decisions\n- Ship tier 3 in October\n",
                "todos": [TASK, OLD_TASK], "hasVideo": false}}),
            &self.detail,
        )
    }
}

fn envelope(data: &Value) -> String {
    json!({"ok": true, "data": data}).to_string()
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let body = call.body.clone().unwrap_or_default();
        let mut w = lock(&self.0);
        w.calls.push((call.path.clone(), body));
        let route = call.path.split('?').next().unwrap_or_default();
        let answer = match route {
            r if w.broken == Some(r) => Err(EngineError::Failed("HTTP 500".into())),
            "/api/meetings" => Ok(envelope(&w.view())),
            "/api/meetings/detail" => Ok(envelope(&w.detail())),
            "/api/meetings/todo" => Ok(envelope(&if let Some(why) = w.refuse_mark {
                json!({"ok": false, "todo": null, "error": why})
            } else {
                w.marked = true;
                json!({"ok": true, "todo": null, "error": null})
            })),
            "/api/meetings/pair" => Ok(envelope(&if let Some(why) = w.refuse_pair {
                json!({"ok": false, "error": why, "token": "", "vaultRef": "meeting_hub_token"})
            } else {
                w.over["paired"] = json!(true);
                json!({"ok": true, "error": null, "token": TOKEN, "vaultRef": "meeting_hub_token"})
            })),
            "/api/vault/put" => Ok(if w.refuse_store {
                r#"{"ok":false,"error":"no OS secret store."}"#.to_owned()
            } else {
                envelope(&json!({"ref": "meeting_hub_token"}))
            }),
            other => Err(EngineError::Failed(format!("unexpected {other}"))),
        };
        if w.hold == Some(route)
            && let Ok(body) = &answer
        {
            w.hold = None;
            w.held.push(Held(reply, body.clone()));
            return;
        }
        drop(w);
        reply(answer);
    }

    fn is_running(&self) -> bool {
        true
    }
}

impl Fake {
    fn with(change: impl FnOnce(&mut World)) -> Self {
        let fake = Self::default();
        change(&mut lock(&fake.0));
        fake
    }

    fn paths(&self, start: &str) -> Vec<String> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p.split('?').next() == Some(start))
            .map(|(p, _)| p.clone())
            .collect()
    }

    fn bodies(&self, path: &str) -> Vec<Value> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| serde_json::from_str(b).expect("body"))
            .collect()
    }

    fn release(&self) {
        let held = std::mem::take(&mut lock(&self.0).held);
        for Held(reply, body) in held {
            reply(Ok(body));
        }
    }
}

struct State {
    area: Box<dyn Area>,
    requests: Requests,
    toasts: ToastStack,
    said: Vec<String>,
    engine: Fake,
    palette: &'static Palette,
    /// The panel is on screen.
    shown: bool,
}

fn harness_at(engine: Fake, theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let state = State {
        area: lucid_ui::areas::create(AreaId::Meetings),
        requests: Requests::default(),
        toasts: ToastStack::default(),
        said: Vec::new(),
        engine,
        palette: theme::palette(theme_id).expect("theme"),
        shown: true,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, s: &mut State| {
                theme::apply(ui.ctx(), s.palette);
                let time = ui.input(|i| i.time);
                let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine).with_time(time);
                s.area.background(&ctx);
                let frame = egui::Frame::new().fill(ui.visuals().panel_fill);
                egui::CentralPanel::default().frame(frame).show(ui, |ui| {
                    if s.shown {
                        s.area.ui(ui, &ctx);
                    }
                });
                for t in s.requests.take_toasts() {
                    s.said.push(format!("{t:?}"));
                    s.toasts.push(t);
                }
                s.toasts.show(ui.ctx(), s.palette);
            },
            state,
        );
    h.run_steps(4);
    h
}

fn harness(engine: Fake) -> Harness<'static, State> {
    harness_at(engine, "lucid-dark", WIDE)
}

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn has(h: &Harness<'static, State>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

fn mentions(h: &Harness<'static, State>, part: &str) -> bool {
    h.query_by_label_contains(part).is_some()
}

fn said(h: &Harness<'static, State>, part: &str) -> bool {
    h.state().said.iter().any(|t| t.contains(part))
}

fn type_into(h: &mut Harness<'static, State>, name: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, name).focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, name)
        .type_text(text);
    h.run_steps(2);
}

#[test]
fn a_meeting_opens_with_its_summary_decisions_and_action_items() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    assert_eq!(engine.paths("/api/meetings"), ["/api/meetings?limit=50"]);
    assert!(has(&h, "1 meeting"));
    assert!(mentions(&h, "Pick a meeting to see its notes"));
    click(&mut h, "Pricing sync");
    assert_eq!(
        engine.paths("/api/meetings/detail"),
        [format!("/api/meetings/detail?file={FILE}")]
    );
    assert!(mentions(&h, "We agreed the new tiering."));
    assert!(has(&h, "Ship tier 3 in October"));
    assert!(has(&h, &format!("{TASK} (open)")));
    assert!(has(&h, &format!("{OLD_TASK} (done)")));
}

#[test]
fn the_detail_says_it_is_reading_until_the_reply_lands() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    lock(&engine.0).hold = Some("/api/meetings/detail");
    click(&mut h, "Pricing sync");
    assert!(mentions(&h, "Reading the meeting"));
    engine.release();
    h.run_steps(4);
    assert!(!mentions(&h, "Reading the meeting"));
    assert!(mentions(&h, "We agreed the new tiering."));
}

#[test]
fn an_action_item_is_marked_done_once_and_a_refusal_says_why() {
    let engine = Fake::with(|w| w.refuse_mark = Some("the ledger is read-only"));
    let mut h = harness(engine.clone());
    click(&mut h, "Pricing sync");
    click(&mut h, &format!("{TASK} (open)"));
    assert!(said(&h, "the ledger is read-only"));
    assert!(has(&h, &format!("{TASK} (open)")));
    lock(&engine.0).refuse_mark = None;
    h.state_mut().toasts = ToastStack::default();
    h.run_steps(2);
    lock(&engine.0).hold = Some("/api/meetings/todo");
    click(&mut h, &format!("{TASK} (open)"));
    click(&mut h, &format!("{TASK} (open)"));
    assert_eq!(
        engine.bodies("/api/meetings/todo").len(),
        2,
        "one per press"
    );
    assert_eq!(
        engine.bodies("/api/meetings/todo")[1],
        json!({"id": "t1", "done": true})
    );
    engine.release();
    h.run_steps(6);
    assert!(has(&h, &format!("{TASK} (done)")));
}

#[test]
fn typing_searches_once_after_a_pause_and_refresh_rereads_both_panes() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    click(&mut h, "Pricing sync");
    lock(&engine.0).over = json!({"rows": [], "total": 0});
    h.get_by_role_and_label(Role::TextInput, "Search meetings")
        .focus();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Search meetings")
        .type_text("tier & co");
    h.run_steps(1);
    assert_eq!(engine.paths("/api/meetings").len(), 1, "debounced");
    h.run_steps(10);
    assert_eq!(
        engine.paths("/api/meetings")[1],
        "/api/meetings?limit=50&q=tier%20%26%20co"
    );
    assert!(mentions(&h, "No meeting matches \"tier & co\"."));
    let before = engine.paths("/api/meetings").len();
    click(&mut h, "Refresh");
    assert_eq!(engine.paths("/api/meetings").len(), before + 1);
}

#[test]
fn a_refused_action_item_under_a_locked_hub_takes_the_notes_off_screen() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    click(&mut h, "Pricing sync");
    assert!(mentions(&h, "We agreed the new tiering."));
    {
        let mut w = lock(&engine.0);
        w.refuse_mark = Some("the Hub vault is locked");
        w.over = json!({"locked": true});
        w.detail = json!({"locked": true, "meeting": null});
    }
    click(&mut h, &format!("{TASK} (open)"));
    h.run_steps(6);
    assert!(said(&h, "the Hub vault is locked"));
    assert!(!mentions(&h, "We agreed the new tiering."));
}

#[test]
fn locking_the_hub_takes_the_open_notes_off_screen() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    click(&mut h, "Pricing sync");
    assert!(mentions(&h, "We agreed the new tiering."));
    lock(&engine.0).over = json!({"locked": true});
    click(&mut h, "Refresh");
    h.run_steps(6);
    assert!(!mentions(&h, "We agreed the new tiering."));
}

#[test]
fn a_closed_panel_reads_nothing_and_reopening_reads_again() {
    let engine = Fake::default();
    let mut h = harness(engine.clone());
    h.state_mut().shown = false;
    h.run_steps(400);
    assert_eq!(engine.paths("/api/meetings").len(), 1);
    h.state_mut().shown = true;
    h.run_steps(3);
    assert_eq!(engine.paths("/api/meetings").len(), 2);
}

#[test]
fn an_unanswered_read_is_said_not_shown_as_an_empty_library() {
    let engine = Fake::with(|w| w.hold = Some("/api/meetings"));
    let mut h = harness(engine.clone());
    assert!(mentions(&h, "Reading your meetings"));
    h.run_steps(320);
    assert!(has(&h, "The engine did not answer."));
    assert!(!mentions(&h, "No meetings recorded yet"));
    // The late reply is dropped.
    engine.release();
    h.run_steps(4);
    assert!(!has(&h, "Pricing sync"));
}

#[test]
fn a_failed_read_names_the_failure() {
    let h = harness(Fake::with(|w| w.broken = Some("/api/meetings")));
    assert!(mentions(&h, "HTTP 500"));
    assert!(!mentions(&h, "Install Lucid Meeting Hub"));
}

#[test]
fn each_hub_state_has_its_own_words() {
    for (over, words, scope) in [
        (
            json!({"installed": false}),
            "Install Lucid Meeting Hub",
            "Hub not running",
        ),
        (
            json!({"installed": false, "error": "LUCID_MEETING_HUB_URL must be local"}),
            "LUCID_MEETING_HUB_URL must be local",
            "Hub address refused",
        ),
        (
            json!({"paired": false}),
            "Pair with your Meeting Hub.",
            "not paired",
        ),
        (
            json!({"locked": true}),
            "The Hub vault is locked.",
            "locked - metadata only",
        ),
        (
            json!({"error": "no scope"}),
            "refused that request: no scope",
            "1 meeting",
        ),
        (
            json!({"openTodos": null}),
            "open action items could not be read",
            "1 meeting",
        ),
        (
            json!({"rows": [], "total": 0}),
            "No meetings recorded yet",
            "0 meetings",
        ),
        (json!({"total": 70}), "Showing 1 of 70.", "70 meetings"),
        (
            json!({"upcoming": {"subject": "Board call", "start": "2026-09-19T09:00:00"}}),
            "Board call",
            "1 meeting",
        ),
    ] {
        let h = harness(Fake::with(|w| w.over = over));
        assert!(mentions(&h, words), "{words}");
        assert!(has(&h, scope), "{scope}");
    }
}

#[test]
fn each_detail_state_has_its_own_words() {
    for (detail, words) in [
        (
            json!({"ok": false, "locked": true, "meeting": null}),
            "Locked. Unlock the Meeting Hub",
        ),
        (
            json!({"ok": false, "meeting": null, "error": "no such meeting"}),
            "no such meeting",
        ),
        (
            json!({"meeting": {"filename": FILE, "app": "zoom", "title": "Empty", "start": "",
                               "end": "", "notes": "", "todos": [], "hasVideo": false}}),
            "The Hub extracted no notes",
        ),
    ] {
        let engine = Fake::with(|w| w.detail = detail);
        let mut h = harness(engine);
        click(&mut h, "Pricing sync");
        assert!(mentions(&h, words), "{words}");
    }
}

#[test]
fn six_digits_pair_and_the_token_goes_to_the_engine_vault() {
    let engine = Fake::with(|w| w.over = json!({"paired": false}));
    let mut h = harness(engine.clone());
    type_into(&mut h, "Six-digit pairing code", "12a34");
    click(&mut h, "Pair");
    assert!(said(&h, "Six digits"));
    assert_eq!(engine.paths("/api/meetings/pair"), Vec::<String>::new());
    h.state_mut().toasts = ToastStack::default();
    type_into(&mut h, "Six-digit pairing code", "5678");
    click(&mut h, "Pair");
    assert_eq!(
        engine.bodies("/api/meetings/pair"),
        [json!({"code": "123456"})]
    );
    assert_eq!(
        engine.bodies("/api/vault/put"),
        [
            json!({"ref": "meeting_hub_token", "kind": "apikey", "value": TOKEN,
                "label": "Lucid Meeting Hub"})
        ]
    );
    assert!(said(&h, "Paired with the Meeting Hub"));
    assert!(has(&h, "Pricing sync"));
    assert!(!said(&h, TOKEN), "no toast carries the token");
    assert!(!mentions(&h, TOKEN), "nothing on screen carries the token");
    assert!(!format!("{:?}", h.state().area).contains(TOKEN));
}

#[test]
fn a_refused_code_and_a_refused_vault_are_told_apart() {
    let engine = Fake::with(|w| {
        w.over = json!({"paired": false});
        w.refuse_pair = Some("That code has expired.");
    });
    let mut h = harness(engine.clone());
    type_into(&mut h, "Six-digit pairing code", "123456");
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(said(&h, "Pairing failed") && said(&h, "That code has expired."));
    assert_eq!(engine.paths("/api/vault/put"), Vec::<String>::new());

    lock(&engine.0).refuse_pair = None;
    lock(&engine.0).refuse_store = true;
    h.state_mut().toasts = ToastStack::default();
    type_into(&mut h, "Six-digit pairing code", "654321");
    click(&mut h, "Pair");
    assert!(said(&h, "Paired for this session only") && said(&h, "no OS secret store."));
}

fn shell(engine: Fake) -> Harness<'static, Shell> {
    let mut h = Harness::builder()
        .with_size(Vec2::new(1440.0, 900.0))
        .with_step_dt(0.05)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), Shell::new(Box::new(engine)));
    h.run_steps(4);
    h
}

fn panel_width(h: &Harness<'static, Shell>) -> f32 {
    let edge = h.get_by_label("Resize Meetings").rect();
    // Close sits 16 px inside the panel's right edge.
    h.get_by_label("Close Meetings").rect().right() + 16.0 - edge.left()
}

#[test]
fn the_rail_opens_it_close_returns_to_the_chat_and_the_edge_resizes() {
    let engine = Fake::default();
    let mut h = shell(engine.clone());
    assert!(engine.paths("/api/meetings").is_empty(), "closed: no read");
    h.get_by_label("Meetings").click();
    h.run_steps(4);
    assert_eq!(h.state().nav().main(), AreaId::Meetings);
    assert_eq!(engine.paths("/api/meetings").len(), 1);
    assert!((panel_width(&h) - 520.0).abs() < 2.0, "{}", panel_width(&h));
    let from = h.get_by_label("Resize Meetings").rect().center();
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(from - egui::vec2(100.0, 0.0));
    h.run_steps(2);
    h.drop_at(from - egui::vec2(100.0, 0.0));
    h.run_steps(4);
    assert!((panel_width(&h) - 620.0).abs() < 8.0, "{}", panel_width(&h));
    h.get_by_label("Close Meetings").click();
    h.run_steps(4);
    assert_eq!(h.state().nav().main(), AreaId::Chat);
}

/// One still of each state, under `docs/parity/evidence/`.
#[test]
fn stills() {
    let mut results = SnapshotResults::new();
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (size, tag) in [(WIDE, "wide"), (NARROW, "narrow")] {
            for row in ["COLLAB-238", "COLLAB-227"] {
                let unpaired = row == "COLLAB-227";
                let engine = Fake::with(|w| {
                    w.over = if unpaired {
                        json!({"paired": false})
                    } else {
                        json!({"upcoming": {"subject": "Board call", "start": "2026-09-19T09:00:00"}})
                    };
                });
                let mut h = harness_at(engine, theme_id, size);
                if !unpaired {
                    click(&mut h, "Pricing sync");
                }
                h.remove_cursor();
                h.run_steps(20);
                let report = audit_harness(&h);
                assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
                h.snapshot_options(
                    format!("{row}-after-{theme_id}-{tag}"),
                    &SnapshotOptions::new().output_path(out),
                );
                results.extend(h.take_snapshot_results());
            }
        }
    }
}
