// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The agent secret request dialog driven through a fake engine that answers with the
//! `/api/secret/*` reply shapes of `desktop/secret_routes.ts`: pending list, submit, submit-file,
//! cancel, the text-file fallback and the manager answer; snapshots and a box audit.

mod lockdown_off;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui::{Key, Vec2};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::vault::intake::RequestDialog;
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineReply, Requests};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{Palette, apply, palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const REQ_1: &str = r#"{"id":"req-1","requester":"Main agent","name":"OpenAI API key","kind":"apikey","purpose":"To call the OpenAI API for the fake-shop embeddings job.","envName":"OPENAI_API_KEY","workspace":"fake-shop","ref":"ws:a1b2:OPENAI_API_KEY","replaces":false,"replacesLabel":null,"createdAt":1797000000000,"expiresAt":1797000600000}"#;
const REQ_2: &str = r#"{"id":"req-2","requester":"Main agent","name":"Deploy key","kind":"pem","purpose":"To push to the fake mirror.","envName":null,"workspace":null,"ref":"key:deploy","replaces":true,"replacesLabel":"Deploy key (ends in 9f3c)","createdAt":1797000000000,"expiresAt":1797000600000}"#;
const STORED: &str = r#"{"ok":true,"data":{"stored":true,"ref":"ws:a1b2:OPENAI_API_KEY","kind":"apikey","label":"OpenAI API key","envName":"OPENAI_API_KEY","last4":"WXYZ"}}"#;
const NO_ENTERPRISE: &str =
    r#"{"ok":true,"data":{"enterprise":false,"note":"not installed","preference":null}}"#;
/// Typed into the field; must never show up in Debug output.
const VALUE: &str = "sk-fake-0000-value-WXYZ";

/// The expected text with this platform's shortcut names.
fn keys(text: &str) -> String {
    if cfg!(target_os = "macos") {
        text.replace("Ctrl+", "Cmd+")
    } else {
        text.to_owned()
    }
}

/// The expected text with this platform's editor name.
fn editor(text: &str) -> String {
    if cfg!(target_os = "macos") {
        text.replace("your text editor", "TextEdit")
    } else if cfg!(windows) {
        text.replace("your text editor", "Notepad")
    } else {
        text.to_owned()
    }
}

fn pending(reqs: &[&str]) -> String {
    format!(
        r#"{{"ok":true,"data":{{"requests":[{}]}}}}"#,
        reqs.join(",")
    )
}

/// Records calls and answers each path from a queue; a call with no queued reply waits until
/// [`FakeEngine::reply`] delivers one.
#[derive(Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<HashMap<String, VecDeque<String>>>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl FakeEngine {
    fn reply(&self, path: &str, body: &str) {
        let held = {
            let mut h = self.held.lock().expect("lock");
            h.iter().position(|(p, _)| p == path).map(|i| h.remove(i).1)
        };
        match held {
            Some(r) => r(Ok(body.into())),
            None => self
                .replies
                .lock()
                .expect("lock")
                .entry(path.into())
                .or_default()
                .push_back(body.into()),
        }
    }

    fn calls(&self) -> Vec<EngineCall> {
        self.calls.lock().expect("lock").clone()
    }

    fn count(&self, path: &str) -> usize {
        self.calls().iter().filter(|c| c.path == path).count()
    }

    fn body(&self, path: &str) -> Value {
        let c = self
            .calls()
            .into_iter()
            .rev()
            .find(|c| c.path == path)
            .expect("call");
        serde_json::from_str(c.body.as_deref().expect("body")).expect("json")
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        let queued = self
            .replies
            .lock()
            .expect("lock")
            .get_mut(&call.path)
            .and_then(VecDeque::pop_front);
        let path = call.path.clone();
        self.calls.lock().expect("lock").push(call);
        match queued {
            Some(b) => reply(Ok(b)),
            None => self.held.lock().expect("lock").push((path, reply)),
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct World {
    dialog: RequestDialog,
    req: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    toasts: Vec<ToastOpts>,
}

fn harness(theme: &str, size: Vec2, engine: &FakeEngine) -> Harness<'static, World> {
    let world = World {
        dialog: RequestDialog::new(),
        req: Requests::default(),
        engine: engine.clone(),
        palette: palette(theme).expect("theme"),
        toasts: Vec::new(),
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, w: &mut World| {
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            apply(ui.ctx(), w.palette);
            let actx = AreaCtx::new(w.palette, &w.req, &w.engine);
            w.dialog.ui(ui, &actx);
            w.toasts.extend(w.req.take_toasts());
        },
        world,
    );
    h.run();
    h
}

/// A harness with `reqs` pending and the first one open.
fn opened(theme: &str, size: Vec2, reqs: &[&str]) -> (Harness<'static, World>, FakeEngine) {
    let engine = FakeEngine::default();
    engine.reply("/api/secret/pending", &pending(reqs));
    engine.reply("/api/secret/manager", NO_ENTERPRISE);
    let h = harness(theme, size, &engine);
    (h, engine)
}

/// Moves the clock past one poll and answers that poll with `reqs`.
fn poll(h: &mut Harness<'_, World>, engine: &FakeEngine, at: f64, reqs: &[&str]) {
    engine.reply("/api/secret/pending", &pending(reqs));
    jump(h, at);
    h.run();
}

/// Sets the clock to `at` for one frame; later frames run on from there.
fn jump(h: &mut Harness<'_, World>, at: f64) {
    h.input_mut().time = Some(at);
    h.step();
    h.input_mut().time = None;
}

/// Types into the field named `label` (a text input, else any node: a masked field).
fn type_into(h: &mut Harness<'_, World>, label: &str, text: &str) {
    field(h, label).focus();
    h.run();
    field(h, label).type_text(text);
    h.run();
}

fn field<'h>(h: &'h Harness<'_, World>, label: &'h str) -> egui_kittest::Node<'h> {
    h.query_by_role_and_label(Role::TextInput, label)
        .unwrap_or_else(|| h.get_by_label(label))
}

fn click(h: &mut Harness<'_, World>, label: &str) {
    h.get_by_role_and_label(Role::Button, label)
        .click_accesskit();
    h.run();
}

fn last_toast(h: &Harness<'_, World>) -> ToastOpts {
    h.state().toasts.last().cloned().expect("a toast")
}

fn evidence(name: &str, h: &mut Harness<'_, World>) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

#[test]
fn opens_pending_request_on_first_frame() {
    let (h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    assert_eq!(engine.count("/api/secret/pending"), 1);
    h.get_by_label("A secret is needed");
    h.get_by_label("Main agent asks for OpenAI API key. In its words:");
    h.get_by_label("To call the OpenAI API for the fake-shop embeddings job.");
    h.get_by_label("Saved to LUCID's encrypted vault for the fake-shop workspace only. Programs the agent runs can use it as $OPENAI_API_KEY; LUCID hides the value from the agent.");
    h.get_by_label("Secret value");
    h.get_by_label("Show or hide what you pasted");
    h.get_by_label(&keys(
        "Copy the key (Ctrl+C), click the box, then paste it (Ctrl+V).",
    ));
    assert!(h.query_by_label_contains("Replace my saved").is_none());
}

#[test]
fn nothing_pending_draws_nothing() {
    let (h, _) = opened("lucid-dark", WIDE, &[]);
    assert!(h.query_by_label("A secret is needed").is_none());
}

#[test]
fn save_stores_clears_and_asks_about_managers() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    type_into(&mut h, "Secret value", VALUE);
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    let b = engine.body("/api/secret/submit");
    assert_eq!(b["id"], "req-1");
    assert_eq!(b["value"], VALUE);
    assert_eq!(b["confirmReplace"], false);
    h.get_by_label("OpenAI API key is in the vault as OPENAI_API_KEY (ends in WXYZ).");
    h.get_by_label("Do you keep another secrets manager or vault?");
    h.get_by_label("Copying secrets to another manager is an Enterprise feature. Your answer is still remembered.");
    assert!(!format!("{:?}", h.state().dialog).contains(VALUE));
    // The request is over: a poll that no longer lists it does not close the manager step.
    poll(&mut h, &engine, 3.5, &[]);
    h.get_by_label("Do you keep another secrets manager or vault?");
    assert_eq!(h.state().toasts.len(), 0, "no toast");
    click(&mut h, "Skip");
    assert!(h.query_by_label("A secret is needed").is_none());
}

#[test]
fn enter_saves_single_line() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    type_into(&mut h, "Secret value", VALUE);
    engine.reply("/api/secret/submit", STORED);
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(engine.count("/api/secret/submit"), 1);
    h.get_by_label("Do you keep another secrets manager or vault?");
}

#[test]
fn escape_and_cancel_end_the_request() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(engine.body("/api/secret/cancel")["id"], "req-1");
    assert!(h.query_by_label("A secret is needed").is_none());
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    click(&mut h, "Cancel");
    assert_eq!(engine.count("/api/secret/cancel"), 1);
    assert!(h.query_by_label("A secret is needed").is_none());
}

#[test]
fn queue_shows_one_at_a_time_and_skips_answered() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1, REQ_2]);
    h.get_by_label("Main agent asks for OpenAI API key. In its words:");
    assert!(h.query_by_label_contains("Deploy key").is_none());
    // Closing re-checks the pending list before the next one opens.
    click(&mut h, "Cancel");
    engine.reply("/api/secret/manager", NO_ENTERPRISE);
    engine.reply("/api/secret/pending", &pending(&[REQ_1, REQ_2]));
    h.run();
    h.get_by_label("Main agent asks for Deploy key. In its words:");
}

#[test]
fn replace_needs_the_second_confirmation() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_2]);
    h.get_by_label(&keys("Copy the key (Ctrl+C), click the box, then paste it (Ctrl+V). A key file (.pem, .json) can be picked instead."));
    click(&mut h, "Save to vault");
    assert_eq!(engine.count("/api/secret/submit"), 0);
    h.get_by_label("This replaces your saved Deploy key (ends in 9f3c). Tick \"Replace my saved Deploy key (ends in 9f3c)\" first, or cancel.");
    h.get_by_label("Replace my saved Deploy key (ends in 9f3c)")
        .click();
    h.run();
    assert!(
        h.query_by_label_contains("This replaces your saved")
            .is_none()
    );
    type_into(&mut h, "Secret value", "-----BEGIN FAKE KEY-----");
    click(&mut h, "Save to vault");
    assert_eq!(engine.body("/api/secret/submit")["confirmReplace"], true);
}

#[test]
fn refused_saves_explain_and_offer_the_text_file() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply(
        "/api/secret/submit",
        r#"{"ok":false,"error":"nothing was captured","code":"empty"}"#,
    );
    click(&mut h, "Save to vault");
    h.get_by_label("Nothing was captured. Paste it again, or use a text file instead.");
    assert!(
        h.get_by_role_and_label(Role::Button, "Use a text file instead")
            .is_focused()
    );
    engine.reply(
        "/api/secret/submit",
        r#"{"ok":false,"error":"the secret was not stored: the vault is locked","code":"refused"}"#,
    );
    type_into(&mut h, "Secret value", VALUE);
    assert!(
        h.query_by_label_contains("Nothing was captured").is_none(),
        "typing clears the error"
    );
    click(&mut h, "Save to vault");
    h.get_by_label("the secret was not stored: the vault is locked. You can try again, or use a text file instead.");
}

#[test]
fn not_found_and_poll_close_with_toast() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply("/api/secret/submit", r#"{"ok":false,"error":"this request is no longer waiting (it was answered, canceled or timed out)","code":"not-found"}"#);
    click(&mut h, "Save to vault");
    assert!(h.query_by_label("A secret is needed").is_none());
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.tone),
        ("Secret request ended", ToastTone::Info)
    );
    assert!(t.desc.starts_with("this request is no longer waiting"));

    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    jump(&mut h, 2.0);
    assert_eq!(engine.count("/api/secret/pending"), 1, "no poll before 3 s");
    poll(&mut h, &engine, 3.1, &[]);
    assert!(h.query_by_label("A secret is needed").is_none());
    let t = last_toast(&h);
    assert_eq!(
        t.desc,
        "The agent's request timed out or was stopped, so nothing was stored."
    );
}

#[test]
fn key_file_path_is_read_by_the_engine() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    click(&mut h, "Choose a key file");
    type_into(&mut h, "Key file path", "/home/fake/keys/fake.pem");
    engine.reply("/api/secret/submit-file", STORED);
    click(&mut h, "Read key file");
    let b = engine.body("/api/secret/submit-file");
    assert_eq!(
        (b["id"].as_str(), b["path"].as_str()),
        (Some("req-1"), Some("/home/fake/keys/fake.pem"))
    );
    h.get_by_label("OpenAI API key is in the vault as OPENAI_API_KEY (ends in WXYZ). LUCID read the file directly; it was not changed.");
}

#[test]
fn text_file_fallback_waits_then_stores() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply("/api/secret/fallback", r#"{"ok":false,"error":"no text editor could be opened on this computer","code":"fallback"}"#);
    click(&mut h, "Use a text file instead");
    h.get_by_label("The text file was refused: no text editor could be opened on this computer.");
    engine.reply(
        "/api/secret/fallback",
        r#"{"ok":true,"data":{"path":"/run/user/1000/lucid-secret-fake/paste-OpenAI-here.txt"}}"#,
    );
    click(&mut h, "Use a text file instead");
    h.get_by_label(&keys(&editor("your text editor opened an empty private file. Paste the key into it, save it (Ctrl+S), then close the tab without keeping it (choose \"Don't save\" if asked). LUCID reads the file, overwrites it with zeros and deletes it.")));
    h.get_by_label("/run/user/1000/lucid-secret-fake/paste-OpenAI-here.txt");
    assert_eq!(engine.body("/api/secret/fallback/wait")["id"], "req-1");
    engine.reply("/api/secret/fallback/wait", STORED);
    h.run();
    h.get_by_label(&editor("OpenAI API key is in the vault as OPENAI_API_KEY (ends in WXYZ). LUCID read the text file, overwrote it with zeros and deleted it. Close the your text editor tab without keeping it."));
}

/// SETTINGS-141, -143, -146, -148: the states of the enter and wait steps.
#[test]
fn evidence_enter_and_wait_states() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply(
        "/api/secret/submit",
        r#"{"ok":false,"error":"nothing was captured","code":"empty"}"#,
    );
    click(&mut h, "Save to vault");
    evidence("SETTINGS-148-request-error-dark-wide-after", &mut h);
    engine.reply("/api/secret/fallback", r#"{"ok":false,"error":"no text editor could be opened on this computer","code":"fallback"}"#);
    click(&mut h, "Use a text file instead");
    evidence("SETTINGS-146-request-refused-dark-wide-after", &mut h);
    engine.reply(
        "/api/secret/fallback",
        r#"{"ok":true,"data":{"path":"/run/user/1000/lucid-secret-fake/paste-OpenAI-here.txt"}}"#,
    );
    click(&mut h, "Use a text file instead");
    let name = "SETTINGS-143-request-wait-dark-wide-after";
    if cfg!(windows) {
        // This step names the editor, here Notepad, and the picture is the one of Linux. The words are compared in
        // `text_file_fallback_waits_then_stores`; the spacing is checked here.
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{name}: {report:?}");
    } else {
        evidence(name, &mut h);
    }
}

#[test]
fn manager_answer_with_azure_fields() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    assert!(h.query_by_role_and_label(Role::TextInput, "Name").is_none());
    h.get_by_label("Secrets manager").click();
    h.run();
    h.get_by_label("Azure Key Vault").click();
    h.run();
    h.get_by_label("Cloud");
    h.get_by_label("Sign-in");
    type_into(&mut h, "Name", "Production vault");
    type_into(&mut h, "Key Vault name", "fake-kv");
    engine.reply("/api/secret/manager", r#"{"ok":true,"data":{"saved":false,"recorded":true,"enterprise":false,"detail":"Copying secrets to Azure Key Vault is an Enterprise feature and the LUCID Enterprise add-on is not installed."}}"#);
    click(&mut h, "Save answer");
    let b = engine.body("/api/secret/manager");
    assert_eq!(b["answer"], "azure-kv");
    assert_eq!(b["name"], "Production vault");
    assert_eq!(
        b["config"],
        serde_json::json!({"vaultName":"fake-kv","cloud":"public","auth":"azure-cli"})
    );
    h.get_by_label("Copying secrets to Azure Key Vault is an Enterprise feature and the LUCID Enterprise add-on is not installed.");
    evidence("SETTINGS-154-request-outcome-dark-wide-after", &mut h);
    click(&mut h, "Close");
    assert!(h.query_by_label("A secret is needed").is_none());
}

#[test]
fn unreadable_manager_answer_says_so() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    engine.reply("/api/secret/manager", r#"{"ok":false,"error":"x"}"#);
    click(&mut h, "Save answer");
    assert_eq!(
        engine.body("/api/secret/manager"),
        serde_json::json!({"answer":"none","config":{}})
    );
    h.get_by_label("Your answer could not be saved; the secret itself is stored.");
}

#[test]
fn a_request_that_ended_meanwhile_never_opens() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1, REQ_2]);
    click(&mut h, "Cancel");
    h.run();
    assert!(
        h.query_by_label("A secret is needed").is_none(),
        "waits for a fresh list"
    );
    engine.reply("/api/secret/pending", &pending(&[]));
    h.run();
    assert!(h.query_by_label("A secret is needed").is_none());
}

#[test]
fn next_request_starts_empty_and_undo_cannot_bring_back_a_value() {
    let req_3 = REQ_1.replace("req-1", "req-3");
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    type_into(&mut h, "Secret value", VALUE);
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    click(&mut h, "Skip");
    engine.reply("/api/secret/manager", NO_ENTERPRISE);
    // Twice: a poll sent before the close may still be waiting, and its answer is dropped.
    engine.reply("/api/secret/pending", &pending(&[&req_3]));
    engine.reply("/api/secret/pending", &pending(&[&req_3]));
    h.run();
    h.get_by_label("A secret is needed");
    assert_eq!(
        engine.count("/api/secret/manager"),
        2,
        "the next request opened"
    );
    click(&mut h, "Show or hide what you pasted");
    h.get_by_label("Secret value").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.query_all_by_value(VALUE).count(), 0, "nothing restored");
}

#[test]
fn escape_closes_an_open_select_not_the_dialog() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    h.get_by_label("Secrets manager").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Do you keep another secrets manager or vault?");
}

#[test]
fn eye_toggles_masking() {
    let (mut h, _) = opened("lucid-dark", WIDE, &[REQ_1]);
    type_into(&mut h, "Secret value", VALUE);
    assert_eq!(h.query_all_by_value(VALUE).count(), 0, "masked");
    click(&mut h, "Show or hide what you pasted");
    assert!(h.query_all_by_value(VALUE).count() > 0, "shown");
}

fn enter_evidence(theme: &str, size: Vec2, name: &str) {
    let (mut h, _) = opened(theme, size, &[REQ_1]);
    evidence(name, &mut h);
}

#[test]
fn snapshot_dark_wide() {
    enter_evidence(
        "lucid-dark",
        WIDE,
        "SETTINGS-132-request-dialog-dark-wide-after",
    );
}

#[test]
fn snapshot_dark_narrow() {
    enter_evidence(
        "lucid-dark",
        NARROW,
        "SETTINGS-132-request-dialog-dark-narrow-after",
    );
}

#[test]
fn snapshot_light_wide() {
    enter_evidence(
        "lucid-light",
        WIDE,
        "SETTINGS-132-request-dialog-light-wide-after",
    );
}

#[test]
fn snapshot_light_narrow() {
    enter_evidence(
        "lucid-light",
        NARROW,
        "SETTINGS-132-request-dialog-light-narrow-after",
    );
}

#[test]
fn snapshot_replace_step() {
    let (mut h, _) = opened("lucid-dark", WIDE, &[REQ_2]);
    evidence("SETTINGS-140-request-replace-dark-wide-after", &mut h);
}

#[test]
fn snapshot_manager_step() {
    let (mut h, engine) = opened("lucid-light", WIDE, &[REQ_1]);
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    h.get_by_label("Secrets manager").click();
    h.run();
    h.get_by_label("Azure Key Vault").click();
    h.run();
    evidence("SETTINGS-152-request-manager-light-wide-after", &mut h);
}

#[test]
fn a_key_press_on_the_opening_frame_does_not_answer_the_request() {
    let engine = FakeEngine::default();
    engine.reply("/api/secret/manager", NO_ENTERPRISE);
    let mut h = harness("lucid-dark", WIDE, &engine);
    engine.reply("/api/secret/pending", &pending(&[REQ_1]));
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(engine.count("/api/secret/cancel"), 0);
    h.get_by_label("A secret is needed");
}

#[test]
fn a_poll_from_before_a_close_opens_nothing() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_1]);
    jump(&mut h, 3.5);
    click(&mut h, "Cancel");
    engine.reply("/api/secret/pending", &pending(&[REQ_2]));
    h.run();
    assert!(h.query_by_label("A secret is needed").is_none());
}

#[test]
fn a_long_key_leaves_the_buttons_on_screen() {
    let (mut h, _) = opened("lucid-dark", NARROW, &[REQ_2]);
    type_into(&mut h, "Secret value", &"MIIfake\n".repeat(500));
    let save = h
        .get_by_role_and_label(Role::Button, "Save to vault")
        .rect();
    assert!(save.bottom() <= NARROW.y, "{save:?}");
}

#[test]
fn undo_cannot_bring_back_a_sent_value() {
    let (mut h, engine) = opened("lucid-dark", WIDE, &[REQ_2]);
    h.get_by_label("Replace my saved Deploy key (ends in 9f3c)")
        .click();
    h.run();
    type_into(&mut h, "Secret value", VALUE);
    // Long enough for the field to record an undo point.
    jump(&mut h, 20.0);
    jump(&mut h, 22.0);
    engine.reply(
        "/api/secret/submit",
        r#"{"ok":false,"error":"the vault is locked","code":"refused"}"#,
    );
    click(&mut h, "Save to vault");
    field(&h, "Secret value").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
    h.run();
    engine.reply("/api/secret/submit", STORED);
    click(&mut h, "Save to vault");
    assert_eq!(engine.body("/api/secret/submit")["value"], "");
}

#[test]
fn a_last4_that_splits_an_emoji_draws_no_missing_glyph() {
    let req = REQ_2.replace("ends in 9f3c", r"ends in \ude00f3c");
    let (mut h, engine) = opened("lucid-dark", WIDE, &[&req]);
    h.get_by_label("Replace my saved Deploy key (ends in f3c)")
        .click();
    h.run();
    type_into(&mut h, "Secret value", VALUE);
    engine.reply("/api/secret/submit", &STORED.replace("WXYZ", r"\ude00xyz"));
    click(&mut h, "Save to vault");
    h.get_by_label("OpenAI API key is in the vault as OPENAI_API_KEY (ends in xyz).");
}

/// The whole window on `area`'s rail entry, with one request waiting.
fn shell(
    theme: &str,
    size: Vec2,
    engine: &FakeEngine,
    open: Option<&str>,
) -> Harness<'static, Shell> {
    engine.reply("/api/secret/pending", &pending(&[REQ_1]));
    engine.reply("/api/secret/manager", NO_ENTERPRISE);
    let mut shell = Shell::new(Box::new(engine.clone()));
    shell.set_theme(theme);
    if let Some(label) = open {
        // The request arrives while another surface is already up.
        let first = engine
            .replies
            .lock()
            .expect("lock")
            .remove("/api/secret/pending");
        let mut h = Harness::builder()
            .with_size(size)
            .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
        h.step();
        h.get_by_label(label).click();
        h.run_steps(3);
        for body in first.into_iter().flatten() {
            engine.reply("/api/secret/pending", &body);
        }
        h.run_steps(3);
        return h;
    }
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(3);
    h
}

/// SETTINGS-132: the dialog opens whatever area is active, over Settings too, and its own
/// buttons take the click.
#[test]
fn the_request_opens_over_the_conversation_and_over_settings() {
    for open in [None, Some("Settings")] {
        let engine = FakeEngine::default();
        let mut h = shell("lucid-dark", WIDE, &engine, open);
        assert!(
            h.query_by_label(lucid_ui::areas::vault::intake_view::TITLE)
                .is_some(),
            "dialog over {open:?}: {:?}",
            engine.calls()
        );
        h.get_by_role_and_label(Role::Button, "Cancel").click();
        h.run_steps(3);
        assert_eq!(engine.count("/api/secret/cancel"), 1, "{open:?}");
    }
}

#[test]
fn evidence_request_over_the_conversation() {
    let mut all = egui_kittest::SnapshotResults::default();
    for (theme, tn) in [("lucid-dark", "dark"), ("lucid-light", "light")] {
        for (size, wn) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let engine = FakeEngine::default();
            let mut h = shell(theme, size, &engine, None);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{report:?}");
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(
                format!("SETTINGS-132-request-over-chat-after-lucid-{tn}-{wn}"),
                &SnapshotOptions::new().output_path(out),
            );
            all.extend(h.take_snapshot_results());
        }
    }
}
