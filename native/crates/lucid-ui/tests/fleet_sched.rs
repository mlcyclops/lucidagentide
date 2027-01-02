// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Jobs sheet (scheduled jobs that wake a Fleet lane): the cron port against goldens from
//! `desktop/cron.ts` (`native/fixtures/lucid-ui/fleet/sched/golden.ts`), the pure builders of
//! `jobs_view.ts` with their `jobs_view.test.ts` cases, and the sheet against a fake engine:
//! snapshots and a box audit in Lucid Dark and Lucid Light, wide and narrow.

mod double_press;

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::fleet::sched::JobsSheet;
use lucid_ui::areas::fleet::sched::cron::{
    FixedZone, Zone, describe_cron, fires_between, instant, next_fire, parse_cron, wall,
};
use lucid_ui::areas::fleet::sched::model::{
    Cadence, ExternalWake, FormValues, OsTask, TargetView, Tone, cadence_to_cron, cap_name,
    cron_to_cadence, external_wake, fmt_next, job_form_values, job_patch, job_spec_from,
    jobs_sub_text, jobs_tile, os_task_line, os_task_toast, outcome_pill, parse_jobs, repo_label,
    row_meta, row_target, stay_open_note,
};
use lucid_ui::areas::preview::{Desktop, PathCall};
use lucid_ui::areas::{
    AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, Method, Requests,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::Value as Json;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const UTC: FixedZone = FixedZone(0);
/// Thu 2026-10-08 14:00 UTC.
const NOW: i64 = 1_791_468_000_000;
const H: i64 = 3_600_000;

const JOBS: &str = include_str!("../../../fixtures/lucid-ui/fleet/sched/jobs.json");
const CONFIG: &str = r#"{"ok":true,"data":[{"id":"model","currentValue":"openai/gpt-x","options":[{"value":"openai/gpt-x","name":"GPT X"},{"value":"google/gem-y","name":"Gem Y"}]}]}"#;
const JOBS_EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/sched/jobs_empty.json");
const TARGETS: &str = include_str!("../../../fixtures/lucid-ui/fleet/sched/targets.json");
const GOLD_UTC: &str = include_str!("../../../fixtures/lucid-ui/fleet/sched/cron_utc.json");
const GOLD_NY: &str = include_str!("../../../fixtures/lucid-ui/fleet/sched/cron_new_york.json");

/// `America/New_York` by the US rules since 2007: daylight time from the second Sunday of March
/// 02:00 to the first Sunday of November 02:00.
struct NewYork;

impl NewYork {
    /// The UTC instant of the `nth` Sunday of `month0` at `utc_hour`.
    fn sunday(year: i64, month0: i64, nth: i64, utc_hour: i64) -> i64 {
        let first = wall(&UTC, instant(&UTC, year, month0, 1, 0, 0)).dow;
        let day = 1 + (7 - first) % 7 + 7 * (nth - 1);
        instant(&UTC, year, month0, day, utc_hour, 0)
    }
}

impl Zone for NewYork {
    fn offset_min(&self, utc_ms: i64) -> i64 {
        let y = wall(&UTC, utc_ms).year;
        let on = Self::sunday(y, 2, 2, 7);
        let off = Self::sunday(y, 10, 1, 6);
        if (on..off).contains(&utc_ms) {
            -240
        } else {
            -300
        }
    }
}

fn gold_check(gold: &str, zone: &dyn Zone) {
    let g: Json = serde_json::from_str(gold).expect("golden");
    let str_of = |v: &Json| v.as_str().expect("str").to_owned();
    for d in g["describe"].as_array().expect("describe") {
        assert_eq!(describe_cron(&str_of(&d[0])), str_of(&d[1]), "{d}");
    }
    for d in g["valid"].as_array().expect("valid") {
        assert_eq!(
            parse_cron(&str_of(&d[0])).is_some(),
            d[1].as_bool().expect("bool"),
            "{d}"
        );
    }
    for d in g["next"].as_array().expect("next") {
        let got = next_fire(&str_of(&d[0]), d[1].as_i64().expect("ms"), zone);
        assert_eq!(got, d[2].as_i64(), "next {d}");
    }
    for d in g["between"].as_array().expect("between") {
        let from = d[1].as_i64().expect("ms");
        let got = fires_between(&str_of(&d[0]), from, from + 4 * 24 * H, 200, zone);
        let want: Vec<i64> = d[2]
            .as_array()
            .expect("arr")
            .iter()
            .filter_map(Json::as_i64)
            .collect();
        assert_eq!(got, want, "between {}", d[0]);
    }
}

#[test]
fn cron_matches_the_ts_goldens_in_utc() {
    gold_check(GOLD_UTC, &UTC);
}

#[test]
fn cron_matches_the_ts_goldens_across_new_york_dst_nights() {
    gold_check(GOLD_NY, &NewYork);
}

#[test]
fn cron_parse_sets_and_dst_counts() {
    let f = parse_cron("*/15 9-17 1,15 * 1-5").expect("parses");
    assert_eq!(f.minute, 1 | 1 << 15 | 1 << 30 | 1 << 45);
    assert_eq!(f.hour, 0b11_1111_1110_0000_0000);
    assert_eq!(f.dom, 1 << 1 | 1 << 15);
    assert!(!f.dom_any && !f.dow_any);
    assert_eq!(parse_cron("0 0 * * 7").expect("sun").dow, 1);
    assert_eq!(parse_cron("@daily"), parse_cron("0 0 * * *"));
    let ny = NewYork;
    let at = |y: i64, mo: i64, d: i64, h: i64| instant(&ny, y, mo - 1, d, h, 0);
    // Spring forward: 23 hourly fires; fall back: 24 (the repeated 01:00 skipped).
    assert_eq!(
        fires_between("0 * * * *", at(2026, 3, 8, 0), at(2026, 3, 9, 0), 500, &ny).len(),
        23
    );
    assert_eq!(
        fires_between(
            "0 * * * *",
            at(2026, 11, 1, 0),
            at(2026, 11, 2, 0),
            500,
            &ny
        )
        .len(),
        24
    );
    // 02:30 does not exist on 2026-03-08: the job runs at the instant the clock calls 03:30.
    let fire = next_fire("30 2 * * *", at(2026, 3, 8, 0), &ny).expect("fires");
    let w = wall(&ny, fire);
    assert_eq!((w.day, w.hour, w.minute), (8, 3, 30));
}

fn data() -> lucid_ui::areas::fleet::sched::model::JobsData {
    parse_jobs(JOBS).expect("jobs fixture")
}

#[test]
fn row_labels_follow_jobs_view() {
    let d = data();
    let [j1, j2, j3] = d.jobs.as_slice() else {
        panic!("three jobs")
    };
    assert_eq!(fmt_next(Some(NOW + 30_000), NOW, &UTC), "now");
    assert_eq!(fmt_next(Some(NOW + 25 * 60_000), NOW, &UTC), "in 25m");
    assert_eq!(fmt_next(Some(NOW + 3 * H), NOW, &UTC), "in 3h");
    assert_eq!(
        fmt_next(Some(instant(&UTC, 2026, 9, 10, 2, 0)), NOW, &UTC),
        "Sat 02:00"
    );
    assert_eq!(fmt_next(None, NOW, &UTC), "none");
    assert_eq!(
        repo_label(Some("https://github.com/acme/portal.git"), "x"),
        "acme/portal"
    );
    assert_eq!(repo_label(None, "C:\\work\\portal"), "portal");
    assert_eq!(
        row_meta(j1, NOW, &UTC),
        "every day at 02:00 \u{b7} next in 12h"
    );
    assert_eq!(
        row_meta(j3, NOW, &UTC),
        "*/15 9-17 * * 1-5 \u{b7} the agent's folder no longer exists: /home/ana/old"
    );
    assert_eq!(outcome_pill(j2, &d.running).0, "running");
    assert_eq!(outcome_pill(j3, &[]).0, "suspended");
    let mut cut_off = j1.clone();
    cut_off.last_outcome = Some("interrupted".into());
    assert_eq!(
        outcome_pill(&cut_off, &[]),
        ("interrupted".into(), Tone::Bad)
    );
    let mut own = j1.clone();
    own.model = "google/gem-y".into();
    own.report = true;
    assert!(
        row_target(&own).contains("portal \u{b7} google/gem-y \u{b7} HTML report"),
        "{}",
        row_target(&own)
    );
    assert_eq!(
        os_task_line(j2).expect("line").0,
        "No OS task: the schedule fires more than 48 times a day; LUCID must stay open for this job"
    );
    assert!(os_task_line(j3).is_none());
    assert_eq!(
        stay_open_note(&d.jobs),
        "1 of 2 armed jobs needs LUCID open; the other wakes this machine."
    );
    assert_eq!(
        os_task_toast(j2.os_task.as_ref()),
        "LUCID must stay open (the schedule fires more than 48 times a day)."
    );
    let mac = OsTask {
        platform: "darwin".into(),
        registered: true,
        reason: None,
    };
    assert!(os_task_toast(Some(&mac)).contains("does not wake the Mac from sleep"));
    assert!(jobs_sub_text(&[]).contains("LUCID must stay open for a job to run."));
    assert_eq!(jobs_tile(&d, NOW, &UTC).expect("tile").0, "1 live");
}

#[test]
fn external_wake_notes() {
    let w = |user_on, on, managed: Option<&str>, off: Option<&str>| ExternalWake {
        user_on,
        on,
        off_reason: off.map(str::to_owned),
        managed: managed.map(str::to_owned),
        platform: Some("linux".into()),
    };
    let (checked, disabled, note) = external_wake(&w(
        false,
        false,
        Some("on"),
        Some("no OS key store is available to protect the jobs"),
    ));
    assert!(checked && disabled);
    assert_eq!(
        note,
        "Your organization turned this on, but it is off: no OS key store is available to protect the jobs."
    );
    assert_eq!(
        external_wake(&w(false, false, Some("off"), None)).2,
        "Your organization keeps scheduled jobs in-app."
    );
    assert_eq!(
        external_wake(&w(
            true,
            false,
            None,
            Some("running while LUCID is closed is off")
        ))
        .2,
        "Off: running while LUCID is closed is off."
    );
    assert_eq!(
        external_wake(&w(false, false, None, None)).2,
        "Off by default: armed jobs run only while LUCID is open."
    );
    assert!(
        external_wake(&w(true, true, None, None))
            .2
            .contains("does not wake this machine from sleep")
    );
}

#[test]
fn cadence_builder_and_edit_patch() {
    assert_eq!(
        cadence_to_cron(Cadence::Daily, "02:30", &[], "").as_deref(),
        Some("30 2 * * *")
    );
    assert_eq!(
        cadence_to_cron(Cadence::Weekly, "18:00", &[1, 3, 5, 5], "").as_deref(),
        Some("0 18 * * 1,3,5")
    );
    assert_eq!(cadence_to_cron(Cadence::Weekly, "18:00", &[], ""), None);
    assert_eq!(cadence_to_cron(Cadence::Daily, "25:00", &[], ""), None);
    assert_eq!(
        cadence_to_cron(Cadence::Cron, "", &[], "*/15 9-17 * * 1-5").as_deref(),
        Some("*/15 9-17 * * 1-5")
    );
    assert_eq!(
        cadence_to_cron(Cadence::Cron, "", &[], "every tuesday"),
        None
    );
    assert_eq!(cron_to_cadence("0 2 * * *").0, Cadence::Daily);
    for c in ["*/15 * * * *", "0 2 1 * *", "0 9 * * 1-5"] {
        assert_eq!(
            cron_to_cadence(c),
            (Cadence::Cron, "02:00".into(), vec![1, 2, 3, 4, 5], c.into())
        );
    }
    let targets: Vec<TargetView> = vec![
        TargetView {
            lane_id: "l1".into(),
            name: "Customer Portal".into(),
            cwd: "C:\\work\\portal".into(),
            model: None,
            live: true,
            repo: None,
        },
        TargetView {
            lane_id: "l2".into(),
            name: "Docs".into(),
            cwd: "C:\\work\\docs".into(),
            model: None,
            live: true,
            repo: None,
        },
    ];
    let mut saved = data().jobs[0].clone();
    saved.cron = "30 6 * * 1,3".into();
    let v = job_form_values(&saved);
    assert_eq!(
        (v.kind, v.at.as_str(), v.days.as_slice()),
        (Cadence::Weekly, "06:30", &[1u8, 3][..])
    );
    let spec = job_spec_from(&v, &targets, Some(&saved)).expect("valid");
    assert!(job_patch(&saved, &spec).is_empty());
    let changed = FormValues {
        kind: Cadence::Daily,
        at: "07:15".into(),
        max_minutes: 40.0,
        target_lane_id: "l2".into(),
        ..v.clone()
    };
    let p = job_patch(
        &saved,
        &job_spec_from(&changed, &targets, Some(&saved)).expect("valid"),
    );
    let mut keys: Vec<&str> = p.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["cron", "maxMinutes", "target"]);
    assert_eq!(p["cron"], "15 7 * * *");
    // A saved agent that left the list is kept while unchanged; an unknown one is refused.
    assert_eq!(
        job_spec_from(&v, &[], Some(&saved))
            .expect("kept")
            .target
            .cwd,
        "C:\\work\\portal"
    );
    assert!(
        job_spec_from(
            &FormValues {
                target_lane_id: "gone".into(),
                ..v.clone()
            },
            &targets,
            Some(&saved)
        )
        .is_err()
    );
    assert!(
        job_spec_from(
            &FormValues {
                kind: Cadence::Cron,
                cron: "not cron".into(),
                ..v
            },
            &targets,
            None
        )
        .is_err()
    );
}

/// Answers the jobs routes from fixtures and records every call.
struct FakeEngine {
    /// The `/api/jobs` body as of each call; `None` fails the read.
    jobs: Mutex<Option<&'static str>>,
    /// The `/api/jobs/targets` body as of each call.
    targets: Mutex<&'static str>,
    /// The `POST /api/jobs` answer.
    create: Mutex<&'static str>,
    calls: Arc<Mutex<Vec<EngineCall>>>,
    /// While set, replies wait in `held` until [`release`] answers them, so a test can order them.
    hold: Mutex<bool>,
    held: Mutex<Vec<Held>>,
}

type Held = (EngineReply, Result<String, EngineError>);

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.calls.lock().expect("lock").push(call.clone());
        let body = match (call.method, call.path.as_str()) {
            (Method::Get, "/api/config") => Some(CONFIG.into()),
            (Method::Get, "/api/asksage") => Some(r#"{"ok":true,"data":{"only":false}}"#.into()),
            (Method::Get, "/api/managed") => {
                Some(r#"{"ok":true,"data":{"asksageOnly":false}}"#.into())
            }
            (Method::Get, "/api/local-providers" | "/api/auth") => {
                Some(r#"{"ok":true,"data":{}}"#.into())
            }
            (Method::Get, "/api/jobs") => self.jobs.lock().expect("lock").map(str::to_owned),
            (Method::Get, "/api/jobs/targets") => {
                Some((*self.targets.lock().expect("lock")).to_owned())
            }
            (Method::Post, "/api/jobs/run") => {
                Some(r#"{"ok":true,"data":{"started":true}}"#.into())
            }
            (Method::Post, "/api/jobs") => Some((*self.create.lock().expect("lock")).to_owned()),
            (Method::Post, _) => Some(r#"{"ok":true,"data":{}}"#.into()),
            (_, other) => panic!("unexpected call {other}"),
        };
        let answer = body.ok_or(EngineError::Failed("offline".into()));
        if *self.hold.lock().expect("lock") {
            self.held.lock().expect("lock").push((reply, answer));
        } else {
            reply(answer);
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    sheet: JobsSheet,
    engine: FakeEngine,
    palette: &'static Palette,
    applied: bool,
}

fn harness(theme_id: &str, size: Vec2, jobs: Option<&'static str>) -> Harness<'static, State> {
    let palette = theme::palette(theme_id).expect("theme");
    let mut sheet = JobsSheet::with_clock(|| NOW, UTC);
    sheet.open(None);
    let state = State {
        sheet,
        engine: FakeEngine {
            jobs: Mutex::new(jobs),
            targets: Mutex::new(TARGETS),
            create: Mutex::new(r#"{"ok":false,"error":"a job needs a name"}"#),
            calls: Arc::default(),
            hold: Mutex::new(false),
            held: Mutex::default(),
        },
        palette,
        applied: false,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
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
            ui.set_min_size(ui.available_size());
            s.sheet.show(ui, &ctx);
        },
        state,
    );
    h.run();
    h
}

fn snap(h: &mut Harness<'static, State>, row: &str, theme_id: &str, size: Vec2) {
    let tag = if size == WIDE { "wide" } else { "narrow" };
    let name = format!("FLEET-{row}-after-{theme_id}-{tag}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

/// The list: armed with a registered OS task, armed and running with no OS task, suspended.
fn list(theme_id: &str, size: Vec2) {
    let mut h = harness(theme_id, size, Some(JOBS));
    snap(&mut h, "597", theme_id, size);
}

/// A row's history open and the form editing that job.
fn history_and_edit(theme_id: &str, size: Vec2) {
    let mut h = harness(theme_id, size, Some(JOBS));
    h.get_all_by_label("History")
        .next()
        .expect("history")
        .click();
    h.run();
    h.get_all_by_label("Edit").next().expect("edit").click();
    h.run();
    snap(&mut h, "595", theme_id, size);
}

/// No jobs, the switch off by default.
fn empty(theme_id: &str, size: Vec2) {
    let mut h = harness(theme_id, size, Some(JOBS_EMPTY));
    snap(&mut h, "603", theme_id, size);
}

#[test]
fn sched_list_lucid_dark_wide() {
    list("lucid-dark", WIDE);
}
#[test]
fn sched_list_lucid_dark_narrow() {
    list("lucid-dark", NARROW);
}
#[test]
fn sched_list_lucid_light_wide() {
    list("lucid-light", WIDE);
}
#[test]
fn sched_list_lucid_light_narrow() {
    list("lucid-light", NARROW);
}
#[test]
fn sched_history_edit_lucid_dark_wide() {
    history_and_edit("lucid-dark", WIDE);
}
#[test]
fn sched_history_edit_lucid_dark_narrow() {
    history_and_edit("lucid-dark", NARROW);
}
#[test]
fn sched_history_edit_lucid_light_wide() {
    history_and_edit("lucid-light", WIDE);
}
#[test]
fn sched_history_edit_lucid_light_narrow() {
    history_and_edit("lucid-light", NARROW);
}
#[test]
fn sched_empty_lucid_dark_wide() {
    empty("lucid-dark", WIDE);
}
#[test]
fn sched_empty_lucid_dark_narrow() {
    empty("lucid-dark", NARROW);
}
#[test]
fn sched_empty_lucid_light_wide() {
    empty("lucid-light", WIDE);
}
#[test]
fn sched_empty_lucid_light_narrow() {
    empty("lucid-light", NARROW);
}

fn posts(h: &Harness<'static, State>) -> Vec<(String, Json)> {
    h.state()
        .engine
        .calls
        .lock()
        .expect("lock")
        .iter()
        .filter(|c| c.method == Method::Post)
        .map(|c| {
            (
                c.path.clone(),
                serde_json::from_str(c.body.as_deref().unwrap_or("null")).expect("json"),
            )
        })
        .collect()
}

#[test]
fn sched_writes_are_the_bridge_posts() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    h.get_all_by_label("Disarm").next().expect("disarm").click();
    h.run();
    h.get_all_by_label("Run now").next().expect("run").click();
    h.run();
    h.get_all_by_label("Delete").last().expect("delete").click();
    h.run();
    h.get_by_label("Run armed jobs while LUCID is closed")
        .click();
    h.run();
    let p = posts(&h);
    assert_eq!(
        p[0],
        (
            "/api/jobs/update".into(),
            serde_json::json!({ "id": "j1", "patch": { "armed": false } })
        )
    );
    assert_eq!(
        p[1],
        ("/api/jobs/run".into(), serde_json::json!({ "id": "j1" }))
    );
    assert_eq!(
        p[2],
        ("/api/jobs/delete".into(), serde_json::json!({ "id": "j3" }))
    );
    assert_eq!(
        p[3],
        (
            "/api/jobs/external-wake".into(),
            serde_json::json!({ "enabled": false })
        )
    );
    // Every write reads the list again.
    let gets = h
        .state()
        .engine
        .calls
        .lock()
        .expect("lock")
        .iter()
        .filter(|c| c.path == "/api/jobs" && c.method == Method::Get)
        .count();
    assert_eq!(gets, 5);
}

#[test]
fn sched_new_job_validates_then_posts_disarmed_spec() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS_EMPTY));
    // The form's required fields refuse with the engine's sentences before any POST.
    h.get_by_label("Save job").click();
    h.run();
    assert_eq!(posts(&h), vec![]);
    assert!(h.query_by_label("a job needs a name").is_some());
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text("Nightly");
    h.run();
    h.get_by_label("Save job").click();
    h.run();
    assert_eq!(posts(&h), vec![]);
    assert!(
        h.query_by_label("a job needs the prompt it sends to the agent")
            .is_some()
    );
    h.get_by_role_and_label(Role::MultilineTextInput, "Prompt")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Prompt")
        .type_text("triage");
    h.run();
    h.get_by_label("Save job").click();
    h.run();
    // The first agent is picked, as a select shows its first option.
    let p = posts(&h);
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].0, "/api/jobs");
    assert_eq!(p[0].1["name"], "Nightly");
    assert_eq!(p[0].1["armed"], false);
    assert_eq!(p[0].1["cron"], "0 2 * * *");
    assert_eq!(p[0].1["target"]["laneId"], "l1");
    h.run();
    assert!(
        h.query_by_label("The engine refused the job (see the toast).")
            .is_some()
    );
}

#[test]
fn sched_a_second_save_waits_for_the_first_answer() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS_EMPTY));
    type_into(&mut h, Role::TextInput, "Name", "Nightly");
    type_into(&mut h, Role::MultilineTextInput, "Prompt", "triage");
    *h.state().engine.hold.lock().expect("lock") = true;
    for _ in 0..2 {
        h.get_by_label("Save job").click();
        h.run();
    }
    assert_eq!(posts(&h).len(), 1, "one job while the engine is slow");
    // The engine refused: the form is kept and can be saved again.
    release(&mut h, |_| {});
    h.run();
    h.get_by_label("Save job").click();
    h.run();
    assert_eq!(posts(&h).len(), 2);
}

#[test]
fn sched_close_rereads_the_list_for_the_header_tile() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    let gets = |h: &Harness<'static, State>| {
        h.state()
            .engine
            .calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| c.method == Method::Get && c.path == "/api/jobs")
            .count()
    };
    assert_eq!(gets(&h), 1);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().sheet.is_open());
    assert_eq!(gets(&h), 2);
    assert_eq!(h.state().sheet.tile().expect("tile").0, "1 live");
}

#[test]
fn sched_failed_read_says_so_and_esc_closes() {
    let mut h = harness("lucid-dark", NARROW, None);
    assert!(
        h.query_by_label("Scheduled jobs: the engine did not answer.")
            .is_some()
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!h.state().sheet.is_open());
}

/// Focuses the text field `label` (by `role`) and types `text`, as the other fleet tests do.
fn type_into(h: &mut Harness<'static, State>, role: Role, label: &str, text: &str) {
    h.get_by_role_and_label(role, label).focus();
    h.run();
    h.get_by_role_and_label(role, label).type_text(text);
    h.run();
}

/// Answers every held reply, in the order `order` leaves them.
fn release(h: &mut Harness<'static, State>, order: impl FnOnce(&mut Vec<Held>)) {
    *h.state().engine.hold.lock().expect("lock") = false;
    let mut held = std::mem::take(&mut *h.state().engine.held.lock().expect("lock"));
    order(&mut held);
    for (reply, answer) in held {
        reply(answer);
    }
    h.run();
}

fn name_value(h: &Harness<'static, State>) -> String {
    h.get_by_role_and_label(Role::TextInput, "Name")
        .value()
        .unwrap_or_default()
}

const TARGETS_NO_L1: &str = r#"{"ok":true,"data":{"targets":[{"laneId":"l2","name":"Docs site","cwd":"/home/ana/docs","live":true}]}}"#;

#[test]
fn sched_chosen_agent_that_leaves_the_list_is_not_swapped() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS_EMPTY));
    // The form picked l1, the first agent. A refresh (after the wake switch) drops l1.
    *h.state().engine.targets.lock().expect("lock") = TARGETS_NO_L1;
    h.get_by_label("Run armed jobs while LUCID is closed")
        .click();
    h.run();
    type_into(&mut h, Role::TextInput, "Name", "Nightly");
    type_into(&mut h, Role::MultilineTextInput, "Prompt", "triage");
    h.get_by_label("Save job").click();
    h.run();
    assert!(posts(&h).iter().all(|(path, _)| path != "/api/jobs"));
    assert!(
        h.query_by_label("Pick an agent (start one in Fleet first).")
            .is_some()
    );
}

#[test]
fn sched_name_is_cut_by_utf16_units_without_splitting_an_emoji() {
    // 79 letters and an emoji are 81 UTF-16 units: the emoji goes whole.
    let mut long = format!("{}\u{1f600}", "a".repeat(79));
    cap_name(&mut long);
    assert_eq!(long, "a".repeat(79));
    let mut fits = format!("{}\u{1f600}", "a".repeat(78));
    cap_name(&mut fits);
    assert_eq!(fits.encode_utf16().count(), 80);
}

#[test]
fn sched_save_answer_leaves_a_newer_form_alone() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    *h.state().engine.create.lock().expect("lock") = r#"{"ok":true,"data":{"id":"j9","name":"Nightly","cron":"0 2 * * *","target":{"cwd":"/x"}}}"#;
    type_into(&mut h, Role::TextInput, "Name", "Nightly");
    type_into(&mut h, Role::MultilineTextInput, "Prompt", "triage");
    *h.state().engine.hold.lock().expect("lock") = true;
    h.get_by_label("Save job").click();
    h.run();
    h.get_all_by_label("Edit").nth(1).expect("edit j2").click();
    h.run();
    release(&mut h, |_| {});
    assert_eq!(name_value(&h), "Weekly dependency sweep");
    assert!(h.query_by_label("Cancel").is_some());
}

#[test]
fn sched_older_list_read_never_replaces_a_newer_one() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    *h.state().engine.hold.lock().expect("lock") = true;
    // Close (read 2 answers JOBS), then reopen (read 3 answers no jobs); they land newest first.
    h.key_press(egui::Key::Escape);
    h.run();
    *h.state().engine.jobs.lock().expect("lock") = Some(JOBS_EMPTY);
    h.state_mut().sheet.open(None);
    // The sheet shows its spinner until the held reads answer.
    h.run_steps(2);
    release(&mut h, |v| v.reverse());
    assert!(
        h.state().sheet.tile().is_none(),
        "the newest read had no jobs"
    );
}

#[test]
fn sched_edit_ends_when_its_job_is_gone() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    h.get_all_by_label("Edit").next().expect("edit j1").click();
    h.run();
    *h.state().engine.jobs.lock().expect("lock") = Some(JOBS_EMPTY);
    // Edit scrolled the form into view; bring the switch back to press it.
    h.get_by_label("Run armed jobs while LUCID is closed")
        .scroll_to_me();
    h.run();
    h.get_by_label("Run armed jobs while LUCID is closed")
        .click();
    h.run();
    h.get_by_label("Save job").click();
    h.run();
    assert!(h.query_by_label("This job no longer exists.").is_none());
    assert!(h.query_by_label("a job needs a name").is_some());
}

#[test]
fn sched_each_form_has_its_own_text_ids_for_undo() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    let before = h
        .get_by_role_and_label(Role::MultilineTextInput, "Prompt")
        .accesskit_node()
        .id();
    h.get_all_by_label("Edit").next().expect("edit j1").click();
    h.run();
    let after = h
        .get_by_role_and_label(Role::MultilineTextInput, "Prompt")
        .accesskit_node()
        .id();
    assert_ne!(before, after);
}

#[test]
fn a_second_press_takes_no_second_job() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS));
    double_press::one_each(&mut h, "Delete", |h| {
        posts(h)
            .iter()
            .filter(|p| p.0 == "/api/jobs/delete")
            .count()
    });
}

/// One job whose runs cover each state, one with an HTML report and one with another file.
const REPORTS: &str = r#"{"ok":true,"data":{"jobs":[{"id":"j1","name":"Nightly","prompt":"p","cron":"0 2 * * *","armed":true,"autoApprove":false,"maxMinutes":60,"missed":"run-once","history":[
 {"startedAt":1791338400000,"endedAt":1791338820000,"outcome":"ok","note":"running","report":"/home/ana/.lucid/reports/portal/nightly.html"},
 {"startedAt":1791252000000,"endedAt":1791255600000,"outcome":"timeout","note":"canceled after 60 min","report":"/home/ana/run.sh"},
 {"startedAt":1791165600000,"outcome":"ok"}],
 "target":{"laneId":"l1","name":"Portal","cwd":"/w/portal"}}],"running":[]}}"#;

/// Where the fake system was asked to open or show a file.
type Asked = Arc<Mutex<Vec<(&'static str, String)>>>;

/// A desktop whose opener answers `found` and records what it was asked for.
fn desktop(h: &Harness<'static, State>, found: fn(&str) -> bool) -> Asked {
    desktop_in(&h.ctx, found)
}

fn desktop_in(ctx: &egui::Context, found: fn(&str) -> bool) -> Asked {
    let asked = Asked::default();
    let call = |what: &'static str| -> PathCall {
        let asked = Arc::clone(&asked);
        Arc::new(move |path: &str| {
            asked.lock().expect("lock").push((what, path.to_owned()));
            found(path)
        })
    };
    Desktop {
        views: None,
        open_file: call("open"),
        show_in_folder: call("show"),
    }
    .install(ctx);
    asked
}

fn open_history(h: &mut Harness<'static, State>) {
    h.get_by_label("History").click();
    h.run();
}

/// Waits for the opener's thread.
fn wait_for(asked: &Asked, n: usize) {
    for _ in 0..500 {
        if asked.lock().expect("lock").len() >= n {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the opener was not asked");
}

#[test]
fn sched_runs_say_their_state_and_report() {
    let mut h = harness("lucid-dark", NARROW, Some(REPORTS));
    let asked = desktop(&h, |_| true);
    open_history(&mut h);
    for word in [
        "Succeeded",
        "Timed out",
        "Interrupted",
        "7 min",
        "canceled after 60 min",
    ] {
        assert!(h.query_by_label(word).is_some(), "{word}");
    }
    assert!(
        h.query_by_label("running").is_none(),
        "the running note is hidden"
    );
    // Only the HTML report can be opened; both files can be shown and copied.
    assert_eq!(
        h.get_all_by_label("Open this report in your browser")
            .count(),
        1
    );
    assert_eq!(
        h.get_all_by_label("Show this report in its folder").count(),
        2
    );
    assert_eq!(h.get_all_by_label("Copy this report's path").count(), 2);
    h.get_by_label("Open this report in your browser").click();
    h.run();
    wait_for(&asked, 1);
    h.get_all_by_label("Show this report in its folder")
        .next()
        .expect("folder")
        .click();
    h.run();
    wait_for(&asked, 2);
    let html = "/home/ana/.lucid/reports/portal/nightly.html".to_owned();
    assert_eq!(
        *asked.lock().expect("lock"),
        [("open", html.clone()), ("show", html)]
    );
    snap(&mut h, "595-report", "lucid-dark", NARROW);
}

#[test]
fn sched_a_double_click_opens_a_report_once() {
    let mut h = harness("lucid-dark", NARROW, Some(REPORTS));
    let asked = desktop(&h, |_| true);
    open_history(&mut h);
    for (n, label) in [
        (1, "Open this report in your browser"),
        (2, "Show this report in its folder"),
    ] {
        h.get_all_by_label(label)
            .next()
            .expect(label)
            .scroll_to_me();
        h.run_steps(4);
        let at = h.get_all_by_label(label).next().expect(label).rect();
        double_press::double_click(&mut h, at.center());
        wait_for(&asked, n);
        // A second ask would be on a thread of its own.
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(asked.lock().expect("lock").len(), n, "{label}");
    }
}

#[test]
fn sched_without_a_desktop_only_copies_the_path() {
    let mut h = harness("lucid-dark", NARROW, Some(REPORTS));
    open_history(&mut h);
    assert!(
        h.query_by_label("Open this report in your browser")
            .is_none()
    );
    assert!(h.query_by_label("Show this report in its folder").is_none());
    assert_eq!(h.get_all_by_label("Copy this report's path").count(), 2);
}

#[test]
fn sched_new_job_sends_the_picked_model_and_report() {
    let mut h = harness("lucid-dark", WIDE, Some(JOBS_EMPTY));
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Name").focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, "Name")
        .type_text("Nightly");
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Prompt")
        .focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Prompt")
        .type_text("triage");
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "Model").click();
    h.run();
    h.get_by_label("Gem Y").click();
    h.run();
    h.get_by_label_contains("Write an HTML report").click();
    h.run();
    h.get_by_label("Save job").click();
    h.run();
    let p = posts(&h);
    assert_eq!(p[0].1["model"], "google/gem-y");
    assert_eq!(p[0].1["report"], true);
}

struct InShell(FakeEngine);

impl std::fmt::Debug for InShell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InShell")
    }
}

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

/// The sheet as the app shows it: over the shell, opened from the Fleet's More menu by real presses.
fn in_shell(theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let engine = InShell(FakeEngine {
        jobs: Mutex::new(Some(REPORTS)),
        targets: Mutex::new(TARGETS),
        create: Mutex::new(r#"{"ok":true,"data":{}}"#),
        calls: Arc::default(),
        hold: Mutex::new(false),
        held: Mutex::default(),
    });
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    shell.set_nav(shell.nav().open(AreaId::Fleet));
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(6);
    let at = h
        .get_by_role_and_label(Role::Button, "More")
        .rect()
        .center();
    double_press::press_at(&mut h, at);
    let at = h
        .get_by_role_and_label(Role::Button, "Jobs")
        .rect()
        .center();
    double_press::press_at(&mut h, at);
    h.run_steps(4);
    h
}

/// Every control this change adds, at every size of the checklist: reachable by a real press and on
/// top; Esc closes the sheet only, and the focus goes back to More.
#[test]
fn sched_sheet_takes_real_presses_in_the_shell() {
    const LAYER: &str = "fleet-jobs-sheet";
    for theme in ["lucid-dark", "lucid-light"] {
        for size in double_press::UX_SIZES {
            let mut h = in_shell(theme, size);
            let asked = desktop_in(&h.ctx, |_| true);
            assert!(
                h.get_by_role_and_label(Role::Button, "Close")
                    .accesskit_node()
                    .is_focused(),
                "the focus goes into the sheet at {size:?}"
            );
            let press = |h: &mut Harness<'static, Shell>, role, label: &str| {
                let at = double_press::reach(h, role, label, LAYER);
                double_press::press_at(h, at);
            };
            press(&mut h, Role::Button, "History");
            double_press::all_buttons_named(&h);
            press(&mut h, Role::Button, "Copy this report's path");
            assert!(h.query_by_label("Path copied").is_some(), "{size:?}");
            // The first of the two folder buttons is the HTML report's.
            press(&mut h, Role::Button, "Show this report in its folder");
            press(&mut h, Role::Button, "Open this report in your browser");
            wait_for(&asked, 2);
            press(&mut h, Role::ComboBox, "Model");
            assert!(
                h.query_by_label("Gem Y").is_some(),
                "the list opens at {size:?}"
            );
            let at = h.get_by_label("Gem Y").rect().center();
            double_press::press_at(&mut h, at);
            assert_eq!(
                h.get_by_role_and_label(Role::ComboBox, "Model")
                    .accesskit_node()
                    .value()
                    .as_deref(),
                Some("Gem Y")
            );
            press(&mut h, Role::CheckBox, REPORT);
            assert_eq!(
                h.get_by_role_and_label(Role::CheckBox, REPORT)
                    .accesskit_node()
                    .toggled(),
                Some(egui::accesskit::Toggled::True)
            );
            // Esc with the model list open closes the list only.
            press(&mut h, Role::ComboBox, "Model");
            assert!(h.query_by_label("Gem Y").is_some(), "{size:?}");
            h.key_press(egui::Key::Escape);
            h.run_steps(6);
            assert!(
                h.query_by_label("Gem Y").is_none(),
                "Esc closes the list at {size:?}"
            );
            assert!(
                h.query_by_label("New job").is_some(),
                "and leaves the sheet open at {size:?}"
            );
            h.key_press(egui::Key::Escape);
            h.run_steps(6);
            assert!(
                h.query_by_label("New job").is_none(),
                "Esc closes the sheet"
            );
            assert!(
                h.get_by_role_and_label(Role::Button, "More")
                    .accesskit_node()
                    .is_focused(),
                "the focus returns to the opener at {size:?}"
            );
        }
    }
}

const REPORT: &str = "Write an HTML report of each run and open it in the browser";

/// The box audit with a history open and a job in the form, at every size of the checklist.
#[test]
fn sched_runs_and_form_keep_their_spacing_at_every_size() {
    for theme in ["lucid-dark", "lucid-light"] {
        for size in double_press::UX_SIZES {
            let mut h = harness(theme, size, Some(REPORTS));
            desktop_in(&h.ctx, |_| true);
            open_history(&mut h);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme} {size:?}: {report:?}");
        }
    }
}
