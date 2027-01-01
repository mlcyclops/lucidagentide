// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Scheduled jobs area (`desktop/renderer/jobs_view.ts` plus its `app.ts` wiring) driven through
//! the UI against a fake engine that replies from the fixtures in `native/fixtures/lucid-ui/jobs`.

mod double_press;

use std::sync::{Arc, Mutex, PoisonError};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::jobs::JobsArea;
use lucid_ui::areas::preview::{Desktop, PathCall};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
/// Tall enough that the whole sheet, form included, is on screen (no scrolling in kittest).
const TALL: Vec2 = Vec2::new(1320.0, 2400.0);
/// `now` in `api_jobs.json`: 2026-10-08 14:00 UTC.
const NOW: i64 = 1_791_468_000_000;

macro_rules! reply {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/lucid-ui/jobs/replies/",
            $name,
            ".json"
        ))
    };
}

/// How the fake engine answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    /// Replies from the fixtures named by the fields.
    Reply {
        list: &'static str,
        targets: &'static str,
        run: &'static str,
        update: &'static str,
    },
    /// Every call fails as if the engine were down.
    Fail,
    /// Never replies (the area stays loading).
    Hang,
}

const FULL: Mode = Mode::Reply {
    list: reply!("api_jobs.ok"),
    targets: reply!("api_jobs_targets.ok"),
    run: reply!("api_jobs.run_ok"),
    update: reply!("api_jobs.update_ok"),
};
const EMPTY: Mode = Mode::Reply {
    list: reply!("api_jobs.empty"),
    targets: reply!("api_jobs_targets.empty"),
    run: reply!("api_jobs.run_ok"),
    update: reply!("api_jobs.update_ok"),
};

/// One recorded call: method, path, body.
type Call = (String, String, Option<String>);

/// Records every call; answers per [`Mode`].
#[derive(Clone)]
struct FakeEngine {
    mode: Mode,
    calls: Arc<Mutex<Vec<Call>>>,
    held: Arc<Mutex<Vec<EngineReply>>>,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeEngine")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let method = match call.method {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
            _ => "OTHER",
        };
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((method.to_owned(), call.path.clone(), call.body.clone()));
        match self.mode {
            Mode::Hang => self
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(reply),
            Mode::Fail => reply(Err(EngineError::Failed(
                "The engine did not answer.".into(),
            ))),
            Mode::Reply {
                list,
                targets,
                run,
                update,
            } => {
                let body = match call.path.as_str() {
                    "/api/jobs" if method == "GET" => list,
                    "/api/jobs" => reply!("api_jobs.create_ok"),
                    "/api/jobs/targets" => targets,
                    "/api/jobs/run" => run,
                    "/api/jobs/update" => update,
                    "/api/jobs/delete" => reply!("api_jobs.delete_ok"),
                    "/api/jobs/external-wake" => reply!("api_jobs.external_wake_ok"),
                    "/api/config" => {
                        r#"{"ok":true,"data":[{"id":"model","currentValue":"openai/gpt-x","options":[{"value":"openai/gpt-x","name":"GPT X"},{"value":"google/gem-y","name":"Gem Y"}]}]}"#
                    }
                    "/api/asksage" => r#"{"ok":true,"data":{"only":false}}"#,
                    "/api/managed" => r#"{"ok":true,"data":{"asksageOnly":false}}"#,
                    "/api/local-providers" | "/api/auth" => r#"{"ok":true,"data":{}}"#,
                    other => panic!("unexpected engine call {method} {other}"),
                };
                reply(Ok(body.to_owned()));
            }
        }
    }

    fn is_running(&self) -> bool {
        self.mode != Mode::Hang
    }
}

struct State {
    area: Box<dyn Area>,
    requests: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    toasts: Vec<ToastOpts>,
}

impl State {
    fn calls(&self) -> Vec<Call> {
        self.engine
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn harness(mode: Mode, theme_id: &str, size: Vec2) -> Harness<'static, State> {
    harness_with(JobsArea::with_clock(NOW, 0), mode, theme_id, size)
}

fn harness_with(
    area: Box<dyn Area>,
    mode: Mode,
    theme_id: &str,
    size: Vec2,
) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = State {
        area,
        requests: Requests::default(),
        engine: FakeEngine {
            mode,
            calls: Arc::default(),
            held: Arc::default(),
        },
        palette,
        toasts: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            s.area.ui(ui, &ctx);
            s.toasts.extend(s.requests.take_toasts());
        },
        state,
    );
    h.run();
    h
}

/// Opens the sheet through the rail tile when the area shows one (FLEET-687/689).
fn open_sheet(h: &mut Harness<'static, State>) {
    if h.query_by_label("Close").is_none() {
        match h.query_by_role_and_label(Role::Button, "Scheduled jobs") {
            Some(tile) => tile.click(),
            None => h.get_by_label("Add a scheduled job").click(),
        }
        h.run();
    }
    assert!(h.query_by_label("Close").is_some(), "the sheet is open");
}

fn has_text(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

fn toast_titles(h: &Harness<'static, State>) -> Vec<(String, String, ToastTone)> {
    h.state()
        .toasts
        .iter()
        .map(|t| (t.title.clone(), t.desc.clone(), t.tone))
        .collect()
}

#[test]
fn fleet_689_list_and_targets_are_fetched() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    let calls = h.state().calls();
    assert!(
        calls.iter().any(|c| c.0 == "GET" && c.1 == "/api/jobs"),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|c| c.0 == "GET" && c.1 == "/api/jobs/targets"),
        "{calls:?}"
    );
}

#[test]
fn fleet_690_empty_state_text_exact() {
    let mut h = harness(EMPTY, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_by_label("No jobs yet. Add one below; it starts disarmed.");
}

#[test]
fn fleet_691_row_pills() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    for name in [
        "Nightly ticket triage",
        "Weekly dependency audit",
        "Release notes draft",
    ] {
        assert!(has_text(&h, name), "row {name}");
    }
    h.get_by_label("armed");
    h.get_by_label("disarmed");
    h.get_by_label("suspended");
    // jobs_view.ts:207 cron description and the target line.
    assert!(has_text(&h, "every day at 02:00"));
    assert!(has_text(
        &h,
        "Customer Portal · acme/portal · anthropic/claude-haiku-5-5"
    ));
    assert!(has_text(&h, "60 min cap · missed: run-once"));
}

#[test]
fn fleet_691_running_pill() {
    let running = Mode::Reply {
        list: reply!("api_jobs.running"),
        targets: reply!("api_jobs_targets.ok"),
        run: reply!("api_jobs.run_ok"),
        update: reply!("api_jobs.update_ok"),
    };
    let mut h = harness(running, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_by_label("running");
}

#[test]
fn fleet_692_os_task_line() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    assert!(has_text(
        &h,
        "OS task registered: starts LUCID for each run while this machine is awake, so LUCID can be closed (it does not wake this machine from sleep)"
    ));
}

#[test]
fn fleet_689_esc_closes_the_sheet() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Close").is_none(), "Esc closes the sheet");
}

#[test]
fn fleet_689_close_button_closes_the_sheet() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_by_label("Close").click();
    h.run();
    assert!(h.query_by_label("Close").is_none());
}

#[test]
fn fleet_693_arm_posts_update_with_exact_body() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_all_by_label("Arm")
        .next()
        .expect("an Arm button")
        .click();
    h.run();
    let calls = h.state().calls();
    assert!(
        calls.contains(&(
            "POST".into(),
            "/api/jobs/update".into(),
            Some(r#"{"id":"job-3c4d","patch":{"armed":true}}"#.into())
        )),
        "{calls:?}"
    );
    // app.ts:4921 redraws from a fresh list after the update.
    let lists = calls
        .iter()
        .filter(|c| c.1 == "/api/jobs" && c.0 == "GET")
        .count();
    assert!(lists >= 2, "redraw refetches the list: {calls:?}");
}

#[test]
fn fleet_693_disarm_posts_update_with_exact_body() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_by_label("Disarm").click();
    h.run();
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/jobs/update".into(),
        Some(r#"{"id":"job-1a2b","patch":{"armed":false}}"#.into())
    )));
}

#[test]
fn fleet_694_run_now_toast_started() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_all_by_label("Run now").next().unwrap().click();
    h.run();
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/jobs/run".into(),
        Some(r#"{"id":"job-1a2b"}"#.into())
    )));
    assert!(
        toast_titles(&h).contains(&(
            "Job started".into(),
            "Watch the agent in Fleet.".into(),
            ToastTone::Ok
        )),
        "{:?}",
        toast_titles(&h)
    );
}

#[test]
fn fleet_694_run_now_toast_not_started() {
    let mode = Mode::Reply {
        list: reply!("api_jobs.ok"),
        targets: reply!("api_jobs_targets.ok"),
        run: reply!("api_jobs.run_error"),
        update: reply!("api_jobs.update_ok"),
    };
    let mut h = harness(mode, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_all_by_label("Run now").next().unwrap().click();
    h.run();
    assert!(
        toast_titles(&h).contains(&(
            "Job not started".into(),
            "It may be running already.".into(),
            ToastTone::Warn
        )),
        "{:?}",
        toast_titles(&h)
    );
}

#[test]
fn fleet_696_history_toggle() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    assert!(!has_text(&h, "No runs yet."));
    let n = h.get_all_by_label("History").count();
    assert_eq!(n, 3);
    h.get_all_by_label("History").nth(1).unwrap().click();
    h.run();
    h.get_by_label("No runs yet.");
}

#[test]
fn fleet_697_delete_posts_id() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    h.get_all_by_label("Delete").next().unwrap().click();
    h.run();
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/jobs/delete".into(),
        Some(r#"{"id":"job-1a2b"}"#.into())
    )));
}

#[test]
fn a_job_keeps_its_buttons_when_the_one_above_it_goes() {
    /// The full list without its first job.
    static REST: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let mut rest: serde_json::Value =
            serde_json::from_str(reply!("api_jobs.ok")).expect("json");
        rest["data"]["jobs"].as_array_mut().expect("jobs").remove(0);
        rest.to_string()
    });
    let deletes = |mode| {
        let mut h = harness(mode, "lucid-dark", WIDE);
        open_sheet(&mut h);
        let ids: Vec<_> = h
            .get_all_by_label("Delete")
            .map(|n| n.accesskit_node().id())
            .collect();
        ids
    };
    let Mode::Reply {
        targets,
        run,
        update,
        ..
    } = FULL
    else {
        unreachable!()
    };
    let rest = Mode::Reply {
        list: REST.as_str(),
        targets,
        run,
        update,
    };
    let all = deletes(FULL);
    assert_eq!(all.len(), 3);
    // A press that began on a button is taken by the button with its id on release.
    assert_eq!(deletes(rest), all[1..], "each job keeps its own");
}

#[test]
fn fleet_698_external_wake_switch() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    assert!(has_text(
        &h,
        "Off by default: armed jobs run only while LUCID is open."
    ));
    h.get_by_label("Run armed jobs while LUCID is closed")
        .click();
    h.run();
    assert!(h.state().calls().contains(&(
        "POST".into(),
        "/api/jobs/external-wake".into(),
        Some(r#"{"enabled":true}"#.into())
    )));
}

#[test]
fn fleet_695_edit_swaps_form_and_cancel_returns() {
    let mut h = harness(FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    assert!(has_text(&h, "New job"));
    h.get_all_by_label("Edit").next().unwrap().click();
    h.run();
    assert!(has_text(&h, "Edit job"));
    h.get_by_label("Save changes");
    h.get_by_label("Cancel").click();
    h.run();
    assert!(has_text(&h, "New job"));
    h.get_by_label("Save job");
}

#[test]
fn fleet_700_next_readout() {
    let mut h = harness(FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    // Default form: daily 02:00, now 2026-10-08 14:00 UTC (tz 0). jobs_view.ts:158 / app.ts:4857.
    assert!(
        has_text(
            &h,
            "Next: Fri 10/9/2026 02:00 · Sat 10/10/2026 02:00 · Sun 10/11/2026 02:00"
        ),
        "next readout"
    );
}

#[test]
fn fleet_702_save_without_agent_shows_inline_error() {
    let mut h = harness(EMPTY, "lucid-dark", TALL);
    open_sheet(&mut h);
    fill_name_and_prompt(&mut h);
    h.get_by_label("Save job").click();
    h.run();
    h.get_by_label("Pick an agent (start one in Fleet first).");
    assert!(!h.state().calls().iter().any(|c| c.0 == "POST"));
}

#[test]
fn fleet_702_save_bad_time_shows_inline_error() {
    let mut h = harness(FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    fill_name_and_prompt(&mut h);
    let field = h.get_by_role_and_label(Role::TextInput, "Time (HH:MM)");
    field.click();
    h.run();
    for _ in 0..8 {
        h.key_press(egui::Key::Backspace);
    }
    h.get_by_role_and_label(Role::TextInput, "Time (HH:MM)")
        .type_text("25:00");
    h.run();
    assert!(
        has_text(&h, "Pick a time (and at least one day)."),
        "app.ts:4857 readout"
    );
    h.get_by_label("Save job").click();
    h.run();
    h.get_by_label("Pick a valid time, day set, or cron expression.");
    assert!(!h.state().calls().iter().any(|c| c.0 == "POST"));
}

#[test]
fn fleet_702_save_creates_disarmed_job_and_toasts() {
    let mut h = harness(FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    fill_name_and_prompt(&mut h);
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Model").click();
    h.run();
    h.get_by_label("Gem Y").click();
    h.run();
    h.get_by_label_contains("Write an HTML report").click();
    h.run();
    h.get_by_label("Save job").click();
    h.run();
    let post = h
        .state()
        .calls()
        .into_iter()
        .find(|c| c.0 == "POST" && c.1 == "/api/jobs")
        .expect("create posted");
    let body = post.2.unwrap();
    assert!(body.contains(r#""cron":"0 2 * * *""#), "{body}");
    assert!(body.contains(r#""armed":false"#), "{body}");
    assert!(body.contains(r#""maxMinutes":60"#), "{body}");
    assert!(body.contains(r#""model":"google/gem-y""#), "{body}");
    assert!(body.contains(r#""report":true"#), "{body}");
    assert!(
        toast_titles(&h).contains(&(
            "Job saved (disarmed)".into(),
            "Arm Nightly when you are ready; it never fires until then.".into(),
            ToastTone::Ok
        )),
        "{:?}",
        toast_titles(&h)
    );
}

#[test]
fn loading_state_is_honest() {
    let mut h = harness(Mode::Hang, "lucid-dark", WIDE);
    try_open(&mut h);
    assert!(
        has_text(&h, "Loading"),
        "a loading line while the list is out"
    );
    assert!(
        !has_text(&h, "No jobs yet"),
        "no empty state before the answer"
    );
}

#[test]
fn error_state_says_the_engine_did_not_answer() {
    let mut h = harness(Mode::Fail, "lucid-dark", WIDE);
    try_open(&mut h);
    let toasted = toast_titles(&h)
        .iter()
        .any(|t| t.1.contains("The engine did not answer."));
    assert!(
        toasted || has_text(&h, "The engine did not answer."),
        "app.ts:4820"
    );
    assert!(
        !has_text(&h, "No jobs yet"),
        "an error is not an empty list"
    );
}

fn evidence(theme_id: &str, size: Vec2, tag: &str) {
    let mut h = harness(FULL, theme_id, size);
    open_sheet(&mut h);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{theme_id} {tag}: {report:?}");
    let name = format!("FLEET-689-jobs-sheet-{theme_id}-{tag}-after");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn fleet_689_snapshot_dark_wide() {
    evidence("lucid-dark", WIDE, "wide");
}

#[test]
fn fleet_689_snapshot_dark_narrow() {
    evidence("lucid-dark", NARROW, "narrow");
}

#[test]
fn fleet_689_snapshot_light_wide() {
    evidence("lucid-light", WIDE, "wide");
}

#[test]
fn fleet_689_snapshot_light_narrow() {
    evidence("lucid-light", NARROW, "narrow");
}

/// Clicks whichever opener the area shows, if any (the list may not have answered).
fn try_open(h: &mut Harness<'static, State>) {
    if let Some(n) = h
        .query_by_label("Scheduled jobs")
        .or_else(|| h.query_by_label("Add a scheduled job"))
    {
        n.click();
        h.run();
    }
}

/// Types a Name and a Prompt (both `required` in jobFormHtml, so the browser blocks an empty submit).
fn fill_name_and_prompt(h: &mut Harness<'static, State>) {
    for (role, label, text) in [
        (Role::TextInput, "Name", "Nightly"),
        (Role::MultilineTextInput, "Prompt", "do it"),
    ] {
        h.get_by_role_and_label(role, label).click();
        h.run();
        h.get_by_role_and_label(role, label).type_text(text);
        h.run();
    }
}

/// A job whose name is far wider than the row: the pill and meta must stay inside the card.
const LONG_NAME: Mode = Mode::Reply {
    list: r#"{"ok":true,"data":{"jobs":[{"id":"j1","name":"An extremely long scheduled job name that keeps going well past any reasonable width for a row in the sheet","prompt":"p","cron":"0 2 * * *","armed":true,"autoApprove":false,"maxMinutes":60,"missed":"run-once","createdAt":1791381600000,"nextFireAt":1791511200000,"history":[],"target":{"laneId":"l1","name":"Portal","cwd":"/w/portal"}}],"running":[],"upcoming":[]}}"#,
    targets: reply!("api_jobs_targets.ok"),
    run: reply!("api_jobs.run_ok"),
    update: reply!("api_jobs.update_ok"),
};

#[test]
fn fleet_691_long_name_keeps_pill_in_the_row() {
    let mut h = harness(LONG_NAME, "lucid-dark", WIDE);
    open_sheet(&mut h);
    let close = h.get_by_label("Close").rect();
    let pill = h.get_by_label("armed").rect();
    let meta = h.get_by_label_contains("every day at").rect();
    assert!(
        pill.max.x < meta.min.x && meta.max.x <= close.max.x && meta.width() >= 100.0,
        "pill {pill:?} and meta {meta:?} inside the card (close {close:?})"
    );
}

/// The engine fires cron at local time, so the wall clock reads the system zone too.
#[test]
fn wall_clock_uses_the_system_zone() {
    let mut h = harness_with(Box::new(JobsArea::new()), FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    assert!(!has_text(&h, "Times are shown in UTC."));
}

#[test]
fn pinned_clock_has_no_utc_note() {
    let mut h = harness(FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    assert!(!has_text(&h, "Times are shown in UTC."));
}

#[test]
fn fleet_695_edit_then_save_posts_patch() {
    let mut h = harness(FULL, "lucid-dark", TALL);
    open_sheet(&mut h);
    h.get_all_by_label("Edit").next().unwrap().click();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Name").click();
    h.run();
    h.key_press(egui::Key::End);
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text(" v2");
    h.run();
    h.get_by_label("Save changes").click();
    h.run();
    let calls = h.state().calls();
    assert!(
        calls.contains(&(
            "POST".into(),
            "/api/jobs/update".into(),
            Some(r#"{"id":"job-1a2b","patch":{"name":"Nightly ticket triage v2"}}"#.into())
        )),
        "{calls:?}"
    );
    h.run();
    assert!(
        has_text(&h, "New job"),
        "the form returns to New job after saving"
    );
}

#[test]
fn fleet_689_backdrop_click_closes_the_sheet() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    let corner = egui::pos2(5.0, 5.0);
    h.event(egui::Event::PointerMoved(corner));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: corner,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run();
    }
    assert!(
        h.query_by_label("Close").is_none(),
        "a press off the card closes"
    );
}

#[test]
fn a_second_press_takes_no_second_job() {
    let mut h = harness(FULL, "lucid-dark", WIDE);
    open_sheet(&mut h);
    double_press::one_each(&mut h, "Delete", |h| {
        let calls = h.state().calls();
        calls.iter().filter(|c| c.1 == "/api/jobs/delete").count()
    });
}

struct InShell(FakeEngine);

impl std::fmt::Debug for InShell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InShell")
    }
}

/// The shell's other areas ask for routes this fake does not answer: they read as offline.
impl Engine for InShell {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let ours = [
            "/api/jobs",
            "/api/config",
            "/api/asksage",
            "/api/managed",
            "/api/local-providers",
            "/api/auth",
        ]
        .iter()
        .any(|p| call.path == *p || call.path.starts_with("/api/jobs/"));
        if ours {
            self.0.call(call, reply);
        } else {
            reply(Err(EngineError::Failed("offline".into())));
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// One job whose runs have an HTML report, another file and no end.
const REPORTS: &str = r#"{"ok":true,"data":{"jobs":[{"id":"j1","name":"Nightly","prompt":"p","cron":"0 2 * * *","armed":true,"autoApprove":false,"maxMinutes":60,"missed":"run-once","history":[
 {"startedAt":1791338400000,"endedAt":1791338820000,"outcome":"ok","report":"/home/ana/.lucid/reports/portal/nightly.html"},
 {"startedAt":1791252000000,"endedAt":1791255600000,"outcome":"timeout","note":"canceled after 60 min","report":"/home/ana/run.sh"}],
 "target":{"laneId":"l1","name":"Portal","cwd":"/w/portal"}}],"running":[],"upcoming":[]}}"#;
const REPORT: &str = "Write an HTML report of each run and open it in the browser";

fn reports() -> Mode {
    Mode::Reply {
        list: REPORTS,
        targets: reply!("api_jobs_targets.ok"),
        run: reply!("api_jobs.run_ok"),
        update: reply!("api_jobs.update_ok"),
    }
}

/// The app with the sheet opened as a user does: Ctrl+K, the palette entry, Enter.
fn in_shell(theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let engine = InShell(FakeEngine {
        mode: reports(),
        calls: Arc::default(),
        held: Arc::default(),
    });
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(6);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    h.run_steps(4);
    h.event(egui::Event::Text("Scheduled jobs".into()));
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    h
}

#[test]
fn jobs_sheet_takes_real_presses_in_the_shell() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in double_press::UX_SIZES {
            let mut h = in_shell(theme, size);
            let asked: Arc<Mutex<Vec<String>>> = Arc::default();
            let call = || -> PathCall {
                let asked = Arc::clone(&asked);
                Arc::new(move |p: &str| {
                    asked.lock().expect("lock").push(p.to_owned());
                    true
                })
            };
            Desktop {
                views: None,
                open_file: call(),
                show_in_folder: call(),
            }
            .install(&h.ctx);
            // The title bar's window Close and the sheet's Close share a name: the sheet's has the focus.
            let close = h
                .get_all_by_label("Close")
                .find(|n| n.accesskit_node().is_focused())
                .expect("the focus goes into the sheet");
            let at = close.rect();
            assert!(
                at.top() >= 40.0,
                "Close under the title bar at {size:?}: {at:?}"
            );
            let layer = h.ctx.layer_id_at(at.center()).expect("a layer").id;
            let press = |h: &mut Harness<'static, Shell>, role, label: &str| {
                h.query_all_by_role_and_label(role, label)
                    .next()
                    .expect(label)
                    .scroll_to_me();
                h.run_steps(8);
                let rect = h
                    .query_all_by_role_and_label(role, label)
                    .next()
                    .expect(label)
                    .rect();
                assert!(h.ctx.content_rect().contains_rect(rect), "{label} {size:?}");
                assert!(rect.top() >= 40.0, "{label} {size:?}: {rect:?}");
                assert_eq!(
                    h.ctx.layer_id_at(rect.center()).map(|l| l.id),
                    Some(layer),
                    "{label} covered at {size:?}"
                );
                double_press::press_at(h, rect.center());
            };
            press(&mut h, Role::Button, "History");
            double_press::all_buttons_named(&h);
            press(&mut h, Role::Button, "Copy this report's path");
            assert!(h.query_by_label("Path copied").is_some(), "{size:?}");
            press(&mut h, Role::Button, "Open this report in your browser");
            for _ in 0..500 {
                if !asked.lock().expect("lock").is_empty() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(asked.lock().expect("lock").len(), 1);
            press(&mut h, Role::ComboBox, "Model");
            assert!(
                h.query_by_label("Gem Y").is_some(),
                "the list opens at {size:?}"
            );
            h.key_press(egui::Key::Escape);
            h.run_steps(4);
            assert!(h.query_by_label("Gem Y").is_none(), "Esc closes the list");
            assert!(h.query_by_label("New job").is_some(), "and not the sheet");
            press(&mut h, Role::CheckBox, REPORT);
            assert_eq!(
                h.get_by_role_and_label(Role::CheckBox, REPORT)
                    .accesskit_node()
                    .toggled(),
                Some(egui::accesskit::Toggled::True)
            );
            h.key_press(egui::Key::Escape);
            h.run_steps(8);
            assert!(
                h.query_by_label("New job").is_none(),
                "Esc closes the sheet"
            );
            assert_eq!(h.state().nav().overlay(), Some(AreaId::Jobs), "and only it");
            assert!(
                h.get_by_role_and_label(Role::Button, "Scheduled jobs")
                    .accesskit_node()
                    .is_focused(),
                "the focus returns to the tile at {size:?}"
            );
            h.key_press(egui::Key::Escape);
            h.run_steps(6);
            assert_eq!(h.state().nav().overlay(), None);
        }
    }
}

#[test]
fn jobs_sheet_runs_keep_their_spacing_at_every_size() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in double_press::UX_SIZES {
            let mut h = harness(reports(), theme, size);
            open_sheet(&mut h);
            h.get_by_label("History").click();
            h.run();
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme} {size:?}: {report:?}");
        }
    }
}
