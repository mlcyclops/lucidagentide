// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! After stills of the startup recovery and the incident report, in the whole window: each state in
//! both themes, wide and narrow, with a box audit of each.

mod lockdown_off;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{
    Engine, EngineCall, EngineError, EngineReply, EngineStream, StreamCall, StreamSink,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;
use serde_json::{Value as Json, json};

const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const INCIDENTS: &str = include_str!("../../../fixtures/lucid-ui/jobs/recovery/incidents.json");
const UNCLEAN: &str = "LUCID did not close cleanly last time.";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers `routes`; a `null` route never answers and any other path is refused.
#[derive(Clone, Default)]
struct Fake {
    routes: HashMap<&'static str, Json>,
    held: Arc<Mutex<Vec<EngineReply>>>,
    /// Paths asked, in order; a sent prompt is `/api/chat`.
    calls: Arc<Mutex<Vec<String>>>,
    sinks: Arc<Mutex<Vec<StreamSink>>>,
}

impl fmt::Debug for Fake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fake").finish_non_exhaustive()
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let path = call.path.split('?').next().unwrap_or_default();
        lock(&self.calls).push(path.to_owned());
        match self.routes.get(path) {
            Some(Json::Null) => lock(&self.held).push(reply),
            // The one route here that answers without an `ok` (`desktop/dev.ts`).
            Some(data) if path == "/api/chat/status" => {
                reply(Ok(json!({ "data": data }).to_string()));
            }
            Some(data) => reply(Ok(json!({ "ok": true, "data": data }).to_string())),
            None => reply(Err(EngineError::Failed("HTTP 500".into()))),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, _call: StreamCall) -> EngineStream {
        lock(&self.calls).push("/api/chat".to_owned());
        let (stream, sink) = EngineStream::new();
        lock(&self.sinks).push(sink);
        stream
    }
}

fn golden() -> Json {
    serde_json::from_str(INCIDENTS).expect("incidents.json parses")
}

fn view_of(kind: &str) -> Json {
    golden()["kinds"][kind]["view"].clone()
}

/// The window two seconds after a launch that found `kinds` unseen.
fn launch(
    kinds: &[&str],
    previous: &Json,
    resume: &Json,
    settled: &str,
    theme: &str,
    size: Vec2,
) -> Harness<'static, Shell> {
    let incidents: Vec<Json> = kinds.iter().map(|k| view_of(k)).collect();
    let routes = HashMap::from([
        (
            "/api/recovery/state",
            json!({ "previous": previous, "currentSessionId": null, "incidents": incidents }),
        ),
        (
            "/api/chat/status",
            json!({ "turnId": "t1", "sessionId": "s1", "startedAt": 1_800_000_000_000_u64, "running": false }),
        ),
        ("/api/recovery/resume", resume.clone()),
        (
            "/api/incidents/update",
            golden()["settled"][settled].clone(),
        ),
        ("/api/incidents/seen", json!({ "ok": true })),
        (
            "/api/session",
            json!({
                "messages": [
                    { "role": "user", "text": "Rename the settings page title.", "turn": 1 },
                    { "role": "assistant", "text": "Done: the title now reads Preferences." }
                ],
                "total": 2, "userTotal": 1, "steps": []
            }),
        ),
    ]);
    open(
        Fake {
            routes,
            ..Fake::default()
        },
        theme,
        size,
    )
}

fn open(fake: Fake, theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(fake));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run_steps(8);
    h
}

/// Opens `row` in both themes and sizes, audits it and takes its still.
fn stills(row: &str, open: impl Fn(&str, Vec2) -> Harness<'static, Shell>) -> SnapshotResults {
    let mut results = SnapshotResults::new();
    for theme in ["lucid-dark", "lucid-light"] {
        for (width, size) in [
            ("wide", Vec2::new(1320.0, 860.0)),
            ("narrow", Vec2::new(MIN_SIZE[0], MIN_SIZE[1])),
        ] {
            let mut h = open(theme, size);
            let name = format!("{row}-after-{theme}-{width}");
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{name}: {report:?}");
            h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
            results.extend_harness(&mut h);
        }
    }
    results
}

fn previous() -> Json {
    json!({ "sessionId": "s-old", "cwd": "/work", "at": 0 })
}

#[test]
fn security_213_restoring() {
    let _results = stills("SECURITY-213", |theme, size| {
        let h = launch(
            &["unclean-shutdown"],
            &previous(),
            &Json::Null,
            "recovered",
            theme,
            size,
        );
        h.get_by_label(&format!(
            "{UNCLEAN} Restoring your previous session\u{2026}"
        ));
        h
    });
}

#[test]
fn security_214_restored_with_its_conversation() {
    let _results = stills("SECURITY-214", |theme, size| {
        let h = launch(
            &["unclean-shutdown"],
            &previous(),
            &json!({ "ok": true, "sessionId": "s-old" }),
            "recovered",
            theme,
            size,
        );
        h.get_by_label_contains(&format!("{UNCLEAN} Your previous session was restored."));
        h.get_by_label_contains("Done: the title now reads Preferences.");
        h
    });
}

#[test]
fn security_215_not_recovered() {
    let _results = stills("SECURITY-215", |theme, size| {
        let h = launch(
            &["unclean-shutdown"],
            &previous(),
            &json!({ "ok": false, "error": "gone" }),
            "not-recovered",
            theme,
            size,
        );
        h.get_by_label_contains(
            "Your previous session could not be recovered. A new session was started.",
        );
        h
    });
}

#[test]
fn security_216_no_previous_session() {
    let _results = stills("SECURITY-216", |theme, size| {
        let h = launch(
            &["unclean-shutdown"],
            &Json::Null,
            &Json::Null,
            "recovered",
            theme,
            size,
        );
        h.get_by_label(&format!("{UNCLEAN} An incident report was saved."));
        h
    });
}

#[test]
fn security_217_other_incidents() {
    let _results = stills("SECURITY-217", |theme, size| {
        let h = launch(
            &[
                "leftover-processes",
                "session-unrecoverable",
                "agent-child-failed",
                "recovery-exhausted",
            ],
            &previous(),
            &json!({ "ok": true, "sessionId": "s-old" }),
            "recovered",
            theme,
            size,
        );
        assert_eq!(h.query_all_by_label("Submit report").count(), 4);
        h.get_by_label_contains("Your previous session was restored.");
        h
    });
}

#[test]
fn security_227_report_dialog() {
    let _results = stills("SECURITY-227", |theme, size| {
        let mut h = launch(
            &["leftover-processes"],
            &Json::Null,
            &Json::Null,
            "not-recovered",
            theme,
            size,
        );
        h.get_by_role_and_label(Role::Button, "Submit report")
            .click();
        h.run_steps(4);
        h.get_by_label("Submit an incident report");
        h.get_by_label_contains("- Outcome: Recovery in progress");
        h
    });
}

/// Types a prompt and presses Enter.
fn send(h: &mut Harness<'static, Shell>) {
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.get_by_role(Role::MultilineTextInput).type_text("hello");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
}

/// The whole window: a prompt sent before the restore keeps its turn, and one typed while the turn
/// status is read is not sent.
#[test]
fn security_216_a_prompt_and_the_restore_never_cross() {
    let state = json!({
        "previous": previous(), "currentSessionId": null, "incidents": [view_of("unclean-shutdown")],
    });
    let idle = json!({ "turnId": "t1", "sessionId": "s1", "startedAt": 1, "running": false });
    let window = |state: Json, status: Json| {
        let fake = Fake {
            routes: HashMap::from([
                ("/api/recovery/state", state),
                ("/api/chat/status", status),
                ("/api/recovery/resume", Json::Null),
            ]),
            ..Fake::default()
        };
        (
            open(fake.clone(), "lucid-dark", Vec2::new(1320.0, 860.0)),
            fake,
        )
    };
    let asked = |f: &Fake, path: &str| lock(&f.calls).iter().filter(|c| *c == path).count();

    let (mut h, fake) = window(Json::Null, idle);
    send(&mut h);
    assert_eq!(asked(&fake, "/api/chat"), 1, "sent");
    let reply = lock(&fake.held).pop().expect("the state read is out");
    reply(Ok(json!({ "ok": true, "data": state }).to_string()));
    h.run_steps(4);
    assert_eq!(asked(&fake, "/api/recovery/resume"), 0, "the turn is kept");
    h.get_by_label("Stop");

    let (mut h, fake) = window(state, Json::Null);
    send(&mut h);
    assert_eq!(asked(&fake, "/api/chat"), 0, "Send waits");
    let reply = lock(&fake.held).pop().expect("the status read is out");
    reply(Ok(json!({ "data": null }).to_string()));
    h.run_steps(4);
    assert_eq!(asked(&fake, "/api/recovery/resume"), 1);
    assert_eq!(asked(&fake, "/api/chat"), 0, "and through the restore");
}
