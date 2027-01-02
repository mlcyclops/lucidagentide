// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Builder and "Schedule this Agent" against a fake engine that answers the real route
//! shapes (`native/fixtures/lucid-ui/fleet/builder/`): snapshot evidence and a box audit in Lucid
//! Dark and Lucid Light, wide and narrow, plus the writes each control sends.

mod double_press;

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

const LIST: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/list.json");
const SPEC: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/spec.json");
const TRACES: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/traces.json");
const JOBS: &str = include_str!("../../../fixtures/lucid-ui/fleet/builder/jobs.json");

/// Every call the area made: method, path, body.
type Calls = Arc<Mutex<Vec<(Method, String, Option<String>)>>>;

/// Answers each call from the fixtures, synchronously, and records every call.
#[derive(Debug, Default)]
struct FakeEngine {
    agents: Agents,
    calls: Calls,
    /// Paths whose replies wait for [`release`], as a slow engine's would.
    hold: Mutex<Vec<&'static str>>,
    held: Held,
    /// Job ids deleted so far; `/api/jobs` leaves them out.
    deleted: Mutex<Vec<String>>,
}

/// Replies kept back, with the body each will get.
#[derive(Default)]
struct Held(Mutex<Vec<(String, EngineReply)>>);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

const TEMPLATES: &str = r#"{"ok":true,"data":{"templates":[{"file":"digest.lucid-agent.json","name":"Daily digest","description":"Summarize the day","steps":1,"tools":[]}]}}"#;
/// `gatedAgentImport`'s answer: `trustLabel` and `reason`, here with the label missing.
const TEMPLATE_USE: &str = r#"{"ok":true,"data":{"spec":{"spec_id":"agent_digest","spec_version":2,"name":"Daily digest","mode":"built-agent","selfEdit":"individual","created_at":1,"updated_at":1,"nodes":[{"id":"d1","kind":"prompt","label":"Start","prompt":"Sum up"}],"edges":[],"tools":[],"egress":[]},"reason":"Created from a template. Review it before running."}}"#;
const PAUSED: &str = r#"{"ok":true,"data":{"paused":{"runId":"run_a","label":"Escalate to on-call","outputSoFar":"3 urgent issues"}}}"#;

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls
            .lock()
            .expect("lock")
            .push((call.method, call.path.clone(), call.body.clone()));
        let path = call.path.split('?').next().unwrap_or_default();
        let jobs;
        let body = match (call.method, path) {
            (Method::Get, "/api/agent") if self.agents == Agents::Down => None,
            (Method::Get, "/api/agent") if call.path.contains("id=") => Some(SPEC),
            (Method::Get, "/api/agent") => Some(LIST),
            (Method::Get, "/api/agent/traces") => Some(TRACES),
            (Method::Get, "/api/agent/trace") => Some(
                r#"{"ok":true,"data":{"trace":{"name":"Issue triage","status":"done","started_at":1790003600000,"finished_at":1790003642000,"model":"m","lineage":["r2"],"events":[]}}}"#,
            ),
            (Method::Get, "/api/jobs") => {
                let deleted = self.deleted.lock().expect("lock").clone();
                let mut v: serde_json::Value = serde_json::from_str(JOBS).expect("jobs fixture");
                if let Some(a) = v["data"]["jobs"].as_array_mut() {
                    a.retain(|j| !deleted.iter().any(|d| j["id"] == d.as_str()));
                }
                jobs = v.to_string();
                Some(jobs.as_str())
            }
            (Method::Get, "/api/agent/templates") => Some(TEMPLATES),
            (Method::Get, "/api/config") => Some(
                r#"{"ok":true,"data":[{"id":"model","currentValue":"openai/gpt-x","options":[{"value":"openai/gpt-x","name":"GPT X"},{"value":"google/gem-y","name":"Gem Y"}]}]}"#,
            ),
            (Method::Get, "/api/asksage") => Some(r#"{"ok":true,"data":{"only":false}}"#),
            (Method::Get, "/api/managed") => Some(r#"{"ok":true,"data":{"asksageOnly":false}}"#),
            (Method::Post, "/api/agent/template-use") => Some(TEMPLATE_USE),
            (Method::Post, "/api/agent/run" | "/api/agent/run/approve") => Some(PAUSED),
            (Method::Post, "/api/agent") => Some(r#"{"ok":true,"data":{"saved":true}}"#),
            (Method::Post, "/api/jobs/delete") => {
                let v: serde_json::Value =
                    serde_json::from_str(call.body.as_deref().unwrap_or("{}")).expect("body");
                self.deleted
                    .lock()
                    .expect("lock")
                    .push(v["id"].as_str().unwrap_or("").to_owned());
                Some(r#"{"ok":true,"data":{}}"#)
            }
            (Method::Post, "/api/jobs") => Some(r#"{"ok":true,"data":{"cron":"0 9 * * *"}}"#),
            (Method::Post, "/api/agent/trust") => {
                Some(r#"{"ok":true,"data":{"trustLabel":"trusted"}}"#)
            }
            (Method::Post, _) | (Method::Get, "/api/local-providers" | "/api/auth") => {
                Some(r#"{"ok":true,"data":{}}"#)
            }
            _ => None,
        };
        let body = body.map(str::to_owned);
        if self.hold.lock().expect("lock").contains(&path) {
            let body = body.unwrap_or_default();
            self.held.0.lock().expect("lock").push((body, reply));
            return;
        }
        reply(body.ok_or(EngineError::Failed("offline".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// Whether `/api/agent` answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Agents {
    #[default]
    Up,
    Down,
}

struct State {
    area: Box<dyn Area>,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
}

/// The Agent Builder on its own, without the shell's side panel around it, its schedule times in
/// UTC whatever the machine's zone.
fn harness(theme_id: &str, size: Vec2, agents: Agents) -> (Harness<'static, State>, Calls) {
    harness_in(theme_id, size, agents, |_| Some(0))
}

fn harness_in(
    theme_id: &str,
    size: Vec2,
    agents: Agents,
    offset_min: fn(i64) -> Option<i32>,
) -> (Harness<'static, State>, Calls) {
    let calls = Calls::default();
    let state = State {
        area: fleet::builder::area_in_zone(offset_min),
        engine: FakeEngine {
            agents,
            calls: Arc::clone(&calls),
            ..FakeEngine::default()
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
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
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
            h.get_by_label("Weekly").click();
            h.run();
            for day in ["Mon", "Tue", "Wed", "Thu", "Fri"] {
                h.get_by_label(day).click();
                h.run();
            }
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
    h.get_by_label_contains("Write an HTML report").click();
    h.run();
    h.get_by_label("Save schedule").click();
    h.run();
    let jobs = posts(&calls, "/api/jobs");
    assert_eq!(jobs.len(), 1, "one job");
    assert_eq!(jobs[0]["cron"], "0 9 * * *");
    assert_eq!(jobs[0]["name"], "Alpha: Run the tests");
    assert_eq!(jobs[0]["target"]["cwd"], "C:\\Work\\Alpha");
    assert_eq!(jobs[0]["armed"], true);
    // The session's model is picked until another one is.
    assert_eq!(jobs[0]["model"], "openai/gpt-x");
    assert_eq!(jobs[0]["report"], true);
}

#[test]
fn escape_closes_the_flyout_and_keeps_the_builder() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    press(&mut h, "Runs");
    assert!(h.query_by_label("Recent runs").is_some(), "runs open");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Recent runs").is_none(), "flyout closed");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(
        h.query_by_label("Step Fetch issues").is_some(),
        "only the rail button and X close the panel"
    );
}

#[test]
fn a_failed_read_says_so_and_can_be_tried_again() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Down);
    assert!(
        h.query_by_label_contains("Couldn't load your agents")
            .is_some()
    );
    h.state_mut().engine.agents = Agents::Up;
    h.get_by_label("Try again").click();
    h.run();
    assert!(h.query_by_label("Step Fetch issues").is_some(), "loaded");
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
    assert!(
        h.query_by_label("Delete node").is_none(),
        "with no field focused Esc closes the step editor"
    );
}

/// Holds the replies to `path` until [`release`].
fn hold(h: &Harness<'static, State>, path: &'static str) {
    h.state().engine.hold.lock().expect("lock").push(path);
}

/// Answers every held reply, as a slow engine finally does.
fn release(h: &mut Harness<'static, State>) {
    let held = std::mem::take(&mut *h.state().engine.held.0.lock().expect("lock"));
    for (body, reply) in held {
        reply(Ok(body));
    }
    h.run();
}

fn count(calls: &Calls, path: &str) -> usize {
    calls
        .lock()
        .expect("lock")
        .iter()
        .filter(|c| c.1 == path)
        .count()
}

/// Runs the shown agent until it waits at its approval checkpoint.
fn run_to_approval(h: &mut Harness<'static, State>) {
    press(h, "Run");
    input(h, "Task for the agent").set_text_value_accesskit("Triage today");
    h.run();
    h.query_all_by_label("Run agent")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .expect("the Run agent button")
        .click();
    h.run();
}

fn use_template(h: &mut Harness<'static, State>) {
    press(h, "Templates");
    h.get_by_label("Use").click();
    h.run();
}

#[test]
fn approve_pressed_twice_answers_one_checkpoint() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    run_to_approval(&mut h);
    hold(&h, "/api/agent/run/approve");
    h.get_by_label("Approve and continue").click();
    h.run();
    if let Some(again) = h.query_by_label("Approve and continue") {
        again.click();
        h.run();
    }
    assert_eq!(
        count(&calls, "/api/agent/run/approve"),
        1,
        "one approval sent"
    );
}

#[test]
fn a_late_run_answer_for_another_agent_is_dropped() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    hold(&h, "/api/agent/run");
    run_to_approval(&mut h);
    use_template(&mut h);
    release(&mut h);
    assert!(
        h.query_by_label("Approve and continue").is_none(),
        "A's card is not shown under B"
    );
}

#[test]
fn a_template_without_a_trust_label_is_untrusted() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    h.get_by_label("Approve after review").click();
    h.run();
    assert!(h.query_by_label("untrusted").is_none(), "approved first");
    use_template(&mut h);
    assert!(
        h.query_by_label("untrusted").is_some(),
        "the banner is back"
    );
}

#[test]
fn a_late_approval_of_another_agent_leaves_the_shown_one_untrusted() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    hold(&h, "/api/agent/trust");
    h.get_by_label("Approve after review").click();
    h.run();
    use_template(&mut h);
    release(&mut h);
    assert!(
        h.query_by_label("untrusted").is_some(),
        "the template was never approved"
    );
}

#[test]
fn an_edit_moves_updated_at_so_each_save_is_its_own_revision() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    input(&h, "Agent name").set_text_value_accesskit("Issue triage v2");
    h.run();
    h.get_by_label("Save").click();
    h.run();
    let saved = posts(&calls, "/api/agent");
    let at = saved[0]["spec"]["updated_at"].as_i64().unwrap_or(0);
    assert!(at > 1_790_000_000_000, "updated_at moved: {at}");
}

#[test]
fn schedule_saves_the_agent_first() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    use_template(&mut h);
    h.get_by_label("Approve after review").click();
    h.run();
    press(&mut h, "Schedule");
    h.get_by_label("Create schedule (disarmed)").click();
    h.run();
    let order: Vec<String> = calls
        .lock()
        .expect("lock")
        .iter()
        .filter(|c| c.0 == Method::Post && (c.1 == "/api/agent" || c.1 == "/api/automations"))
        .map(|c| c.1.clone())
        .collect();
    assert_eq!(
        order,
        ["/api/agent", "/api/automations"],
        "save, then schedule"
    );
}

#[test]
fn once_is_not_offered_without_the_local_zone() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    show(&mut h, Screen::Schedule);
    assert!(h.query_by_label("Once").is_none(), "no Once choice");
}

#[test]
fn a_held_enter_on_delete_deletes_one_schedule() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    show(&mut h, Screen::Schedule);
    h.query_all_by_label("Delete")
        .next()
        .expect("a Delete")
        .focus();
    h.run();
    h.key_down(egui::Key::Enter);
    h.run();
    double_press::enter_repeat(&h);
    h.run();
    h.key_up(egui::Key::Enter);
    assert_eq!(
        count(&calls, "/api/jobs/delete"),
        1,
        "only the focused row's job"
    );
}

#[test]
fn a_late_save_answer_keeps_the_newer_draft() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    show(&mut h, Screen::Schedule);
    h.get_by_label("Daily").click();
    h.run();
    input(&h, "Instructions or goal").set_text_value_accesskit("one");
    h.run();
    hold(&h, "/api/jobs");
    h.get_by_label("Save schedule").click();
    h.run();
    input(&h, "Agent folder").set_text_value_accesskit("C:\\Work\\Beta");
    h.run();
    input(&h, "Instructions or goal").set_text_value_accesskit("two");
    h.run();
    release(&mut h);
    assert_eq!(
        input(&h, "Instructions or goal").value().as_deref(),
        Some("two")
    );
}

#[test]
fn a_schedule_waits_for_its_own_save_not_an_earlier_one() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    use_template(&mut h);
    h.get_by_label("Approve after review").click();
    h.run();
    hold(&h, "/api/agent");
    h.get_by_label("Save").click();
    h.run();
    press(&mut h, "Schedule");
    h.get_by_label("Create schedule (disarmed)").click();
    h.run();
    assert_eq!(count(&calls, "/api/agent"), 3, "a load and two saves");
    // Only the earlier, plain save answers.
    let (body, reply) = h.state().engine.held.0.lock().expect("lock").remove(0);
    reply(Ok(body));
    h.run();
    assert_eq!(count(&calls, "/api/automations"), 0);
    release(&mut h);
    assert_eq!(count(&calls, "/api/automations"), 1);
}

#[test]
fn a_second_press_takes_no_second_schedule() {
    let (mut h, calls) = harness("lucid-dark", WIDE, Agents::Up);
    show(&mut h, Screen::Schedule);
    double_press::one_each(&mut h, "Delete", |_| count(&calls, "/api/jobs/delete"));
}

/// The allow-list closes up when a tool leaves it, and the next tool's button takes the focus's place.
#[test]
fn a_second_enter_takes_no_second_tool() {
    let (mut h, _) = harness("lucid-dark", WIDE, Agents::Up);
    show(&mut h, Screen::Canvas);
    h.get_by_label("Tools").click();
    h.run();
    let tools = |h: &Harness<'static, State>| {
        h.query_all_by_label_contains("the agent will be BLOCKED")
            .count()
    };
    // Two more that no step uses, so their rows are alike and the second takes the first one's ids.
    for name in ["lsp", "eval"] {
        // The list stays open after a pick.
        if h.query_by_label(name).is_none() {
            h.get_by_label("Add a tool to the allow-list").click();
            h.run_steps(4);
        }
        h.get_by_label(name).click_accesskit();
        h.run_steps(4);
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    let all = tools(&h);
    assert!(all >= 4, "{all}");
    h.query_all_by_label_contains("the agent will be BLOCKED")
        .nth(all - 2)
        .expect("a tool")
        .focus();
    h.run_steps(3);
    double_press::enter_held(&mut h);
    assert_eq!(tools(&h), all - 1, "Enter held");
}

#[test]
fn schedule_runs_unfold_under_their_last_line() {
    let (mut h, _) = harness("lucid-dark", NARROW, Agents::Up);
    show(&mut h, Screen::Schedule);
    let last = "Last run Wed, Oct 7, 2:00 AM: Succeeded";
    assert!(h.query_by_label("Succeeded").is_none(), "folded at first");
    h.get_by_label(last).click();
    h.run();
    for text in ["Succeeded", "Failed", "the engine stopped"] {
        assert!(h.query_by_label(text).is_some(), "{text}");
    }
    assert!(h.query_by_label("Copy this report's path").is_some());
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{report:?}");
    h.snapshot_options(
        "FLEET-501-runs-after-lucid-dark-narrow",
        &egui_kittest::SnapshotOptions::new().output_path(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/parity/evidence"
        )),
    );
    h.get_by_label(last).click();
    h.run();
    assert!(h.query_by_label("Succeeded").is_none());
}

#[test]
fn schedule_run_times_read_on_the_local_clock() {
    let (mut h, _) = harness_in("lucid-dark", NARROW, Agents::Up, |_| Some(-240));
    show(&mut h, Screen::Schedule);
    h.get_by_label("Last run Tue, Oct 6, 10:00 PM: Succeeded")
        .click();
    h.run();
    assert!(
        h.query_all_by_label("Tue, Oct 6, 2026, 10:00 PM")
            .next()
            .is_some()
    );
    assert!(h.query_by_label("Times shown in UTC.").is_none());
}

#[test]
fn schedule_run_times_say_utc_without_a_local_zone() {
    let (mut h, _) = harness_in("lucid-dark", NARROW, Agents::Up, |_| None);
    show(&mut h, Screen::Schedule);
    assert!(h.query_by_label("Times shown in UTC.").is_some());
    assert!(
        h.query_by_label("Last run Wed, Oct 7, 2:00 AM: Succeeded")
            .is_some()
    );
}

#[test]
fn the_runs_panel_and_a_trace_read_on_the_local_clock() {
    let (mut h, _) = harness_in("lucid-dark", WIDE, Agents::Up, |_| Some(-240));
    press(&mut h, "Runs");
    assert!(h.query_by_label("Times shown in UTC.").is_none());
    let row = h.get_by_label_contains("Mon, Sep 21, 11:13 AM").rect();
    // The row takes the press between its status and its line.
    double_press::press_at(&mut h, egui::pos2(row.left() - 3.0, row.center().y));
    h.run();
    let trace = "Issue triage · Mon, Sep 21, 11:13 AM · 42s · model m";
    assert!(h.query_by_label(trace).is_some(), "the trace");
    let (mut h, _) = harness_in("lucid-dark", WIDE, Agents::Up, |_| None);
    press(&mut h, "Runs");
    assert!(h.query_by_label_contains("Mon, Sep 21, 3:13 PM").is_some());
    assert!(h.query_by_label("Times shown in UTC.").is_some());
}

/// The schedule screen with a daily schedule at 9:00.
fn at_nine(h: &mut Harness<'static, State>) {
    h.get_by_label("Schedule this Agent").click();
    h.run();
    input(h, "Time of day").set_text_value_accesskit("09:00");
    h.run();
}

/// "Next:" is found and written on the local clock, so it says the time that was picked.
#[test]
fn the_next_run_preview_reads_on_the_local_clock() {
    let (mut h, _) = harness_in("lucid-dark", NARROW, Agents::Up, |_| Some(-240));
    at_nine(&mut h);
    let note = h.get_by_label_contains("Next: ");
    let note = note.accesskit_node().value().unwrap_or_default();
    assert!(note.contains(", 9:00 AM. LUCID"), "{note}");
    let (mut h, _) = harness_in("lucid-dark", NARROW, Agents::Up, |_| None);
    at_nine(&mut h);
    assert!(
        h.query_by_label_contains(", 9:00 AM (date by UTC).")
            .is_some()
    );
}

/// The new controls take real presses and keep their spacing at every size of the checklist.
#[test]
fn schedule_model_report_and_runs_take_real_presses_at_every_size() {
    const REPORT: &str = "Write an HTML report of each run and open it in the browser";
    for theme in ["lucid-dark", "lucid-light"] {
        for size in double_press::UX_SIZES {
            let (mut h, _) = harness(theme, size, Agents::Up);
            show(&mut h, Screen::Schedule);
            let press = |h: &mut Harness<'static, State>, role, label: &str| {
                h.get_by_role_and_label(role, label).scroll_to_me();
                h.run_steps(8);
                let at = h.get_by_role_and_label(role, label).rect();
                assert!(h.ctx.content_rect().contains_rect(at), "{label} {size:?}");
                double_press::press_at(h, at.center());
            };
            press(&mut h, egui::accesskit::Role::CheckBox, REPORT);
            assert_eq!(
                h.get_by_role_and_label(egui::accesskit::Role::CheckBox, REPORT)
                    .accesskit_node()
                    .toggled(),
                Some(egui::accesskit::Toggled::True)
            );
            press(&mut h, egui::accesskit::Role::ComboBox, "Model");
            assert!(h.query_by_label("Gem Y").is_some(), "{size:?}");
            h.key_press(egui::Key::Escape);
            h.run_steps(4);
            assert!(h.query_by_label("Gem Y").is_none(), "Esc closes the list");
            press(
                &mut h,
                egui::accesskit::Role::Button,
                "Last run Wed, Oct 7, 2:00 AM: Succeeded",
            );
            assert!(h.query_by_label("Failed").is_some(), "{size:?}");
            double_press::all_buttons_named(&h);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme} {size:?}: {report:?}");
        }
    }
}
