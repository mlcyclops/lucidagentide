// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Builder and "Schedule this Agent" against a fake engine that answers the real route
//! shapes (`native/fixtures/lucid-ui/fleet/builder/`): snapshot evidence and a box audit in Lucid
//! Dark and Lucid Light, wide and narrow, plus the writes each control sends.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const STATUS: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_populated.json");
const BOARDS: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_two.json");
const LIST: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/list.json");
const SPEC: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/spec.json");
const TRACES: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/traces.json");
const JOBS: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/jobs.json");

/// Every call the area made: method, path, body.
type Calls = Arc<Mutex<Vec<(Method, String, Option<String>)>>>;

/// Answers each call from the fixtures, synchronously, and records every call.
#[derive(Debug)]
struct FakeEngine {
    agents: Agents,
    calls: Calls,
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls
            .lock()
            .expect("lock")
            .push((call.method, call.path.clone(), call.body.clone()));
        let path = call.path.split('?').next().unwrap_or_default();
        let body = match (call.method, path) {
            (Method::Get, "/api/fleet/status") => Some(STATUS),
            (Method::Get, "/api/fleet/boards") => Some(BOARDS),
            (Method::Get, "/api/agent") if self.agents == Agents::Down => None,
            (Method::Get, "/api/agent") if call.path.contains("id=") => Some(SPEC),
            (Method::Get, "/api/agent") => Some(LIST),
            (Method::Get, "/api/agent/traces") => Some(TRACES),
            (Method::Get, "/api/jobs") => Some(JOBS),
            (Method::Post, "/api/agent") => Some(r#"{"ok":true,"data":{"saved":true}}"#),
            (Method::Post, _) => Some(r#"{"ok":true,"data":{}}"#),
            _ => None,
        };
        reply(
            body.map(str::to_owned)
                .ok_or(EngineError::Failed("offline".into())),
        );
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// Whether `/api/agent` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agents {
    Up,
    Down,
}

struct State {
    area: Box<dyn Area>,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
}

/// A Fleet area with the Agent Builder opened from the header.
fn harness(theme_id: &str, size: Vec2, agents: Agents) -> (Harness<'static, State>, Calls) {
    let calls = Calls::default();
    let state = State {
        area: fleet::area(),
        engine: FakeEngine {
            agents,
            calls: Arc::clone(&calls),
        },
        palette: theme::palette(theme_id).expect("theme"),
        applied: false,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_max_steps(16)
        .build_ui_state(
            |ui, s: &mut State| {
                let requests = Requests::default();
                if !s.applied {
                    theme::apply(ui.ctx(), s.palette);
                    s.applied = true;
                }
                let ctx = AreaCtx::new(s.palette, &requests, &s.engine);
                egui::Frame::new()
                    .fill(s.palette.color("bg-1").unwrap_or_default())
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        s.area.ui(ui, &ctx);
                    });
            },
            state,
        );
    h.run();
    h.get_by_label("Agent Builder").click();
    h.run();
    (h, calls)
}

/// The input (not its visible label) named `label`.
fn input<'a>(h: &'a Harness<'static, State>, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_label(label)
        .find(|n| n.accesskit_node().role() != egui::accesskit::Role::Label)
        .unwrap_or_else(|| panic!("no input named {label}"))
}

/// Presses a toolbar button, through More when the narrow bar moved it there.
fn press(h: &mut Harness<'static, State>, label: &str) {
    if h.query_by_label(label).is_none() {
        h.get_by_label("More").click();
        h.run();
    }
    h.get_by_label(label).click();
    h.run();
}

/// What each screen does before its snapshot.
#[derive(Clone, Copy)]
enum Screen {
    Canvas,
    Runs,
    Secrets,
    Schedule,
    LoadError,
}

fn show(h: &mut Harness<'static, State>, screen: Screen) {
    match screen {
        Screen::Canvas => {
            h.get_by_label("Step Fetch issues").click();
            h.run();
        }
        Screen::Runs => press(h, "Runs"),
        Screen::Secrets => press(h, "Secrets & connections"),
        Screen::Schedule => {
            h.get_by_label("Schedule this Agent").click();
            h.run();
            input(h, "Agent folder").set_text_value_accesskit("C:\\Work\\Alpha");
            h.run();
            h.get_by_label("Once").click();
            h.run();
            input(h, "Date").set_text_value_accesskit("2020-01-01");
            input(h, "Time of day").set_text_value_accesskit("09:00");
            h.run();
        }
        Screen::LoadError => {}
    }
}

fn evidence(row: &str, theme_id: &str, tag: &str, screen: Screen) {
    let size = if tag == "wide" { WIDE } else { NARROW };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let (mut h, _) = harness(
        theme_id,
        size,
        if matches!(screen, Screen::LoadError) {
            Agents::Down
        } else {
            Agents::Up
        },
    );
    show(&mut h, screen);
    h.run();
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

macro_rules! shots {
    ($($test:ident: $row:literal, $theme:literal, $tag:literal, $screen:expr;)*) => {
        $(#[test] fn $test() { evidence($row, $theme, $tag, $screen); })*
    };
}

shots! {
    builder_canvas_dark_wide: "529", "lucid-dark", "wide", Screen::Canvas;
    builder_canvas_dark_narrow: "529", "lucid-dark", "narrow", Screen::Canvas;
    builder_canvas_light_wide: "529", "lucid-light", "wide", Screen::Canvas;
    builder_canvas_light_narrow: "529", "lucid-light", "narrow", Screen::Canvas;
    builder_runs_dark_wide: "538", "lucid-dark", "wide", Screen::Runs;
    builder_runs_dark_narrow: "538", "lucid-dark", "narrow", Screen::Runs;
    builder_runs_light_wide: "538", "lucid-light", "wide", Screen::Runs;
    builder_runs_light_narrow: "538", "lucid-light", "narrow", Screen::Runs;
    builder_secrets_dark_wide: "545", "lucid-dark", "wide", Screen::Secrets;
    builder_secrets_dark_narrow: "545", "lucid-dark", "narrow", Screen::Secrets;
    builder_secrets_light_wide: "545", "lucid-light", "wide", Screen::Secrets;
    builder_secrets_light_narrow: "545", "lucid-light", "narrow", Screen::Secrets;
    schedule_agent_dark_wide: "501", "lucid-dark", "wide", Screen::Schedule;
    schedule_agent_dark_narrow: "501", "lucid-dark", "narrow", Screen::Schedule;
    schedule_agent_light_wide: "501", "lucid-light", "wide", Screen::Schedule;
    schedule_agent_light_narrow: "501", "lucid-light", "narrow", Screen::Schedule;
    builder_load_error_dark_wide: "528", "lucid-dark", "wide", Screen::LoadError;
    builder_load_error_dark_narrow: "528", "lucid-dark", "narrow", Screen::LoadError;
    builder_load_error_light_wide: "528", "lucid-light", "wide", Screen::LoadError;
    builder_load_error_light_narrow: "528", "lucid-light", "narrow", Screen::LoadError;
}

fn posts(calls: &Calls, path: &str) -> Vec<serde_json::Value> {
    calls
        .lock()
        .expect("lock")
        .iter()
        .filter(|c| c.0 == Method::Post && c.1 == path)
        .filter_map(|c| serde_json::from_str(c.2.as_deref()?).ok())
        .collect()
}

#[test]
fn resumes_the_latest_agent_and_save_posts_it() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    assert!(
        calls
            .lock()
            .expect("lock")
            .iter()
            .any(|c| c.1 == "/api/agent?id=agent_triage"),
        "the newest saved agent loads"
    );
    // The fixture is valid, so Save posts the spec as the bridge does.
    h.get_by_label("Save").click();
    h.run();
    let saved = posts(&calls, "/api/agent");
    assert_eq!(saved.len(), 1, "one save");
    assert_eq!(saved[0]["spec"]["spec_id"], "agent_triage");
}

#[test]
fn connect_adds_an_edge_and_delete_node_drops_its_edges() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    h.get_by_label("Connect").click();
    h.run();
    h.get_by_label("Step Escalate to on-call").click();
    h.run();
    h.get_by_label("Step Summarize for the weekly digest")
        .click();
    h.run();
    h.get_by_label("Connect").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let edges = posts(&calls, "/api/agent")[0]["spec"]["edges"].clone();
    assert_eq!(
        edges.as_array().map(Vec::len),
        Some(5),
        "the new edge saved"
    );
    h.get_by_label("Step How severe?").click();
    h.run();
    h.get_by_label("Delete node").click();
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let after = posts(&calls, "/api/agent");
    let spec = &after[1]["spec"];
    assert_eq!(spec["nodes"].as_array().map(Vec::len), Some(4), "node gone");
    assert_eq!(
        spec["edges"].as_array().map(Vec::len),
        Some(2),
        "its edges gone"
    );
}

#[test]
fn schedule_this_agent_posts_one_armed_job() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    show(&mut h, Screen::Schedule);
    h.get_by_label("Daily").click();
    h.run();
    input(&h, "Instructions or goal").set_text_value_accesskit("Run the tests");
    h.run();
    h.get_by_label("Save schedule").click();
    h.run();
    let jobs = posts(&calls, "/api/jobs");
    assert_eq!(jobs.len(), 1, "one job");
    assert_eq!(jobs[0]["cron"], "0 9 * * *");
    assert_eq!(jobs[0]["name"], "Alpha: Run the tests");
    assert_eq!(jobs[0]["target"]["cwd"], "C:\\Work\\Alpha");
    assert_eq!(jobs[0]["armed"], true);
}

#[test]
fn escape_closes_the_flyout_then_the_builder() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    press(&mut h, "Runs");
    assert!(h.query_by_label("Recent runs").is_some(), "runs open");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Recent runs").is_none(), "flyout closed");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label("LUCID Fleet").is_some(),
        "back on the grid"
    );
}

#[test]
fn escape_in_a_dropdown_or_text_field_closes_only_that() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    h.get_by_label("Step Fetch issues").click();
    h.run();
    input(&h, "Tool").click();
    h.run();
    assert!(
        h.query_by_label("In the allow-list").is_some(),
        "the dropdown opened"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Delete node").is_some(),
        "the step editor stays"
    );
    input(&h, "Agent name").focus();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Delete node").is_some(),
        "a text field's Esc only drops focus"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.get_by_label("Agent Builder").is_focused(),
        "focus returns to the opener"
    );
}
