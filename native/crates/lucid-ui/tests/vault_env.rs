// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Import from .env" card driven through a fake engine that answers with the
//! `/api/vault/env/*` reply shapes of `desktop/vault_env_routes.ts` and `vault_env_import.ts`:
//! scan, empty states, notes, import with confirmations, the temporary write, the one-time offer;
//! snapshots and a box audit per theme and size.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::vault::env_card::EnvCard;
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineError, EngineReply, Requests};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{Palette, apply, palette};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::Value;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);
const SCAN_PATH: &str = "/api/vault/env/scan";
const IMPORT_PATH: &str = "/api/vault/env/import";

/// A scan of a git repository's `.env` (`vault_env_import.ts` `EnvScan`).
const SCAN: &str = r#"{"ok":true,"data":{"workspace":"/home/dev/projects/fake-shop","file":".env","exists":true,"isGit":true,"ignored":false,"committed":false,"tracked":false,
"problems":[{"line":9,"reason":"no = sign"}],
"rows":[
{"name":"FAKE_STRIPE_KEY","line":1,"slot":"workspace","ref":"ws:0123456789abcdef:FAKE_STRIPE_KEY","envName":"FAKE_STRIPE_KEY","kind":"apikey","last4":"0005","status":"new"},
{"name":"GITHUB_TOKEN","line":2,"slot":"git-host","ref":"git_pat_github.com","envName":"LUCID_GIT_PAT_GITHUB_COM","kind":"pat","host":"github.com","last4":"001A","status":"same"},
{"name":"GH_TOKEN","line":3,"slot":"git-host","ref":"git_pat_github.com","envName":"LUCID_GIT_PAT_GITHUB_COM","kind":"pat","host":"github.com","last4":"001B","status":"new","blocked":"same slot as GITHUB_TOKEN"},
{"name":"OPENAI_API_KEY","line":4,"slot":"provider-key","ref":"key:openai","envName":"OPENAI_API_KEY","kind":"apikey","last4":"FAKE","status":"replaces"},
{"name":"FAKE_A_VERY_LONG_VARIABLE_NAME_THAT_KEEPS_GOING_AND_GOING_FOR_THE_TRUNCATION_CHECK_IN_NARROW_WINDOWS","line":5,"slot":"workspace","ref":"ws:0123456789abcdef:X","envName":"X","kind":"other","status":"replaces"}
]}}"#;
/// The long row's name (a workspace row that replaces: ticked).
const LONG: &str = "FAKE_A_VERY_LONG_VARIABLE_NAME_THAT_KEEPS_GOING_AND_GOING_FOR_THE_TRUNCATION_CHECK_IN_NARROW_WINDOWS";
const SCAN_COMMITTED: &str = r#"{"ok":true,"data":{"workspace":"/w","file":".env","exists":true,"isGit":true,"ignored":true,"committed":true,"tracked":true,"problems":[],
"rows":[{"name":"OPENAI_API_KEY","line":1,"slot":"workspace","ref":"ws:abc:OPENAI_API_KEY","envName":"OPENAI_API_KEY","kind":"apikey","status":"new","fromRepo":true}]}}"#;
const IMPORTED: &str = r#"{"ok":true,"data":{"imported":[{"name":"FAKE_STRIPE_KEY","ref":"ws:0123456789abcdef:FAKE_STRIPE_KEY","slot":"workspace","envName":"FAKE_STRIPE_KEY"},{"name":"OPENAI_API_KEY","ref":"key:openai","slot":"provider-key","envName":"OPENAI_API_KEY"}],"skipped":[],"blanked":true,"gitignored":false,"committed":true}}"#;

type Reply = Result<String, EngineError>;

/// Records calls and answers each path from a queue; `hold` keeps a path's replies pending.
#[derive(Default, Clone)]
struct FakeEngine {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<HashMap<String, VecDeque<Reply>>>>,
    held: Arc<Mutex<Vec<EngineReply>>>,
    hold: Arc<Mutex<Option<String>>>,
}

impl FakeEngine {
    fn reply(&self, path: &str, body: &str) {
        self.replies
            .lock()
            .expect("lock")
            .entry(path.into())
            .or_default()
            .push_back(Ok(body.into()));
    }

    fn calls(&self) -> Vec<EngineCall> {
        self.calls.lock().expect("lock").clone()
    }

    fn paths(&self) -> Vec<String> {
        self.calls().into_iter().map(|c| c.path).collect()
    }

    fn last_body(&self) -> Value {
        let b = self
            .calls()
            .last()
            .and_then(|c| c.body.clone())
            .expect("body");
        serde_json::from_str(&b).expect("json body")
    }
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeEngine")
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let hold = self.hold.lock().expect("lock").as_deref() == Some(call.path.as_str());
        let r = self
            .replies
            .lock()
            .expect("lock")
            .get_mut(&call.path)
            .and_then(VecDeque::pop_front)
            .unwrap_or(Err(EngineError::NotStarted));
        self.calls.lock().expect("lock").push(call);
        if hold {
            self.held.lock().expect("lock").push(reply);
        } else {
            reply(r);
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct World {
    card: EnvCard,
    req: Requests,
    engine: FakeEngine,
    palette: &'static Palette,
    toasts: Vec<ToastOpts>,
    offer: Option<String>,
}

fn harness(theme: &str, size: Vec2, engine: &FakeEngine) -> Harness<'static, World> {
    let world = World {
        card: EnvCard::new(),
        req: Requests::default(),
        engine: engine.clone(),
        palette: palette(theme).expect("theme"),
        toasts: Vec::new(),
        offer: None,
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
            if let Some(ws) = w.offer.take() {
                w.card.offer(ui.ctx(), &actx, &ws);
            }
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| w.card.ui(ui, &actx));
            w.toasts.extend(w.req.take_toasts());
        },
        world,
    );
    h.run();
    h
}

/// The card open with a scan shown.
fn scanned(theme: &str, size: Vec2, scan: &str) -> (Harness<'static, World>, FakeEngine) {
    let engine = FakeEngine::default();
    engine.reply(SCAN_PATH, scan);
    let mut h = harness(theme, size, &engine);
    h.get_by_label("Import from .env").click();
    h.run();
    click(&mut h, "Scan .env");
    (h, engine)
}

fn click(h: &mut Harness<'_, World>, label: &str) {
    h.get_by_label(label).click();
    h.run();
    h.run();
}

fn toasts(h: &Harness<'_, World>) -> Vec<(String, String, ToastTone)> {
    h.state()
        .toasts
        .iter()
        .map(|t| (t.title.clone(), t.desc.clone(), t.tone))
        .collect()
}

fn evidence(name: &str, h: &mut Harness<'_, World>) {
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

fn is_checked(h: &Harness<'_, World>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn collapsed_then_scan_shows_rows() {
    let engine = FakeEngine::default();
    engine.reply(SCAN_PATH, SCAN);
    let mut h = harness("lucid-dark", WIDE, &engine);
    assert!(
        h.query_by_label("Scan .env").is_none(),
        "collapsed by default"
    );
    assert!(engine.paths().is_empty(), "nothing scanned until asked");
    click(&mut h, "Import from .env");
    h.get_by_label_contains("Only names and the last 4 characters are ever shown.");
    click(&mut h, "Scan .env");
    assert_eq!(engine.paths(), [SCAN_PATH]);
    assert_eq!(engine.last_body(), serde_json::json!({}));
    h.get_by_label("1 line could not be read (line 9); fix them in the file to import them.");
    for b in [
        "git token \u{b7} github.com",
        "provider key",
        "\u{2022}\u{2022}\u{2022}\u{2022}001A",
        "already stored",
        "same slot as GITHUB_TOKEN",
        "replaces stored",
    ] {
        h.get_all_by_label(b)
            .next()
            .unwrap_or_else(|| panic!("{b}"));
    }
    assert!(is_checked(&h, "FAKE_STRIPE_KEY"), "new: ticked");
    assert!(!is_checked(&h, "GITHUB_TOKEN"), "same: not ticked");
    assert!(
        !is_checked(&h, "OPENAI_API_KEY"),
        "replaces a global key: not ticked"
    );
    assert!(
        h.get_by_label("GH_TOKEN").accesskit_node().is_disabled(),
        "blocked"
    );
    h.get_by_label("Replace my saved OPENAI_API_KEY key");
    h.get_by_label("Add .env to .gitignore");
    assert!(!is_checked(&h, "Add .env to .gitignore"), "opt-in");
    assert!(!is_checked(
        &h,
        "Afterwards, blank the imported values in .env (keeps NAME= placeholders)"
    ));
    assert!(
        h.query_by_label("Write now").is_none(),
        "temporary write collapsed"
    );
}

#[test]
fn scan_error_and_empty_states() {
    let (h, _) = scanned(
        "lucid-dark",
        WIDE,
        r#"{"ok":false,"error":".env is not a regular file (a link, folder or device); it was not read"}"#,
    );
    h.get_by_label("Could not read the .env file: .env is not a regular file (a link, folder or device); it was not read");
    let (h, _) = scanned(
        "lucid-dark",
        WIDE,
        r#"{"ok":true,"data":{"workspace":"/w","file":".env","exists":false,"rows":[],"problems":[],"isGit":false,"ignored":false,"committed":null,"tracked":false}}"#,
    );
    h.get_by_label("No .env file in this workspace.");
    let (h, _) = scanned(
        "lucid-dark",
        WIDE,
        r#"{"ok":true,"data":{"workspace":"/w","file":".env","exists":true,"rows":[],"problems":[{"line":2,"reason":"x"},{"line":5,"reason":"y"}],"isGit":false,"ignored":false,"committed":null,"tracked":false}}"#,
    );
    h.get_by_label("2 lines could not be read (line 2, 5); fix them in the file to import them.");
    h.get_by_label(".env has no NAME=value entries.");
    let (h, _) = scanned("lucid-dark", WIDE, r#"{"ok":true,"data":{"rows":5}}"#);
    h.get_by_label(
        "Could not read the .env file: the engine answered with something this build cannot read",
    );
}

#[test]
fn tracked_committed_ignored_notes() {
    let (h, _) = scanned("lucid-dark", WIDE, SCAN_COMMITTED);
    h.get_by_label("rotate");
    h.get_by_label_contains(".env is in this repository's git history.");
    h.get_by_label_contains("Git tracks .env, so it came with the repository");
    h.get_by_label("this workspace (from the repository)");
    h.get_by_label(".env is already git-ignored.");
    assert!(h.query_by_label("Add .env to .gitignore").is_none());
    assert!(
        !is_checked(&h, "OPENAI_API_KEY"),
        "repository names never ticked"
    );
}

#[test]
fn import_sends_ticked_and_confirmed_then_rescans() {
    let (mut h, engine) = scanned("lucid-dark", WIDE, SCAN);
    engine.reply(IMPORT_PATH, IMPORTED);
    engine.reply(SCAN_PATH, SCAN);
    click(&mut h, "Replace my saved OPENAI_API_KEY key");
    click(
        &mut h,
        "Afterwards, blank the imported values in .env (keeps NAME= placeholders)",
    );
    click(&mut h, "Import selected");
    let body: Value =
        serde_json::from_str(engine.calls()[1].body.as_deref().expect("body")).expect("json");
    assert_eq!(
        body,
        serde_json::json!({"names":["FAKE_STRIPE_KEY",LONG,"OPENAI_API_KEY"],"confirmReplace":["OPENAI_API_KEY"],"blank":true,"gitignore":false})
    );
    assert_eq!(engine.paths(), [SCAN_PATH, IMPORT_PATH, SCAN_PATH]);
    let t = toasts(&h);
    assert_eq!(t.len(), 2);
    assert_eq!(
        (t[0].0.as_str(), t[0].2),
        ("Imported from .env", ToastTone::Ok)
    );
    assert_eq!(
        t[0].1,
        "2 secrets moved into the vault: FAKE_STRIPE_KEY, OPENAI_API_KEY. The file now keeps NAME= placeholders only. New agent sessions in this workspace receive them; restart a running one to pick them up now."
    );
    assert_eq!(
        (t[1].0.as_str(), t[1].2),
        ("Rotate these secrets", ToastTone::Danger)
    );
    assert!(
        !is_checked(
            &h,
            "Afterwards, blank the imported values in .env (keeps NAME= placeholders)"
        ),
        "rescan resets the follow-ups"
    );
}

#[test]
fn nothing_selected_and_refused() {
    let (mut h, engine) = scanned("lucid-dark", WIDE, SCAN);
    click(&mut h, "FAKE_STRIPE_KEY");
    click(&mut h, LONG);
    click(&mut h, "Import selected");
    assert_eq!(engine.paths(), [SCAN_PATH], "nothing sent");
    assert_eq!(
        toasts(&h).last().cloned(),
        Some((
            "Nothing selected".into(),
            "Tick the names to move into the vault.".into(),
            ToastTone::Warn
        ))
    );
    click(&mut h, "FAKE_STRIPE_KEY");
    engine.reply(
        IMPORT_PATH,
        r#"{"ok":false,"error":"the vault is unreadable: fake; the file was left as it was"}"#,
    );
    click(&mut h, "Import selected");
    assert_eq!(
        toasts(&h).last().cloned(),
        Some(("Import refused".into(), "the vault is unreadable: fake; the file was left as it was. Nothing in the file was changed.".into(), ToastTone::Danger))
    );
    assert_eq!(
        engine.paths(),
        [SCAN_PATH, IMPORT_PATH],
        "no rescan after a refusal"
    );
}

#[test]
fn write_temporarily_and_blank() {
    let (mut h, engine) = scanned("lucid-dark", WIDE, SCAN);
    click(
        &mut h,
        "Write .env temporarily (for a tool that only reads the file)",
    );
    h.get_by_label_contains(
        "Refused in a folder a cloud client syncs (OneDrive, Dropbox, iCloud, Google Drive, Box)",
    );
    click(&mut h, "Duration");
    click(&mut h, "5 minutes");
    engine.reply(
        "/api/vault/env/materialize",
        r#"{"ok":true,"data":{"path":".env","names":["FAKE_A","FAKE_B"],"until":1798200000000}}"#,
    );
    click(&mut h, "Write now");
    assert_eq!(engine.last_body(), serde_json::json!({"minutes":5}));
    assert_eq!(
        toasts(&h).last().cloned(),
        Some((
            "Secrets written to the file".into(),
            "2 names written into .env until 12:00:00 PM. They are blanked again after that."
                .into(),
            ToastTone::Warn
        ))
    );
    engine.reply(
        "/api/vault/env/materialize",
        r#"{"ok":false,"error":".env is not git-ignored; add it to .gitignore first"}"#,
    );
    click(&mut h, "Write now");
    assert_eq!(
        toasts(&h).last().cloned(),
        Some((
            "Not written".into(),
            ".env is not git-ignored; add it to .gitignore first".into(),
            ToastTone::Danger
        ))
    );
    engine.reply(
        "/api/vault/env/unmaterialize",
        r#"{"ok":true,"data":{"blanked":true,"names":["FAKE_A"]}}"#,
    );
    engine.reply(
        "/api/vault/env/unmaterialize",
        r#"{"ok":true,"data":{"blanked":false,"names":[]}}"#,
    );
    click(&mut h, "Blank now");
    click(&mut h, "Blank now");
    click(&mut h, "Blank now");
    let t = toasts(&h);
    let last3: Vec<&str> = t[t.len() - 3..].iter().map(|t| t.0.as_str()).collect();
    assert_eq!(last3, ["File blanked", "Nothing to blank", "Not blanked"]);
    assert_eq!(
        t[t.len() - 2].1,
        "The file holds no workspace secret values."
    );
}

#[test]
fn buttons_disabled_while_running() {
    let engine = FakeEngine::default();
    *engine.hold.lock().expect("lock") = Some(SCAN_PATH.into());
    let mut h = harness("lucid-dark", WIDE, &engine);
    click(&mut h, "Import from .env");
    click(&mut h, "Scan .env");
    assert!(
        h.get_by_role_and_label(Role::Button, "Scan .env")
            .accesskit_node()
            .is_disabled()
    );
    click(&mut h, "Scan .env");
    assert_eq!(engine.paths(), [SCAN_PATH], "one call while running");
    let held = engine.held.lock().expect("lock").pop().expect("held");
    held(Ok(SCAN.into()));
    h.run();
    assert!(
        !h.get_by_role_and_label(Role::Button, "Scan .env")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_label("FAKE_STRIPE_KEY");
}

fn offered(scan: &str) -> (Harness<'static, World>, FakeEngine) {
    let engine = FakeEngine::default();
    engine.reply(SCAN_PATH, scan);
    let mut h = harness("lucid-dark", WIDE, &engine);
    h.state_mut().offer = Some("/home/dev/projects/fake-shop".into());
    h.run();
    h.run();
    (h, engine)
}

#[test]
fn offer_once_per_workspace_then_review() {
    let (mut h, engine) = offered(SCAN);
    assert_eq!(
        toasts(&h),
        [("This workspace has a .env file".into(), "2 secrets in it can move into the encrypted vault, so the file no longer has to hold them.".into(), ToastTone::Info)]
    );
    assert_eq!(h.state().toasts[0].timeout_ms, Some(15000.0));
    h.state_mut().offer = Some("/home/dev/projects/fake-shop".into());
    h.run();
    assert_eq!(engine.paths(), [SCAN_PATH], "once per workspace");
    engine.reply(SCAN_PATH, SCAN);
    click(&mut h, "Review");
    assert_eq!(engine.paths(), [SCAN_PATH, SCAN_PATH]);
    h.get_by_label("FAKE_STRIPE_KEY");
    assert!(h.query_by_label("Review").is_none());
}

#[test]
fn offer_not_now_and_nothing_to_offer() {
    let (mut h, _) = offered(SCAN);
    click(&mut h, "Not now");
    assert!(h.query_by_label("Review").is_none());
    assert!(h.query_by_label("Scan .env").is_none(), "stays collapsed");
    let (h, _) = offered(SCAN_COMMITTED);
    assert!(toasts(&h).is_empty(), "repository names are not offered");
    assert!(h.query_by_label("Review").is_none());
}

#[test]
fn debug_shows_no_names() {
    let (h, _) = scanned("lucid-dark", WIDE, SCAN);
    let d = format!("{:?}", h.state().card);
    assert!(!d.contains("FAKE_STRIPE_KEY") && !d.contains("0005"), "{d}");
}

fn scan_evidence(theme: &str, size: Vec2, name: &str) {
    let (mut h, _) = scanned(theme, size, SCAN);
    evidence(name, &mut h);
}

#[test]
fn snapshot_scan_dark_wide() {
    scan_evidence("lucid-dark", WIDE, "SETTINGS-668-scan-dark-wide-after");
}

#[test]
fn snapshot_scan_dark_narrow() {
    scan_evidence("lucid-dark", NARROW, "SETTINGS-668-scan-dark-narrow-after");
}

#[test]
fn snapshot_scan_light_wide() {
    scan_evidence("lucid-light", WIDE, "SETTINGS-668-scan-light-wide-after");
}

#[test]
fn snapshot_scan_light_narrow() {
    scan_evidence(
        "lucid-light",
        NARROW,
        "SETTINGS-668-scan-light-narrow-after",
    );
}

#[test]
fn snapshot_committed_and_write_block() {
    let (mut h, _) = scanned("lucid-dark", WIDE, SCAN_COMMITTED);
    click(
        &mut h,
        "Write .env temporarily (for a tool that only reads the file)",
    );
    evidence("SETTINGS-683-write-dark-wide-after", &mut h);
}

#[test]
fn snapshot_offer() {
    let (mut h, _) = offered(SCAN);
    evidence("SETTINGS-690-offer-dark-wide-after", &mut h);
}

#[test]
fn rescan_after_import_waits_for_a_scan_in_flight() {
    let (mut h, engine) = scanned("lucid-dark", WIDE, SCAN);
    // Import is disabled during a scan, so the scan starts while the import is in flight.
    *engine.hold.lock().expect("lock") = Some(IMPORT_PATH.into());
    engine.reply(IMPORT_PATH, IMPORTED);
    click(&mut h, "Import selected");
    *engine.hold.lock().expect("lock") = Some(SCAN_PATH.into());
    click(&mut h, "Scan .env");
    let import = engine.held.lock().expect("lock").remove(0);
    import(Ok(IMPORTED.into()));
    h.run();
    assert_eq!(
        engine.paths(),
        [SCAN_PATH, IMPORT_PATH, SCAN_PATH],
        "rescan waits"
    );
    let held = engine.held.lock().expect("lock").pop().expect("held");
    held(Ok(SCAN.into()));
    h.run();
    assert_eq!(
        engine.paths(),
        [SCAN_PATH, IMPORT_PATH, SCAN_PATH, SCAN_PATH],
        "the post-import rescan runs once the earlier scan lands"
    );
}

#[test]
fn offer_before_any_frame_repaints_and_lands() {
    let engine = FakeEngine::default();
    *engine.hold.lock().expect("lock") = Some(SCAN_PATH.into());
    let req = Requests::default();
    let pal = palette("lucid-dark").expect("theme");
    let ectx = egui::Context::default();
    let mut card = EnvCard::new();
    for _ in 0..4 {
        ectx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
    }
    assert!(!ectx.has_requested_repaint(), "settled");
    card.offer(
        &ectx,
        &AreaCtx::new(pal, &req, &engine),
        "/home/dev/projects/fake-shop",
    );
    let held = engine.held.lock().expect("lock").pop().expect("held");
    held(Ok(SCAN.into()));
    assert!(ectx.has_requested_repaint(), "the reply repaints");
    ectx.run_ui(egui::RawInput::default(), |ui| {
        card.ui(ui, &AreaCtx::new(pal, &req, &engine));
    })
    .textures_delta
    .clear();
    let t = req.take_toasts();
    assert_eq!(
        t.first().map(|t| t.title.as_str()),
        Some("This workspace has a .env file")
    );
}

#[test]
fn import_is_disabled_while_a_rescan_runs() {
    let (mut h, engine) = scanned("lucid-dark", WIDE, SCAN);
    *engine.hold.lock().expect("lock") = Some(SCAN_PATH.into());
    click(&mut h, "Scan .env");
    assert!(
        h.get_by_label("Import selected")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn a_last4_that_splits_an_emoji_still_shows_the_scan() {
    let scan = r#"{"ok":true,"data":{"workspace":"/w","file":".env","exists":true,"isGit":false,"ignored":false,"committed":false,"tracked":false,"problems":[],
"rows":[{"name":"FAKE_EMOJI_PASS","line":1,"slot":"workspace","ref":"ws:abc:FAKE_EMOJI_PASS","envName":"FAKE_EMOJI_PASS","kind":"password","last4":"\ude00xyz","status":"new"}]}}"#;
    let (h, _) = scanned("lucid-dark", WIDE, scan);
    h.get_by_label("\u{2022}\u{2022}\u{2022}\u{2022}xyz");
}
