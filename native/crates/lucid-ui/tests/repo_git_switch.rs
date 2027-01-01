// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Opening a session and starting a new one, driven through the whole window against a fake
//! engine: the list, the dialog slot and the conversation together (WORKSPACE-568..586).

mod lockdown_off;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{AreaId, Engine, EngineCall, EngineError, EngineReply};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const STAY: &str = "Stay here";
const AGENT: &str = "Open as an agent";
const STOP: &str = "Stop it and switch";
const UNCONFIRMED: &str =
    "The engine did not confirm the session switch. Reconnect to check before sending.";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the fake engine says.
#[derive(Debug)]
struct World {
    busy: Option<&'static str>,
    main: &'static str,
    lanes: &'static str,
    /// The body of `/api/session/load` and `/api/newSession`; `None` is no answer.
    load: Option<&'static str>,
    spawn: &'static str,
    chat_status: &'static str,
    /// Messages of every transcript, and the claimed total when longer.
    total: Option<u32>,
    page_fails: bool,
    /// A line of LUCID's in front of the question of every page (the agent's process was replaced).
    note: Option<&'static str>,
    calls: Vec<(String, String)>,
    /// Hold `/api/session/busy` replies here instead of answering.
    hold_busy: bool,
    held: Vec<Held>,
    /// The engine is still starting.
    down: bool,
    /// `data` of `/api/recovery/state`; `None` is a failed read.
    recovery: Option<String>,
    /// Replies of these paths stay in `held`.
    hold: &'static [&'static str],
    /// The body of `/api/recovery/resume`; `None` is no answer.
    resume: Option<&'static str>,
}

struct Held(EngineReply);

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held")
    }
}

impl Default for World {
    fn default() -> Self {
        Self {
            busy: None,
            main: "a",
            lanes: "[]",
            load: Some(r#"{"ok":true}"#),
            spawn: r#"{"ok":true,"data":{"ok":true,"lane":{"id":"l9"}}}"#,
            chat_status: r#"{"ok":true,"data":{"running":false}}"#,
            total: None,
            page_fails: false,
            note: None,
            calls: Vec::new(),
            hold_busy: false,
            held: Vec::new(),
            down: false,
            recovery: None,
            hold: &[],
            resume: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn with(change: impl FnOnce(&mut World)) -> Self {
        let fake = Self::default();
        change(&mut lock(&fake.0));
        fake
    }

    fn calls(&self, prefix: &str) -> Vec<(String, String)> {
        lock(&self.0)
            .calls
            .iter()
            .filter(|(p, _)| p.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn busy_body(w: &World) -> String {
        let busy = w.busy.map_or("null".into(), |b| format!("\"{b}\""));
        format!(
            r#"{{"ok":true,"data":{{"busy":{busy},"sessionId":"{}"}}}}"#,
            w.main
        )
    }
}

fn list() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs_f64()
        * 1000.0;
    let row = |id: &str, title: &str, age_s: f64, turns: u32, extra: &str| {
        let at = now - age_s * 1000.0;
        format!(
            r#"{{"id":"{id}","title":"{title}","model":"anthropic/claude-opus-5-5","updatedAt":{at},"turns":{turns}{extra}}}"#
        )
    };
    let rows = [
        row("a", "Fix the flaky login test", 20.0, 3, ""),
        row("b", "Review the release notes", 300.0, 4, ""),
        row("c", "Port the sidebar", 7200.0, 12, ""),
        row(
            "i",
            "From another machine",
            90_000.0,
            2,
            r#","imported":true"#,
        ),
    ];
    format!(
        r#"{{"ok":true,"data":{{"sessions":[{}]}}}}"#,
        rows.join(",")
    )
}

fn page(id: &str, total: Option<u32>, note: Option<&str>) -> String {
    let note = note.map_or_else(String::new, |n| format!(r#","note":"{n}""#));
    format!(
        r#"{{"ok":true,"data":{{"messages":[{{"role":"user","text":"Question of {id}","turn":1{note}}},{{"role":"assistant","text":"Answer of {id}"}}],"total":{},"userTotal":1,"steps":[]}}}}"#,
        total.unwrap_or(2)
    )
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let mut w = lock(&self.0);
        let sent = call.body.clone().unwrap_or_default();
        w.calls.push((call.path.clone(), sent));
        let path = call.path.as_str();
        if w.hold.contains(&path) {
            w.held.push(Held(reply));
            return;
        }
        let body = if path == "/api/session/busy" {
            if w.hold_busy {
                w.held.push(Held(reply));
                return;
            }
            Some(Self::busy_body(&w))
        } else if path.starts_with("/api/sessions") {
            Some(list())
        } else if let Some(query) = path.strip_prefix("/api/session?id=") {
            let id = query.split('&').next().unwrap_or_default();
            (!w.page_fails).then(|| page(id, w.total, w.note))
        } else {
            match path {
                "/api/fleet/status" => {
                    Some(format!(r#"{{"ok":true,"data":{{"lanes":{}}}}}"#, w.lanes))
                }
                "/api/session/load" | "/api/newSession" => w.load.map(str::to_owned),
                "/api/fleet/spawn" => Some(w.spawn.to_owned()),
                "/api/workspace" => Some(r#"{"ok":true,"data":{"current":"/work"}}"#.into()),
                "/api/chat/status" => Some(w.chat_status.to_owned()),
                "/api/recovery/resume" => w.resume.map(str::to_owned),
                "/api/recovery/state" => w
                    .recovery
                    .as_ref()
                    .map(|d| format!(r#"{{"ok":true,"data":{d}}}"#)),
                _ => None,
            }
        };
        drop(w);
        reply(body.ok_or_else(|| EngineError::Failed("HTTP 500".into())));
    }

    fn is_running(&self) -> bool {
        !lock(&self.0).down
    }
}

#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

type Window = Harness<'static, Shell>;

fn composer(h: &Window) -> String {
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .value()
        .unwrap_or_default()
}

fn type_and_enter(h: &mut Window, text: &str) {
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    settle(h);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .type_text(text);
    settle(h);
    h.key_press(Key::Enter);
    settle(h);
}

fn window_at(fake: &Fake, theme: &str, size: Vec2) -> Window {
    let mut shell = Shell::new(Box::new(fake.clone()));
    shell.set_theme(theme);
    shell.set_nav(Nav::default().open(AreaId::RepoGit));
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    settle(&mut h);
    h
}

fn window(fake: &Fake) -> Window {
    window_at(fake, "lucid-dark", WIDE)
}

/// A few frames: replies land, events reach the areas, the dialog is measured.
fn settle(h: &mut Window) {
    h.run_steps(8);
}

/// A dropped image is read on a thread of its own, so it is on the strip when that thread has run,
/// not after a number of frames. Until then Send is refused.
fn until_image_is_on_the_strip(h: &mut Window) {
    let end = Instant::now() + Duration::from_secs(60);
    while h.query_by_label("Remove image").is_none() {
        assert!(Instant::now() < end, "the dropped image never came");
        std::thread::sleep(Duration::from_millis(5));
        h.run_steps(1);
    }
}

fn click(h: &mut Window, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

fn open(h: &mut Window, title: &str) {
    click(h, &format!("Session: {title}"));
}

fn has(h: &Window, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn loads(fake: &Fake) -> Vec<String> {
    fake.calls("/api/session/load")
        .into_iter()
        .map(|(_, body)| body)
        .collect()
}

#[test]
fn clicking_a_row_loads_it_in_main_and_shows_its_transcript() {
    let fake = Fake::default();
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    assert_eq!(loads(&fake), [r#"{"id":"b","force":false}"#]);
    assert_eq!(h.state().nav(), Nav::default());
    assert!(has(&h, "Question of b") && has(&h, "Answer of b"));
    assert_eq!(
        fake.calls("/api/session?id=")[0].0,
        "/api/session?id=b&limit=400"
    );
    assert!(!has(&h, "Showing the last"));
}

#[test]
fn a_reopened_chat_shows_the_line_about_a_new_agent_process_as_a_note() {
    let fake = Fake::with(|w| w.note = Some("The agent process was restarted after an idle time."));
    let mut h = window(&fake);
    open(&mut h, "Port the sidebar");
    assert!(has(&h, "Question of c"));
    assert!(has(
        &h,
        "The agent process was restarted after an idle time."
    ));
    lock(&fake.0).note = None;
    open(&mut h, "Review the release notes");
    assert!(has(&h, "Question of b"));
    assert!(!has(&h, "The agent process was restarted"));
}

#[test]
fn a_long_transcript_says_how_much_it_shows() {
    let fake = Fake::with(|w| w.total = Some(900));
    let mut h = window(&fake);
    open(&mut h, "Port the sidebar");
    assert!(has(&h, "Showing the last 2 of 900 messages"));
}

#[test]
fn a_reopened_session_paints_its_cached_transcript() {
    let fake = Fake::default();
    let mut h = window(&fake);
    open(&mut h, "Port the sidebar");
    lock(&fake.0).page_fails = true;
    open(&mut h, "Port the sidebar");
    assert!(has(&h, "Answer of c"));
    assert!(!has(&h, "Couldn't load"));
}

#[test]
fn a_transcript_that_does_not_load_offers_retry() {
    let fake = Fake::with(|w| w.page_fails = true);
    let mut h = window(&fake);
    open(&mut h, "Port the sidebar");
    assert!(has(&h, "Couldn't load this session's transcript."));
    lock(&fake.0).page_fails = false;
    click(&mut h, "Retry");
    assert!(has(&h, "Answer of c"));
}

#[test]
fn a_busy_main_asks_with_the_three_choices_and_stay_changes_nothing() {
    let fake = Fake::with(|w| w.busy = Some("a turn is running"));
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    assert!(has(&h, "which you drive from Fleet."));
    for text in [
        "\"Fix the flaky login test\" is still working",
        "Opening \"Review the release notes\" here would stop it (a turn is running).",
    ] {
        assert!(has(&h, text), "{text}");
    }
    for label in [AGENT, STOP, STAY] {
        h.get_by_label(label);
    }
    click(&mut h, STAY);
    assert!(!has(&h, "is still working"));
    assert_eq!(loads(&fake), Vec::<String>::new());
    open(&mut h, "Review the release notes");
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!has(&h, "is still working"));
    assert_eq!(loads(&fake), Vec::<String>::new());
}

#[test]
fn stop_and_switch_forces_the_load() {
    let fake = Fake::with(|w| w.busy = Some("a turn is running"));
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    click(&mut h, STOP);
    assert_eq!(loads(&fake), [r#"{"id":"b","force":true}"#]);
    assert!(has(&h, "Answer of b"));
}

#[test]
fn enter_starts_an_agent_on_the_session() {
    let fake = Fake::with(|w| w.busy = Some("a turn is running"));
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    h.key_press(Key::Enter);
    settle(&mut h);
    let (_, body) = fake.calls("/api/fleet/spawn").remove(0);
    assert_eq!(
        body,
        r#"{"cwd":"/work","name":"Review the release notes","sessionId":"b","model":"anthropic/claude-opus-5-5"}"#
    );
    assert_eq!(h.state().nav(), Nav::default().open(AreaId::Fleet));
    assert_eq!(loads(&fake), Vec::<String>::new());
}

#[test]
fn a_refused_agent_is_said_on_the_sheet_which_stays() {
    let fake = Fake::with(|w| {
        w.busy = Some("a turn is running");
        w.spawn = r#"{"ok":true,"data":{"ok":false,"reason":"its session is open in the main composer"}}"#;
    });
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    click(&mut h, AGENT);
    assert!(has(
        &h,
        "The agent could not start: its session is open in the main composer."
    ));
    h.get_by_label(STOP);
}

#[test]
fn a_session_an_agent_holds_goes_to_fleet_or_says_why_not() {
    let fake = Fake::with(|w| {
        w.lanes = r#"[{"id":"l","sessionId":"b","status":"working"},{"id":"m","sessionId":"c","status":"starting"}]"#;
    });
    let mut h = window(&fake);
    open(&mut h, "Port the sidebar");
    assert!(has(&h, "This session is running in an agent"));
    assert!(has(&h, "still starting"));
    assert_eq!(h.state().nav(), Nav::default().open(AreaId::RepoGit));
    open(&mut h, "Review the release notes");
    assert_eq!(h.state().nav(), Nav::default().open(AreaId::Fleet));
    assert_eq!(loads(&fake), Vec::<String>::new());
}

#[test]
fn a_refusal_that_beats_the_check_shows_the_kept_session_and_the_sheet() {
    let fake = Fake::with(|w| {
        w.load = Some(r#"{"ok":false,"busy":"a turn is running","sessionId":"a"}"#);
    });
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    assert!(has(&h, "Answer of a"), "the session Main kept");
    assert!(!has(&h, "Answer of b"));
    h.get_by_label(STOP);
}

#[test]
fn a_held_answer_never_counts_as_a_switch() {
    let fake = Fake::with(|w| {
        w.load = Some(r#"{"ok":false,"heldBy":{"laneId":"l","name":"Docs"}}"#);
    });
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    assert_eq!(h.state().nav(), Nav::default().open(AreaId::Fleet));
    assert_eq!(fake.calls("/api/session?id=").len(), 0);
}

#[test]
fn no_answer_blocks_send_until_reconnect_confirms() {
    let fake = Fake::with(|w| w.load = None);
    let mut h = window(&fake);
    open(&mut h, "Review the release notes");
    h.get_by_role_and_label(Role::Dialog, UNCONFIRMED);
    assert_eq!(fake.calls("/api/session?id=").len(), 0);
    h.get_by_label("Conversation").click();
    settle(&mut h);
    h.key_press(Key::Escape);
    settle(&mut h);
    h.get_by_role_and_label(Role::Dialog, UNCONFIRMED);
    let send = h.get_by_label("Send");
    assert!(
        egui_kittest::kittest::NodeT::accesskit_node(&send).is_disabled(),
        "Send waits for the engine"
    );
    lock(&fake.0).load = Some(r#"{"ok":true}"#);
    click(&mut h, "Reconnect");
    assert!(has(&h, "Answer of b"));
    assert!(!has(&h, UNCONFIRMED));
}

#[test]
fn the_last_click_wins() {
    let fake = Fake::default();
    let mut h = window(&fake);
    lock(&fake.0).hold_busy = true;
    open(&mut h, "Review the release notes");
    open(&mut h, "Port the sidebar");
    let (held, body) = {
        let mut w = lock(&fake.0);
        let body = Fake::busy_body(&w);
        (std::mem::take(&mut w.held), body)
    };
    assert!(held.len() >= 2);
    // The newer answer lands first, then the stale one.
    for Held(reply) in held.into_iter().rev() {
        reply(Ok(body.clone()));
    }
    settle(&mut h);
    assert_eq!(loads(&fake), [r#"{"id":"c","force":false}"#]);
    assert!(has(&h, "Answer of c") && !has(&h, "Answer of b"));
}

#[test]
fn a_failed_turn_check_offers_reconnect_and_loads_nothing() {
    let fake = Fake::default();
    let mut h = window(&fake);
    lock(&fake.0).hold_busy = true;
    open(&mut h, "Review the release notes");
    for Held(reply) in std::mem::take(&mut lock(&fake.0).held) {
        reply(Err(EngineError::Failed("HTTP 500".into())));
    }
    settle(&mut h);
    assert!(has(&h, "Cannot check the active turn"));
    assert_eq!(loads(&fake), Vec::<String>::new());
    lock(&fake.0).hold_busy = false;
    click(&mut h, "Reconnect");
    assert!(has(&h, "Answer of b"));
}

#[test]
fn the_session_main_works_on_is_adopted_not_reloaded() {
    let fake = Fake::with(|w| {
        w.busy = Some("a turn is running");
        w.chat_status = r#"{"ok":true,"data":{"running":true,"sessionId":"a","turnId":"t1"}}"#;
    });
    let mut h = window(&fake);
    open(&mut h, "Fix the flaky login test");
    assert_eq!(loads(&fake), Vec::<String>::new(), "nothing stops the turn");
    assert!(has(&h, "Question of a"));
    assert!(
        !has(&h, "Answer of a"),
        "the turn's stream carries the answer"
    );
}

#[test]
fn new_session_asks_over_a_conversation_then_empties_it() {
    let fake = Fake::default();
    let mut h = window(&fake);
    open(&mut h, "Fix the flaky login test");
    click(&mut h, "New session");
    assert!(has(&h, "Start a new session?"));
    assert_eq!(fake.calls("/api/newSession").len(), 0);
    click(&mut h, "Start new session");
    assert_eq!(fake.calls("/api/newSession")[0].1, r#"{"force":false}"#);
    assert!(has(&h, "Ask the agent anything"));
    assert!(!has(&h, "Answer of a"));
}

#[test]
fn new_session_while_main_works_offers_the_sheet() {
    let fake = Fake::with(|w| w.busy = Some("a turn is running"));
    let mut h = window(&fake);
    click(&mut h, "New session");
    assert!(has(&h, "Opening a new session here would stop it"));
    h.get_by_label("Start it as an agent");
    click(&mut h, "Stop it and start new");
    assert_eq!(fake.calls("/api/newSession")[0].1, r#"{"force":true}"#);
}

#[test]
fn an_imported_session_asks_before_it_opens() {
    let fake = Fake::default();
    let mut h = window(&fake);
    open(&mut h, "From another machine");
    assert!(has(&h, "Open an imported session?"));
    click(&mut h, "Cancel");
    assert_eq!(loads(&fake), Vec::<String>::new());
    open(&mut h, "From another machine");
    click(&mut h, "Open");
    assert_eq!(loads(&fake), [r#"{"id":"i","force":false}"#]);
}

const VARIANTS: [(&str, Vec2, &str); 4] = [
    ("lucid-dark", WIDE, "wide"),
    ("lucid-dark", NARROW, "narrow"),
    ("lucid-light", WIDE, "wide"),
    ("lucid-light", NARROW, "narrow"),
];

/// Writes the four stills of one state, each passing the layout audit.
fn stills(row: &str, fake: impl Fn() -> Fake, arrange: impl Fn(&mut Window)) {
    let mut results = SnapshotResults::new();
    for (theme, size, tag) in VARIANTS {
        let mut h = window_at(&fake(), theme, size);
        arrange(&mut h);
        h.run_steps(60);
        // The dialog floats over the list on purpose (the sheet is not modal), so the rows are
        // audited among themselves, apart from it.
        let mut boxes = collect_boxes(&h);
        if h.state().prompt().is_some() {
            let listed = |name: &str| {
                ["\"Session: ", "\"Archived (", "\"Auto-archive\""]
                    .iter()
                    .any(|n| name.contains(n))
            };
            for b in boxes.iter_mut().filter(|b| listed(&b.name)) {
                b.rect = b.rect.translate(egui::vec2(10_000.0, 0.0));
            }
        }
        let report = audit_boxes(&boxes, MIN_GAP);
        // A row's buttons sit on its card, as `.sess-del` does.
        assert!(
            report.violations.iter().all(|v| {
                v.message.contains("button \"Session: ")
                    && ["Archive", "Delete"]
                        .iter()
                        .any(|b| v.message.contains(&format!("button \"{b} session\"")))
            }),
            "{row} {theme} {tag}: {report:?}"
        );
        let name = format!("WORKSPACE-{row}-after-{theme}-{tag}");
        let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
        h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
        results.extend(h.take_snapshot_results());
    }
}

fn busy() -> Fake {
    Fake::with(|w| w.busy = Some("a turn is running"))
}

#[test]
fn stills_of_the_opened_transcript() {
    let long = || Fake::with(|w| w.total = Some(900));
    stills("569", long, |h| open(h, "Port the sidebar"));
}

#[test]
fn stills_of_the_agent_that_cannot_attach() {
    let starting =
        || Fake::with(|w| w.lanes = r#"[{"id":"m","sessionId":"c","status":"starting"}]"#);
    stills("574", starting, |h| open(h, "Port the sidebar"));
}

#[test]
fn stills_of_the_failed_turn_check() {
    // Every window of this test gets an engine whose turn check stays held.
    let fakes = std::cell::RefCell::new(Vec::new());
    let holding = || {
        let fake = Fake::with(|w| w.hold_busy = true);
        fakes.borrow_mut().push(fake.clone());
        fake
    };
    stills("581", holding, |h| {
        open(h, "Port the sidebar");
        let fake = fakes.borrow().last().cloned().expect("a window");
        let held = std::mem::take(&mut lock(&fake.0).held);
        for Held(reply) in held {
            reply(Err(EngineError::Failed("HTTP 500".into())));
        }
        settle(h);
    });
}

#[test]
fn stills_of_the_switch_sheet() {
    stills("575", busy, |h| open(h, "Review the release notes"));
}

#[test]
fn stills_of_the_refused_agent() {
    let refused = || {
        Fake::with(|w| {
            w.busy = Some("a turn is running");
            w.spawn = r#"{"ok":true,"data":{"ok":false,"reason":"not enough free memory"}}"#;
        })
    };
    stills("577", refused, |h| {
        open(h, "Review the release notes");
        click(h, AGENT);
    });
}

#[test]
fn stills_of_the_unconfirmed_switch() {
    stills(
        "580",
        || Fake::with(|w| w.load = None),
        |h| open(h, "Review the release notes"),
    );
}

#[test]
fn stills_of_new_session() {
    stills("584", Fake::default, |h| click(h, "New session"));
}

#[test]
fn stills_of_the_imported_consent() {
    stills("586", Fake::default, |h| open(h, "From another machine"));
}

const RESUME: &str = "/api/recovery/resume";
const RESTORING: &str = "LUCID is restoring your previous session";

/// An unclean exit left session `c` behind.
fn unclean() -> String {
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/lucid-ui/jobs/recovery/incidents.json"
    ))
    .expect("incidents.json parses");
    serde_json::json!({
        "previous": { "sessionId": "c" },
        "currentSessionId": null,
        "incidents": [golden["kinds"]["unclean-shutdown"]["view"]],
    })
    .to_string()
}

fn answer_held(fake: &Fake, body: &str) {
    let held = std::mem::take(&mut lock(&fake.0).held);
    assert_eq!(held.len(), 1, "one reply is held");
    for Held(reply) in held {
        reply(Ok(body.to_owned()));
    }
}

#[test]
fn security_216_no_session_is_switched_while_the_previous_one_is_restored() {
    let fake = Fake::with(|w| {
        w.recovery = Some(unclean());
        w.hold = &[RESUME];
    });
    let mut h = window(&fake);
    assert_eq!(fake.calls(RESUME).len(), 1, "the restore is out");
    open(&mut h, "Review the release notes");
    assert!(has(&h, RESTORING));
    click(&mut h, "New session");
    assert_eq!(loads(&fake), Vec::<String>::new());
    assert_eq!(fake.calls("/api/newSession").len(), 0);
    answer_held(&fake, r#"{"ok":true,"data":{"ok":true,"sessionId":"c"}}"#);
    settle(&mut h);
    open(&mut h, "Review the release notes");
    assert_eq!(loads(&fake), [r#"{"id":"b","force":false}"#], "free again");
}

#[test]
fn security_216_a_switch_already_out_keeps_its_hold_and_stops_the_restore() {
    let fake = Fake::with(|w| {
        w.recovery = Some(unclean());
        w.hold = &["/api/recovery/state", "/api/session/load"];
    });
    let mut h = window(&fake);
    let state = std::mem::take(&mut lock(&fake.0).held);
    open(&mut h, "Review the release notes");
    for Held(reply) in state {
        reply(Ok(format!(r#"{{"ok":true,"data":{}}}"#, unclean())));
    }
    settle(&mut h);
    assert_eq!(fake.calls("/api/chat/status").len(), 0);
    assert_eq!(fake.calls(RESUME).len(), 0);
    h.state_mut().set_nav(Nav::default());
    settle(&mut h);
    let send = h.get_by_label("Send");
    assert!(
        egui_kittest::kittest::NodeT::accesskit_node(&send).is_disabled(),
        "the switch still holds Send"
    );
}

#[test]
fn security_216_a_prompt_that_never_left_does_not_cancel_the_restore() {
    let fake = Fake::with(|w| {
        w.recovery = Some(unclean());
        w.resume = Some(r#"{"ok":true,"data":{"ok":true,"sessionId":"c"}}"#);
        w.down = true;
    });
    let mut h = window(&fake);
    h.state_mut().set_nav(Nav::default());
    settle(&mut h);
    let shot = std::env::temp_dir().join(format!("lucid-fixsec-{}.png", std::process::id()));
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nabc").expect("temp image");
    h.input_mut().dropped_files.push(Arc::new(Dropped(shot)));
    settle(&mut h);
    until_image_is_on_the_strip(&mut h);
    type_and_enter(&mut h, "hello");
    assert!(has(&h, "The engine is not ready yet"), "the message waits");
    lock(&fake.0).down = false;
    settle(&mut h);
    assert_eq!(fake.calls(RESUME).len(), 1);
    settle(&mut h);
    assert!(has(&h, "Answer of c"), "the restore succeeded");
    assert_eq!(composer(&h), "hello", "the prompt is back in the composer");
    assert!(h.query_by_label("Remove image").is_some(), "and its image");
    assert!(has(&h, "Your message is back in the box"));
}

#[test]
fn a_message_that_waited_for_the_engine_comes_back_ahead_of_a_draft() {
    let fake = Fake::with(|w| {
        w.recovery = Some(unclean());
        w.resume = Some(r#"{"ok":true,"data":{"ok":true,"sessionId":"c"}}"#);
        w.down = true;
    });
    let mut h = window(&fake);
    h.state_mut().set_nav(Nav::default());
    settle(&mut h);
    type_and_enter(&mut h, "hello");
    assert!(has(&h, "The engine is not ready yet"), "the message waits");
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .type_text("and more");
    settle(&mut h);
    lock(&fake.0).down = false;
    settle(&mut h);
    settle(&mut h);
    assert!(has(&h, "Answer of c"), "the restore succeeded");
    assert_eq!(composer(&h), "hello\nand more");
    assert!(has(&h, "Your message is back in the box"));
    assert_eq!(
        h.query_all_by_label_contains("hello").count(),
        0,
        "nothing waits above the box for the next turn of that session"
    );
}

#[test]
fn security_216_a_prompt_typed_during_the_restore_stays_whether_it_succeeds_or_fails() {
    for answer in [
        r#"{"ok":true,"data":{"ok":true,"sessionId":"c"}}"#,
        r#"{"ok":false,"data":null}"#,
    ] {
        let fake = Fake::with(|w| {
            w.recovery = Some(unclean());
            w.hold = &[RESUME];
        });
        let mut h = window(&fake);
        h.state_mut().set_nav(Nav::default());
        settle(&mut h);
        type_and_enter(&mut h, "hello");
        assert_eq!(
            fake.calls("/api/chat")
                .iter()
                .filter(|c| c.0 == "/api/chat")
                .count(),
            0
        );
        answer_held(&fake, answer);
        settle(&mut h);
        assert_eq!(composer(&h), "hello", "{answer}");
    }
}

#[test]
fn security_216_the_folder_stays_while_the_previous_session_is_restored() {
    let fake = Fake::with(|w| {
        w.recovery = Some(unclean());
        w.hold = &[RESUME];
    });
    let mut h = window(&fake);
    h.state_mut().set_nav(Nav::default());
    settle(&mut h);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .focus();
    settle(&mut h);
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .type_text("hello");
    settle(&mut h);
    h.state_mut().set_nav(Nav::default().open(AreaId::Settings));
    settle(&mut h);
    h.get_by_label_contains("Workspace & profile").click();
    settle(&mut h);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Workspace")
        .click();
    settle(&mut h);
    for (field, button) in [("Folder path", "Open"), ("Clone a git repo", "Clone")] {
        let input = |h: &Window| {
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, field)
                .focus();
        };
        input(&h);
        settle(&mut h);
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, field)
            .type_text("/tmp/other");
        settle(&mut h);
        click(&mut h, button);
    }
    assert!(has(&h, RESTORING));
    let posts: Vec<_> = fake
        .calls("/api/workspace")
        .into_iter()
        .filter(|(_, body)| !body.is_empty())
        .collect();
    assert_eq!(posts, [], "no folder change");
    answer_held(&fake, r#"{"ok":true,"data":{"ok":true,"sessionId":"c"}}"#);
    settle(&mut h);
    h.state_mut().set_nav(Nav::default());
    settle(&mut h);
    assert_eq!(composer(&h), "hello");
}

#[test]
fn security_216_no_session_is_deleted_while_the_previous_one_is_restored() {
    let fake = Fake::with(|w| {
        w.recovery = Some(unclean());
        w.hold = &[RESUME];
    });
    let mut h = window(&fake);
    h.get_by_label("Session: Review the release notes").hover();
    settle(&mut h);
    click(&mut h, "Delete session");
    assert!(has(&h, RESTORING));
    assert!(!has(&h, "Delete session?"));
}

#[test]
fn a_transcript_page_that_is_never_answered_frees_send_and_offers_retry() {
    let fake = Fake::with(|w| w.hold = &["/api/session?id=c&limit=400"]);
    let mut h = window(&fake);
    open(&mut h, "Port the sidebar");
    assert!(has(&h, "Loading session"));
    h.run_steps(200);
    assert!(has(&h, "Couldn't load this session's transcript."));
    h.get_by_label("Retry");
    // The fake opens no stream, so the send ends at once: its notice shows it left the composer.
    type_and_enter(&mut h, "hello");
    assert!(has(&h, "the engine is not running"), "Send is free");
}
