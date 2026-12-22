// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The recovery supervisor, the thread-tail notice and the incident Submit dialog
//! (`recovery_supervisor.ts`, `incident_notice.ts`, `app.ts` 2600-2700) driven through the UI
//! against a fake engine and an injected clock.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Event, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::jobs::recovery::machine::{IncidentView, Trigger};
use lucid_ui::areas::jobs::recovery::{
    EngineRestart, Outcome, RecoveryRequest, RecoverySupervisor, RunId, RunOpts, Turn,
};
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const T0: i64 = 1_800_000_000_000;
const ID: &str = "20261221T101500Z-ab12";
const GOOD_URL: &str = "https://github.com/mlcyclops/lucidagentide/issues/new?title=%5Bincident%5D%20agent-child-failed&labels=incident&body=summary";

const IDLE_HEALTH: &str = r#"{"ok":true,"data":{"master":{"dead":false,"exhausted":false}}}"#;
const DEAD_HEALTH: &str = r#"{"ok":true,"data":{"master":{"dead":true,"exhausted":false}}}"#;
const IDLE: &str = r#"{"ok":true,"data":{"running":false}}"#;
const RUNNING: &str = r#"{"ok":true,"data":{"running":true}}"#;
const NO_INCIDENTS: &str = r#"{"ok":true,"data":[]}"#;

fn incident_json(url: &str) -> serde_json::Value {
    serde_json::json!({
        "id": ID, "kind": "agent-child-failed", "outcome": "recovered", "createdAt": T0,
        "issueTitle": "[incident] agent-child-failed (recovered, 1.0.0)",
        "issueBody": "## Incident\n\n- kind: agent-child-failed\n- outcome: recovered\n- version: 1.0.0",
        "issueUrl": url, "reportPath": "/data/incidents/20261221T101500Z-ab12.md", "seen": false,
    })
}

fn incident(url: &str) -> IncidentView {
    IncidentView::from_json(&incident_json(url)).expect("incident shape")
}

type Call = (String, String, Option<String>);

/// Answers each path from `routes`; an unrouted path fails as if the engine were down.
#[derive(Clone, Default)]
struct FakeEngine {
    routes: Arc<Mutex<HashMap<String, String>>>,
    calls: Arc<Mutex<Vec<Call>>>,
    /// Replies to routes answered with [`HANG`], never called.
    held: Arc<Mutex<Vec<EngineReply>>>,
}

/// A route body that never answers.
const HANG: &str = "HANG";

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeEngine").finish_non_exhaustive()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let m = if call.method == Method::Get {
            "GET"
        } else {
            "POST"
        };
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((m.into(), call.path.clone(), call.body.clone()));
        let body = self
            .routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&call.path)
            .cloned();
        if body.as_deref() == Some(HANG) {
            self.held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(reply);
            return;
        }
        reply(body.ok_or_else(|| EngineError::Failed("The engine did not answer.".into())));
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    sup: RecoverySupervisor,
    requests: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    now: i64,
    turn: Turn,
    out: Vec<RecoveryRequest>,
    toasts: Vec<ToastOpts>,
    external: Vec<String>,
}

impl State {
    fn route(&self, path: &str, body: &str) {
        self.engine
            .routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.into(), body.into());
    }

    fn calls(&self, path: &str) -> Vec<Call> {
        self.engine
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|c| c.1 == path)
            .cloned()
            .collect()
    }
}

fn harness_sized(theme_id: &str, size: Vec2) -> Harness<'static, State> {
    let state = State {
        sup: RecoverySupervisor::desktop(),
        requests: Requests::default(),
        engine: FakeEngine::default(),
        palette: theme::palette(theme_id).expect("theme"),
        now: T0,
        turn: Turn::Current,
        out: Vec::new(),
        toasts: Vec::new(),
        external: Vec::new(),
    };
    Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            theme::apply(ui.ctx(), s.palette);
            let ctx = AreaCtx::new(s.palette, &s.requests, &s.engine);
            let out = s.sup.ui(ui, &ctx, s.now, s.turn);
            s.out.extend(out);
            s.toasts.extend(s.requests.take_toasts());
            s.external.extend(s.requests.take_external());
        },
        state,
    )
}

fn harness() -> Harness<'static, State> {
    harness_sized("lucid-dark", WIDE)
}

fn step(h: &mut Harness<'static, State>, ms: i64) {
    h.state_mut().now += ms;
    h.run_steps(2);
}

/// A run that holds a turn view open.
const WAIT: RunOpts = RunOpts {
    waiting: true,
    can_retry: true,
};
/// A run for a send that already settled.
const SETTLED: RunOpts = RunOpts {
    waiting: false,
    can_retry: true,
};

fn trigger(h: &mut Harness<'static, State>, t: Trigger, opts: RunOpts) -> bool {
    let now = h.state().now;
    let ok = h.state_mut().sup.trigger(t, opts, now);
    h.run_steps(2);
    ok
}

fn has(h: &Harness<'static, State>, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

fn take_out(h: &mut Harness<'static, State>) -> Vec<RecoveryRequest> {
    std::mem::take(&mut h.state_mut().out)
}

fn reattach(h: &mut Harness<'static, State>) -> RunId {
    match take_out(h)[..] {
        [RecoveryRequest::Reattach(run)] => run,
        ref o => panic!("want one Reattach, got {o:?}"),
    }
}

fn resync(h: &mut Harness<'static, State>) -> RunId {
    match take_out(h)[..] {
        [RecoveryRequest::Resync(run)] => run,
        ref o => panic!("want one Resync, got {o:?}"),
    }
}

fn restart(h: &mut Harness<'static, State>) -> RunId {
    match take_out(h)[..] {
        [RecoveryRequest::RestartEngine(run)] => run,
        ref o => panic!("want one RestartEngine, got {o:?}"),
    }
}

fn toasts(h: &Harness<'static, State>) -> Vec<(String, String, ToastTone)> {
    h.state()
        .toasts
        .iter()
        .map(|t| (t.title.clone(), t.desc.clone(), t.tone))
        .collect()
}

#[test]
fn workspace_628_one_run_at_a_time_and_three_per_five_minutes() {
    let mut h = harness();
    h.state().route("/api/session-health", IDLE_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    for _ in 0..3 {
        assert!(
            trigger(&mut h, Trigger::SendUnreachable, SETTLED),
            "a run starts"
        );
        assert!(
            !h.state().sup.is_active(),
            "an idle engine ends the run at once"
        );
        step(&mut h, 1000);
    }
    assert!(
        !trigger(&mut h, Trigger::Reconnecting, WAIT),
        "fourth run inside 5 min"
    );
    step(&mut h, 5 * 60_000);
    assert!(
        trigger(&mut h, Trigger::ConnectionFailed, SETTLED),
        "window passed"
    );
    // A run in flight answers every trigger that arrives meanwhile.
    h.state().route("/api/chat/status", RUNNING);
    step(&mut h, 5 * 60_000);
    assert!(trigger(&mut h, Trigger::SendAlreadyRunning, SETTLED));
    assert!(
        !trigger(&mut h, Trigger::Reconnecting, WAIT),
        "one run at a time"
    );
}

#[test]
fn workspace_629_632_probes_every_3s_reattaches_twice_then_gives_up() {
    let mut h = harness();
    h.state().route("/api/session-health", IDLE_HEALTH);
    h.state().route("/api/chat/status", RUNNING);
    h.state().route("/api/incidents", NO_INCIDENTS);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    assert_eq!(
        h.state().calls("/api/session-health").len(),
        1,
        "probe at once"
    );
    assert_eq!(h.state().calls("/api/chat/status").len(), 1);
    let run = reattach(&mut h);
    assert!(has(&h, "Reconnecting to the running turn\u{2026}"));
    h.state_mut().sup.remedy_result(run, Outcome::Failed);
    h.run_steps(2);
    assert!(has(&h, "Checking the engine\u{2026}"));
    step(&mut h, 2999);
    assert_eq!(h.state().calls("/api/session-health").len(), 1, "waits 3 s");
    step(&mut h, 1);
    assert_eq!(
        h.state().calls("/api/session-health").len(),
        2,
        "probes at 3 s"
    );
    let run = reattach(&mut h);
    h.state_mut().sup.remedy_result(run, Outcome::Failed);
    h.run_steps(2);
    step(&mut h, 3000);
    assert!(take_out(&mut h).is_empty(), "no third reattach");
    assert!(has(
        &h,
        "The running turn could not be reconnected. Stop it, or wait and reconnect again."
    ));
    h.get_by_role_and_label(Role::Button, "Try again");
    assert!(
        h.query_by_label("Submit report").is_none(),
        "no report, no Submit"
    );
}

#[test]
fn workspace_629_633_resync_then_success_auto_hides_after_10s() {
    let mut h = harness();
    h.state().route("/api/session-health", IDLE_HEALTH);
    h.state()
        .route("/api/chat/status", r#"{"ok":true,"data":null}"#);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    let run = resync(&mut h);
    assert!(has(
        &h,
        "Reloading the conversation from the session\u{2026}"
    ));
    h.state_mut().sup.remedy_result(run, Outcome::Worked);
    h.run_steps(2);
    assert_eq!(take_out(&mut h), [RecoveryRequest::Done]);
    let done = "The turn is no longer running. The conversation was reloaded from the session.";
    assert!(has(&h, done));
    assert!(
        h.state().calls("/api/incidents").is_empty(),
        "no report to look up"
    );
    step(&mut h, 9_999);
    assert!(has(&h, done), "still shown");
    step(&mut h, 1);
    assert!(!has(&h, done), "SECURITY-211: hidden after 10 s");
}

#[test]
fn workspace_633_engine_ready_text() {
    let mut h = harness();
    h.state().route("/api/session-health", IDLE_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    trigger(&mut h, Trigger::SendUnreachable, SETTLED);
    assert!(has(&h, "The engine is answering again."));
}

#[test]
fn workspace_630_recovers_the_agent_once_and_offers_the_report() {
    let mut h = harness();
    h.state().route("/api/session-health", DEAD_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    h.state().route(
        "/api/recovery/recover",
        &format!(r#"{{"ok":true,"data":{{"ok":true,"sessionId":"s1","reason":"recovered","incidentId":"{ID}"}}}}"#),
    );
    let list = serde_json::json!({ "ok": true, "data": [incident_json(GOOD_URL)] }).to_string();
    h.state().route("/api/incidents", &list);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    let rec = h.state().calls("/api/recovery/recover");
    assert_eq!(
        rec,
        [(
            "POST".into(),
            "/api/recovery/recover".into(),
            Some("{}".into())
        )]
    );
    let run = resync(&mut h);
    h.state_mut().sup.remedy_result(run, Outcome::Worked);
    h.run_steps(3);
    assert_eq!(take_out(&mut h), [RecoveryRequest::Done]);
    assert!(has(
        &h,
        "The agent process was restarted and your session was reloaded. An incident report was saved."
    ));
    h.get_by_role_and_label(Role::Button, "Submit report");
    h.get_by_role_and_label(Role::Button, "Dismiss");
    let seen = h.state().calls("/api/incidents/seen");
    assert_eq!(
        seen[0].2.as_deref(),
        Some(r#"{"id":"20261221T101500Z-ab12"}"#)
    );
    // With a report the notice stays.
    step(&mut h, 20_000);
    assert!(has(&h, REPORT_SAVED_TEXT));
}

const REPORT_SAVED_TEXT: &str = "An incident report was saved.";

#[test]
fn workspace_631_engine_restart_once_per_page_then_reload() {
    let mut h = harness();
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 3000);
    assert!(
        take_out(&mut h).is_empty(),
        "two unreachable probes: keep probing"
    );
    step(&mut h, 3000);
    let run = restart(&mut h);
    assert!(has(&h, "Restarting the engine\u{2026}"));
    h.state_mut().sup.engine_restart_result(
        run,
        Some(EngineRestart {
            ok: true,
            reason: "restarted".into(),
            incident_id: None,
        }),
    );
    h.run_steps(2);
    assert!(has(&h, "The engine was restarted. Reloading the window."));
    step(&mut h, 1199);
    assert!(take_out(&mut h).is_empty(), "no reload before 1200 ms");
    step(&mut h, 1);
    assert_eq!(take_out(&mut h), [RecoveryRequest::ReloadWindow]);
    // Same page (the shell did not reload): never a second automatic restart.
    h.state().route("/api/incidents", NO_INCIDENTS);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 3000);
    step(&mut h, 3000);
    assert!(take_out(&mut h).is_empty(), "no RestartEngine");
    assert!(has(
        &h,
        "The engine is not answering and could not be restarted automatically. Restart LUCID if this continues."
    ));
}

#[test]
fn workspace_634_rate_limited_restart_text() {
    let mut h = harness();
    h.state().route("/api/incidents", NO_INCIDENTS);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 3000);
    step(&mut h, 3000);
    let run = restart(&mut h);
    h.state_mut().sup.engine_restart_result(
        run,
        Some(EngineRestart {
            ok: false,
            reason: "rate-limited".into(),
            incident_id: None,
        }),
    );
    h.run_steps(3);
    assert!(has(
        &h,
        "It was already restarted less than a minute ago, so LUCID did not try again."
    ));
}

#[test]
fn workspace_634_agent_not_recovered_with_report_and_635_try_again() {
    let mut h = harness();
    h.state().route("/api/session-health", DEAD_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    h.state().route(
        "/api/recovery/recover",
        r#"{"ok":true,"data":{"ok":false,"sessionId":null,"reason":"spawn failed"}}"#,
    );
    let mut inc = incident_json(GOOD_URL);
    inc["createdAt"] = serde_json::json!(T0 - 60_000);
    let list = serde_json::json!({ "ok": true, "data": [inc] }).to_string();
    h.state().route("/api/incidents", &list);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 3000);
    assert!(has(
        &h,
        "The agent process could not be restarted. Start a new session, or restart LUCID if this continues. An incident report was saved."
    ));
    h.get_by_role_and_label(Role::Button, "Submit report");
    h.get_by_role_and_label(Role::Button, "Try again").click();
    h.run_steps(2);
    assert_eq!(take_out(&mut h), [RecoveryRequest::Retry]);
    assert!(!has(&h, "could not be restarted"), "notice cleared");
}

#[test]
fn workspace_629_turn_view_gone_stops_quietly() {
    let mut h = harness();
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    assert!(has(&h, "Checking the engine\u{2026}"));
    h.state_mut().turn = Turn::MovedOn;
    step(&mut h, 3000);
    assert!(!h.state().sup.is_active());
    assert!(!has(&h, "Checking the engine"));
    assert_eq!(
        h.state().calls("/api/session-health").len(),
        1,
        "no more probes"
    );
}

#[test]
fn security_209_210_212_incident_notice_replaced_then_dismissed() {
    let mut h = harness();
    h.state_mut()
        .sup
        .show_incident_notice(incident(GOOD_URL), None);
    h.state_mut()
        .sup
        .show_incident_notice(incident(GOOD_URL), None);
    h.run_steps(2);
    let text = "The agent process failed and was restarted. An incident report was saved.";
    assert_eq!(
        h.query_all_by_label(text).count(),
        1,
        "replaced, not stacked"
    );
    assert_eq!(h.query_all_by_label("Submit report").count(), 1);
    h.get_by_role_and_label(Role::Button, "Dismiss").click();
    h.run_steps(2);
    assert!(!has(&h, text), "Dismiss removes it");
    let mut v = incident_json(GOOD_URL);
    v["kind"] = "unclean-shutdown".into();
    let inc = IncidentView::from_json(&v).expect("shape");
    h.state_mut().sup.show_incident_notice(inc, None);
    h.run_steps(2);
    assert!(has(
        &h,
        "LUCID did not close cleanly last time. An incident report was saved."
    ));
}

fn open_dialog(url: &str, sup: RecoverySupervisor) -> Harness<'static, State> {
    let mut h = harness();
    h.state_mut().sup = sup;
    h.state_mut().sup.show_incident_notice(incident(url), None);
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Submit report")
        .click();
    h.run_steps(3);
    assert!(has(&h, "Submit an incident report"), "dialog open");
    h
}

#[test]
fn security_218_219_dialog_text_and_summary_preview() {
    let h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    assert!(has(
        &h,
        "The report was redacted before it was saved. It contains no prompts, no chat transcripts, no API keys or tokens, no e-mail addresses, and no home folder path."
    ));
    assert!(has(&h, "GitHub issues are public."));
    assert!(has(
        &h,
        "Only the summary below is prefilled in the new issue. The full report stays on this computer; review it before you attach it."
    ));
    h.get_by_label("Issue summary (prefilled)");
    assert!(has(&h, "- kind: agent-child-failed"));
}

#[test]
fn security_220_open_issue_is_focused_opens_and_marks_seen() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    assert!(
        h.get_by_role_and_label(Role::Button, "Open GitHub issue")
            .is_focused(),
        "focused by default"
    );
    h.get_by_role_and_label(Role::Button, "Open GitHub issue")
        .click();
    h.run_steps(2);
    assert_eq!(h.state().external, [GOOD_URL]);
    assert_eq!(h.state().calls("/api/incidents/seen").len(), 1);
}

#[test]
fn security_221_bad_link_is_refused() {
    let mut h = open_dialog(
        "https://evil.test/mlcyclops/lucidagentide/issues/new",
        RecoverySupervisor::desktop(),
    );
    h.get_by_role_and_label(Role::Button, "Open GitHub issue")
        .click();
    h.run_steps(2);
    assert!(h.state().external.is_empty(), "nothing opened");
    assert_eq!(toasts(&h), [(
        "Link refused".into(),
        "This report's issue link does not point at the LUCID repository, so it was not opened.".into(),
        ToastTone::Danger,
    )]);
    assert!(
        h.state().calls("/api/incidents/seen").is_empty(),
        "not marked seen"
    );
}

#[test]
fn security_222_show_report_file_desktop_only() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    h.get_by_role_and_label(Role::Button, "Show report file")
        .click();
    h.run_steps(2);
    assert_eq!(
        take_out(&mut h),
        [RecoveryRequest::ShowInFolder(
            "/data/incidents/20261221T101500Z-ab12.md".into()
        )]
    );
    h.state_mut().sup.report_reveal(Outcome::Failed);
    h.run_steps(2);
    assert_eq!(
        toasts(&h),
        [(
            "Could not show the report".into(),
            "The report file could not be revealed in its folder.".into(),
            ToastTone::Warn,
        )]
    );
    let h = open_dialog(GOOD_URL, RecoverySupervisor::new());
    assert!(
        h.query_by_label("Show report file").is_none(),
        "browser build has no reveal"
    );
}

#[test]
fn security_223_copy_full_report() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    h.state().route(
        &format!("/api/incidents/report?id={ID}"),
        r##"{"ok":true,"data":{"markdown":"# Incident report\n\nredacted"}}"##,
    );
    h.get_by_role_and_label(Role::Button, "Copy full report")
        .click();
    let mut copied = false;
    for _ in 0..3 {
        h.run_steps(1);
        copied |= h.output().platform_output.commands.iter().any(|c| {
            matches!(c, egui::OutputCommand::CopyText(t) if t == "# Incident report\n\nredacted")
        });
    }
    assert!(copied, "the redacted markdown is on the clipboard");
    assert_eq!(
        toasts(&h),
        [(
            "Report copied".into(),
            "Review it before you paste it anywhere.".into(),
            ToastTone::Ok
        )]
    );
}

#[test]
fn security_224_report_unavailable() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    h.get_by_role_and_label(Role::Button, "Copy full report")
        .click();
    h.run_steps(2);
    assert_eq!(
        toasts(&h),
        [(
            "Report unavailable".into(),
            "The full report could not be read.".into(),
            ToastTone::Warn
        )]
    );
}

#[test]
fn security_225_not_now_esc_and_backdrop_close() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    h.get_by_role_and_label(Role::Button, "Not now").click();
    h.run_steps(2);
    assert!(!has(&h, "Submit an incident report"), "Not now");

    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(!has(&h, "Submit an incident report"), "Esc");
    assert!(
        h.get_by_role_and_label(Role::Button, "Submit report")
            .is_focused(),
        "focus returns"
    );

    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    let p = Pos2::new(8.0, WIDE.y - 8.0);
    h.event(Event::PointerMoved(p));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    h.run_steps(1);
    assert!(!has(&h, "Submit an incident report"), "backdrop");
}

fn evidence_notice(theme_id: &str, size: Vec2, tag: &str) {
    let mut h = harness_sized(theme_id, size);
    h.state().route("/api/session-health", DEAD_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    h.state().route(
        "/api/recovery/recover",
        r#"{"ok":true,"data":{"ok":false,"sessionId":null,"reason":"x"}}"#,
    );
    let list = serde_json::json!({ "ok": true, "data": [incident_json(GOOD_URL)] }).to_string();
    h.state().route("/api/incidents", &list);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 3000);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{theme_id} {tag}: {report:?}");
    shot(
        &mut h,
        &format!("WORKSPACE-634-recovery-give-up-{theme_id}-{tag}-after"),
    );
}

fn evidence_dialog(theme_id: &str, size: Vec2, tag: &str) {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    h.set_size(size);
    h.state_mut().palette = theme::palette(theme_id).expect("theme");
    h.run_steps(3);
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{theme_id} {tag}: {report:?}");
    shot(
        &mut h,
        &format!("SECURITY-218-incident-submit-{theme_id}-{tag}-after"),
    );
}

fn shot(h: &mut Harness<'static, State>, name: &str) {
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn workspace_634_snapshot_dark_wide() {
    evidence_notice("lucid-dark", WIDE, "wide");
}

#[test]
fn workspace_634_snapshot_dark_narrow() {
    evidence_notice("lucid-dark", NARROW, "narrow");
}

#[test]
fn workspace_634_snapshot_light_wide() {
    evidence_notice("lucid-light", WIDE, "wide");
}

#[test]
fn workspace_634_snapshot_light_narrow() {
    evidence_notice("lucid-light", NARROW, "narrow");
}

#[test]
fn security_218_snapshot_dark_wide() {
    evidence_dialog("lucid-dark", WIDE, "wide");
}

#[test]
fn security_218_snapshot_dark_narrow() {
    evidence_dialog("lucid-dark", NARROW, "narrow");
}

#[test]
fn security_218_snapshot_light_wide() {
    evidence_dialog("lucid-light", WIDE, "wide");
}

#[test]
fn security_218_snapshot_light_narrow() {
    evidence_dialog("lucid-light", NARROW, "narrow");
}

#[test]
fn workspace_629_unanswered_probe_counts_as_unreached_after_5s() {
    let mut h = harness();
    h.state().route("/api/session-health", HANG);
    h.state().route("/api/chat/status", HANG);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 4999);
    assert_eq!(h.state().calls("/api/session-health").len(), 1);
    assert!(take_out(&mut h).is_empty(), "still waiting on the probe");
    // Three probes, each timed out (5 s) plus the 3 s gap: the restart is asked for.
    let mut out = Vec::new();
    for _ in 0..30 {
        step(&mut h, 1000);
        out.extend(take_out(&mut h));
    }
    assert!(
        matches!(out[..], [RecoveryRequest::RestartEngine(_)]),
        "{out:?}"
    );
    assert_eq!(h.state().calls("/api/session-health").len(), 3);
}

#[test]
fn workspace_630_unanswered_recover_counts_as_failed_after_90s() {
    let mut h = harness();
    h.state().route("/api/session-health", DEAD_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    h.state().route("/api/recovery/recover", HANG);
    h.state().route("/api/incidents", NO_INCIDENTS);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    step(&mut h, 89_999);
    assert!(has(&h, "Restarting the agent process\u{2026}"));
    step(&mut h, 1);
    step(&mut h, 3000);
    assert!(has(&h, "The agent process could not be restarted."));
    assert_eq!(h.state().calls("/api/recovery/recover").len(), 1, "once");
}

#[test]
fn workspace_634_unanswered_incidents_is_an_empty_list_and_blocks_a_new_run() {
    let mut h = harness();
    h.state().route("/api/session-health", IDLE_HEALTH);
    h.state().route("/api/chat/status", IDLE);
    h.state().route("/api/incidents", HANG);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    let run = resync(&mut h);
    h.state_mut().sup.remedy_result(run, Outcome::Failed);
    h.run_steps(2);
    assert!(!h.state().sup.is_active());
    assert!(
        !trigger(&mut h, Trigger::Reconnecting, WAIT),
        "the last run's report lookup is still out"
    );
    step(&mut h, 9_999);
    assert!(!has(&h, "could not be reloaded"));
    step(&mut h, 1);
    assert!(has(
        &h,
        "The conversation could not be reloaded from the session. Open it again from the sessions list."
    ));
    assert!(h.query_by_label("Submit report").is_none(), "no report");
    assert!(trigger(&mut h, Trigger::Reconnecting, WAIT));
}

/// Two unreachable probes then a third: the restart is asked for.
fn to_restart(h: &mut Harness<'static, State>) -> RunId {
    trigger(h, Trigger::Reconnecting, WAIT);
    step(h, 3000);
    step(h, 3000);
    restart(h)
}

#[test]
fn workspace_631_restart_answer_reloads_even_after_the_user_moved_on() {
    let mut h = harness();
    let run = to_restart(&mut h);
    h.state_mut().turn = Turn::MovedOn;
    step(&mut h, 5000);
    assert!(h.state().sup.is_active(), "still waiting for the restart");
    h.state_mut().sup.engine_restart_result(
        run,
        Some(EngineRestart {
            ok: true,
            reason: "restarted".into(),
            incident_id: None,
        }),
    );
    h.run_steps(2);
    assert!(has(&h, "The engine was restarted. Reloading the window."));
    step(&mut h, 1200);
    assert_eq!(take_out(&mut h), [RecoveryRequest::ReloadWindow]);
}

#[test]
fn workspace_629_a_late_answer_for_a_dropped_run_is_ignored() {
    let mut h = harness();
    h.state().route("/api/session-health", IDLE_HEALTH);
    h.state().route("/api/chat/status", RUNNING);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    let a = reattach(&mut h);
    h.state_mut().turn = Turn::MovedOn;
    h.run_steps(2);
    assert!(!h.state().sup.is_active(), "run A dropped");
    h.state_mut().turn = Turn::Current;
    h.state()
        .route("/api/chat/status", r#"{"ok":true,"data":null}"#);
    trigger(&mut h, Trigger::Reconnecting, WAIT);
    let b = resync(&mut h);
    assert_ne!(a, b);
    h.state_mut().sup.remedy_result(a, Outcome::Worked);
    h.run_steps(2);
    assert!(take_out(&mut h).is_empty(), "A's answer does not end B");
    assert!(has(
        &h,
        "Reloading the conversation from the session\u{2026}"
    ));
    h.state_mut().sup.remedy_result(b, Outcome::Worked);
    h.run_steps(2);
    assert_eq!(take_out(&mut h), [RecoveryRequest::Done]);
}

#[test]
fn workspace_631_unanswered_restart_is_unavailable_after_120s() {
    let mut h = harness();
    h.state().route("/api/incidents", NO_INCIDENTS);
    let run = to_restart(&mut h);
    step(&mut h, 119_999);
    assert!(h.state().sup.is_active(), "still waiting");
    step(&mut h, 1);
    step(&mut h, 1);
    assert!(!h.state().sup.is_active(), "gave up");
    assert!(has(&h, "could not be restarted automatically"));
    // The answer that finally arrives changes nothing.
    h.state_mut().sup.engine_restart_result(
        run,
        Some(EngineRestart {
            ok: true,
            reason: "restarted".into(),
            incident_id: None,
        }),
    );
    step(&mut h, 2000);
    assert!(take_out(&mut h).is_empty(), "no reload");
}

#[test]
fn security_224_unanswered_copy_gives_up_after_10s_and_ignores_the_late_answer() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    let path = format!("/api/incidents/report?id={ID}");
    h.state().route(&path, HANG);
    h.get_by_role_and_label(Role::Button, "Copy full report")
        .click();
    h.run_steps(2);
    step(&mut h, 9_999);
    assert!(toasts(&h).is_empty(), "still waiting");
    step(&mut h, 1);
    assert_eq!(
        toasts(&h),
        [(
            "Report unavailable".into(),
            "The full report could not be read.".into(),
            ToastTone::Warn
        )]
    );
    let held = std::mem::take(
        &mut *h
            .state()
            .engine
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for reply in held {
        reply(Ok(r##"{"ok":true,"data":{"markdown":"# late"}}"##.into()));
    }
    let mut copied = false;
    for _ in 0..3 {
        h.run_steps(1);
        copied |= h
            .output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(_)));
    }
    assert!(!copied, "a late answer never reaches the clipboard");
    assert_eq!(toasts(&h).len(), 1);
}

#[test]
fn security_224_an_answer_past_the_deadline_with_no_frame_between_is_not_copied() {
    let mut h = open_dialog(GOOD_URL, RecoverySupervisor::desktop());
    let path = format!("/api/incidents/report?id={ID}");
    h.state().route(&path, HANG);
    h.get_by_role_and_label(Role::Button, "Copy full report")
        .click();
    h.run_steps(2);
    let held = std::mem::take(
        &mut *h
            .state()
            .engine
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    for reply in held {
        reply(Ok(r##"{"ok":true,"data":{"markdown":"# late"}}"##.into()));
    }
    step(&mut h, 60_000);
    assert_eq!(
        toasts(&h).first().map(|t| t.0.as_str()),
        Some("Report unavailable")
    );
}

#[test]
fn workspace_633_notice_is_a_polite_status_region() {
    let mut h = harness();
    h.state_mut()
        .sup
        .show_incident_notice(incident(GOOD_URL), None);
    h.run_steps(2);
    let region = h.get_by_role(Role::Status);
    assert_eq!(
        region.accesskit_node().live(),
        egui::accesskit::Live::Polite
    );
}

#[test]
fn security_220_valid_link_the_shell_refuses_still_marks_seen() {
    // Passes the renderer's check (the URL parser trims), fails open_external (whitespace).
    let url = format!(" {GOOD_URL} ");
    let mut h = open_dialog(&url, RecoverySupervisor::desktop());
    h.get_by_role_and_label(Role::Button, "Open GitHub issue")
        .click();
    h.run_steps(2);
    assert!(h.state().external.is_empty(), "nothing opened");
    assert_eq!(
        toasts(&h),
        [(
            "Could not open the link".into(),
            "The issue page could not be opened in your browser.".into(),
            ToastTone::Info,
        )]
    );
    assert_eq!(h.state().calls("/api/incidents/seen").len(), 1);
}
