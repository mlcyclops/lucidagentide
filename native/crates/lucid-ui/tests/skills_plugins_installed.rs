// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Plugins drawer's INSTALLED tab and the purchase restore flow, driven through
//! `PluginsDrawer` and a fake engine answering with replies shaped like the `/api/plugins*`
//! handlers of `desktop/dev.ts` (`native/fixtures/lucid-ui/skills_plugins/installed/`).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::skills_plugins::catalog::DrawerTab;
use lucid_ui::areas::skills_plugins::plugins::PluginsDrawer;
use lucid_ui::areas::{AreaCtx, Engine, EngineCall, EngineError, EngineReply, Method, Requests};
use lucid_ui::shell::MIN_SIZE;
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

macro_rules! reply {
    ($f:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/lucid-ui/skills_plugins/installed/",
            $f
        ))
    };
}

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const TALL: Vec2 = Vec2::new(1320.0, 2000.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

/// Answers each call from a `(method, path)` table; the last reply of a route repeats.
#[derive(Debug, Clone, Default)]
struct FakeEngine {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Debug, Default)]
struct Inner {
    replies: HashMap<(String, String), VecDeque<String>>,
    calls: Vec<EngineCall>,
}

fn key(m: Method, path: &str) -> (String, String) {
    (format!("{m:?}"), path.to_owned())
}

impl FakeEngine {
    /// The four-plugin list with every purchase intact.
    fn standard() -> Self {
        let e = Self::default();
        e.set(Method::Get, "/api/plugins", reply!("list.json"));
        e.set(Method::Get, "/api/plugins/health", reply!("health_ok.json"));
        e.set(
            Method::Post,
            "/api/plugins/restore",
            reply!("health_ok.json"),
        );
        e
    }

    fn set(&self, m: Method, path: &str, body: &str) {
        self.inner
            .lock()
            .expect("lock")
            .replies
            .insert(key(m, path), VecDeque::from([body.to_owned()]));
    }

    fn unset(&self, m: Method, path: &str) {
        self.inner
            .lock()
            .expect("lock")
            .replies
            .remove(&key(m, path));
    }

    fn posts_to(&self, path: &str) -> Vec<String> {
        self.inner
            .lock()
            .expect("lock")
            .calls
            .iter()
            .filter(|c| c.method == Method::Post && c.path == path)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let r = {
            let mut i = self.inner.lock().expect("lock");
            i.calls.push(call.clone());
            match i.replies.get_mut(&key(call.method, &call.path)) {
                Some(q) if q.len() > 1 => Ok(q.pop_front().expect("non-empty")),
                Some(q) => q.front().cloned().ok_or(EngineError::NotStarted),
                None => Err(EngineError::Failed(format!("no fixture for {}", call.path))),
            }
        };
        reply(r);
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct Rig {
    drawer: PluginsDrawer,
    requests: Requests,
    engine: FakeEngine,
    toasts: Vec<ToastOpts>,
    dismissed: Vec<&'static str>,
}

fn rig(engine: FakeEngine, theme_id: &str, size: Vec2) -> Harness<'static, Rig> {
    rig_stepping(engine, theme_id, size, 0.25)
}

/// [`rig`] with `dt` seconds a frame: a short one keeps a held button a press.
fn rig_stepping(engine: FakeEngine, theme_id: &str, size: Vec2, dt: f32) -> Harness<'static, Rig> {
    let palette = theme::palette(theme_id).expect("theme");
    let mut drawer = PluginsDrawer::default();
    drawer.open_tab(DrawerTab::Installed);
    let state = Rig {
        drawer,
        requests: Requests::default(),
        engine,
        toasts: Vec::new(),
        dismissed: Vec::new(),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(dt)
        .allow_missing_glyphs()
        .build_ui_state(
            move |ui, r: &mut Rig| {
                theme::apply(ui.ctx(), palette);
                let ctx = AreaCtx::new(palette, &r.requests, &r.engine);
                egui::CentralPanel::default().show(ui, |ui| r.drawer.ui(ui, &ctx));
                r.toasts.extend(r.requests.take_toasts());
                r.dismissed.extend(r.requests.take_dismissed());
            },
            state,
        );
    h.run();
    h
}

fn titles(h: &Harness<'_, Rig>) -> Vec<String> {
    h.state().toasts.iter().map(|t| t.title.clone()).collect()
}

fn toast<'a>(h: &'a Harness<'_, Rig>, title: &str) -> &'a ToastOpts {
    h.state()
        .toasts
        .iter()
        .find(|t| t.title == title)
        .unwrap_or_else(|| panic!("toast {title:?} in {:?}", titles(h)))
}

fn type_search(h: &mut Harness<'_, Rig>, q: &str) {
    h.get_by_label("Search plugins").click();
    h.run();
    h.get_by_label("Search plugins").type_text(q);
    h.run();
}

#[test]
fn installed_cards_show_kind_chip_description_and_state() {
    let h = rig(FakeEngine::standard(), "lucid-dark", TALL);
    for text in [
        "Plugins on this machine. Store plugins install and update from their cards. A private plugin is a .lplugin.zip you install here yourself: it runs in the same sandbox as a store plugin, is marked when it is unsigned, and is never updated automatically.",
        "Web app 1.4.0",
        "Local server 0.3.1",
        "Local program 0.0.9",
        "Lucid Agent World 1.0.2",
        "LUCID store",
        "Private, signed by TECHLEAD 187 LLC",
        "Private, unsigned",
        "From the LUCID store. Updates come from its card on the Premium tab.",
        "A Lucid Agent World for the Visualize view. Pick it in Visualize's style picker; it never runs as a program.",
        "Installed from a file you chose, signed by TECHLEAD 187 LLC. Never updated automatically: install a newer file to update it.",
        "Installed from a file you chose. LUCID cannot confirm who made it. It runs in the same sandbox as store plugins and is never updated automatically.",
        "Running",
        "Stopped with an error",
        "Not running",
        "Version 1.0.2",
        "Install from file",
    ] {
        assert!(
            h.query_all_by_label(text).next().is_some(),
            "{text:?} shows"
        );
    }
    for name in ["Pathfinder", "Christmas", "Acme Notes", "Home Lab Monitor"] {
        assert!(
            h.query_by_label(&format!("{name} poster")).is_some(),
            "{name} has a poster"
        );
    }
    // Open for every plugin, Remove only for a private one, Open in Visualize for a world.
    assert!(h.query_by_label("Open Pathfinder").is_some(), "store Open");
    assert!(
        h.query_by_label("Remove Pathfinder").is_none(),
        "no Remove on a store plugin"
    );
    assert!(
        h.query_by_label("Remove Acme Notes").is_some(),
        "private Remove"
    );
    assert!(
        h.query_by_label("Open in Visualize Christmas").is_some(),
        "world open"
    );
    assert!(
        h.query_by_label("Open Christmas").is_none(),
        "a world never runs"
    );
    assert!(
        h.query_by_label("Restore purchases").is_some(),
        "Restore purchases"
    );
}

#[test]
fn empty_and_no_match_states() {
    let e = FakeEngine::standard();
    e.set(Method::Get, "/api/plugins", reply!("list_empty.json"));
    let h = rig(e, "lucid-dark", WIDE);
    assert!(
        h.query_by_label("No plugins are installed yet.").is_some(),
        "empty"
    );

    let mut h = rig(FakeEngine::standard(), "lucid-dark", TALL);
    type_search(&mut h, "unsigned");
    assert!(
        h.query_by_label("Home Lab Monitor poster").is_some(),
        "provenance matches"
    );
    assert!(
        h.query_by_label("Pathfinder poster").is_none(),
        "others filtered"
    );
    type_search(&mut h, "zzz");
    assert!(
        h.query_by_label("No plugins match \"unsignedzzz\".")
            .is_some(),
        "no match line"
    );
}

#[test]
fn open_starts_the_plugin_and_says_tabs_are_missing() {
    let e = FakeEngine::standard();
    e.set(Method::Post, "/api/plugins/start", reply!("start_ok.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.get_by_label("Open Pathfinder").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/plugins/start"),
        vec![r#"{"id":"pathfinder"}"#]
    );
    let t = toast(&h, "Plugin tabs are not in the Rust app yet");
    assert_eq!(t.tone, ToastTone::Info, "info tone");
    assert!(
        h.query_by_label("Starting Pathfinder.").is_none(),
        "note cleared"
    );

    e.set(
        Method::Post,
        "/api/plugins/start",
        reply!("start_fail.json"),
    );
    h.get_by_label("Open Acme Notes").click();
    h.run();
    assert!(
        h.query_by_label("Acme Notes did not start: port 41000 is taken")
            .is_some(),
        "error note"
    );
    e.unset(Method::Post, "/api/plugins/start");
    h.get_by_label("Open Home Lab Monitor").click();
    h.run();
    assert!(
        h.query_by_label("Home Lab Monitor did not start.")
            .is_some(),
        "no answer note"
    );
}

/// A list reply: Pathfinder if `first`, then Trailhead, a plugin whose card is laid out like Pathfinder's.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "with or without the first"
)]
fn alike(first: bool) -> String {
    let mut v: serde_json::Value = serde_json::from_str(reply!("list.json")).expect("fixture");
    let rows = v["data"]["plugins"].as_array_mut().expect("plugins");
    rows.truncate(1);
    let mut twin = rows[0].clone();
    twin["id"] = "trailhead".into();
    twin["name"] = "Trailhead".into();
    if first {
        rows.push(twin);
    } else {
        rows[0] = twin;
    }
    v.to_string()
}

#[expect(clippy::fn_params_excessive_bools, reason = "a press or a release")]
fn button(h: &mut Harness<'_, Rig>, pos: egui::Pos2, down: bool) {
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: down,
        modifiers: egui::Modifiers::NONE,
    });
}

#[test]
fn a_card_button_follows_its_plugin_not_its_place() {
    // A press on the first card's Open and its release; with `reread` the list is read again in between and
    // comes without that card, so the next card's Open lies under the pointer. What was started.
    let started = |reread: bool| {
        let e = FakeEngine::standard();
        e.set(Method::Get, "/api/plugins", &alike(true));
        e.set(Method::Post, "/api/plugins/start", reply!("start_ok.json"));
        let mut h = rig_stepping(e.clone(), "lucid-dark", TALL, 0.03);
        let at = h.get_by_label("Open Pathfinder").rect().center();
        button(&mut h, at, true);
        h.run();
        if reread {
            e.set(Method::Get, "/api/plugins", &alike(false));
            let drawer = &mut h.state_mut().drawer;
            drawer.close();
            drawer.open_tab(DrawerTab::Installed);
            // The answer lands in the frame after the one that asked.
            h.run_steps(4);
            assert!(
                h.get_by_label("Open Trailhead").rect().contains(at),
                "the next card's Open is under the press"
            );
        }
        button(&mut h, at, false);
        h.run();
        e.posts_to("/api/plugins/start")
    };
    assert_eq!(started(false), [r#"{"id":"pathfinder"}"#], "a usual press");
    assert_eq!(
        started(true),
        [""; 0],
        "its card went while the button was down"
    );
}

#[test]
fn world_open_points_at_visualize() {
    let mut h = rig(FakeEngine::standard(), "lucid-dark", TALL);
    h.get_by_label("Open in Visualize Christmas").click();
    h.run();
    assert_eq!(
        toast(&h, "Christmas is installed").desc,
        "Open the Visualize view and pick it in the style picker."
    );
}

#[test]
fn remove_sheet_keeps_or_deletes_data() {
    let e = FakeEngine::standard();
    e.set(
        Method::Post,
        "/api/plugins/uninstall",
        reply!("action_ok.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.get_by_label("Remove Acme Notes").click();
    h.run();
    assert!(
        h.query_by_label("Remove Acme Notes?").is_some(),
        "sheet title"
    );
    assert!(
        h.query_by_label("It stops if it is running, and its files are deleted from this machine.")
            .is_some(),
        "sheet body"
    );
    h.get_by_label("Cancel").click();
    h.run();
    assert!(
        h.query_by_label("Remove Acme Notes?").is_none(),
        "Cancel closes"
    );
    assert!(
        e.posts_to("/api/plugins/uninstall").is_empty(),
        "nothing removed"
    );

    h.get_by_label("Remove Acme Notes").click();
    h.run();
    h.get_by_label("Remove").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/plugins/uninstall"),
        vec![r#"{"id":"acme-notes","keepData":true}"#]
    );
    assert_eq!(
        toast(&h, "Acme Notes was removed").desc,
        "Its data folder was kept."
    );

    h.get_by_label("Remove Home Lab Monitor").click();
    h.run();
    h.get_by_label("Also delete its data folder").click();
    h.run();
    h.get_by_label("Remove").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/plugins/uninstall")[1],
        r#"{"id":"home-lab","keepData":false}"#
    );
    assert_eq!(
        toast(&h, "Home Lab Monitor was removed").desc,
        "Its data folder was deleted too."
    );
}

#[test]
fn remove_failure_is_a_card_note() {
    let e = FakeEngine::standard();
    e.set(
        Method::Post,
        "/api/plugins/uninstall",
        reply!("uninstall_fail.json"),
    );
    let mut h = rig(e, "lucid-dark", TALL);
    h.get_by_label("Remove Acme Notes").click();
    h.run();
    h.get_by_label("Remove").click();
    h.run();
    assert!(
        h.query_by_label("Acme Notes was not removed: the plugin folder is in use")
            .is_some(),
        "failure note"
    );
}

#[test]
fn manual_restore_all_clear_and_engine_down() {
    let e = FakeEngine::standard();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    assert!(
        titles(&h).is_empty(),
        "an intact automatic check says nothing"
    );
    assert!(
        e.posts_to("/api/plugins/restore").is_empty(),
        "no backup pass needed"
    );
    h.get_by_label("Restore purchases").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/plugins/restore"),
        vec!["{}"],
        "manual runs the engine pass"
    );
    let t = toast(&h, "Your purchases are in place");
    assert_eq!(
        t.desc,
        "All 2 store items on this machine are installed and intact."
    );

    e.set(
        Method::Get,
        "/api/plugins/health",
        reply!("health_none.json"),
    );
    e.set(
        Method::Post,
        "/api/plugins/restore",
        reply!("health_none.json"),
    );
    h.state_mut().toasts.clear();
    h.get_by_label("Restore purchases").click();
    h.run();
    assert_eq!(
        toast(&h, "Your purchases are in place").desc,
        "Nothing from the LUCID store is recorded on this machine yet."
    );

    e.unset(Method::Get, "/api/plugins/health");
    h.get_by_label("Restore purchases").click();
    h.run();
    let t = toast(&h, "Purchases were not checked");
    assert_eq!(
        t.desc,
        "The install service did not answer. Is the LUCID engine running?"
    );
    assert_eq!(t.tone, ToastTone::Danger, "danger");
}

#[test]
fn automatic_restore_reports_pending_and_not_in_store_once() {
    let e = FakeEngine::standard();
    e.set(
        Method::Get,
        "/api/plugins/health",
        reply!("health_broken.json"),
    );
    e.set(
        Method::Post,
        "/api/plugins/restore",
        reply!("health_broken.json"),
    );
    let mut h = rig(e, "lucid-dark", TALL);
    // No store in the Rust app: the store item waits (offline copy), the retired world cannot come back.
    let t = toast(&h, "1 purchased item needs restoring");
    assert_eq!(
        t.desc,
        "Pathfinder is missing or damaged on this machine, and the LUCID store could not be reached to reinstall it. Check your connection, then Retry."
    );
    assert_eq!(t.tone, ToastTone::Warn, "warn");
    assert_eq!(t.timeout_ms, Some(0.0), "persistent");
    assert!(
        toast(&h, "1 item could not be restored")
            .desc
            .starts_with("Retired World is missing"),
        "not-in-store names the health item"
    );

    // Reopen: the same pending toast does not stack, the given-up world is not re-reported.
    h.state_mut().drawer.close();
    h.run();
    h.state_mut().toasts.clear();
    h.state_mut().drawer.open_tab(DrawerTab::Installed);
    h.run();
    assert!(titles(&h).is_empty(), "nothing new: {:?}", titles(&h));

    // Restore purchases asks again about everything.
    h.get_by_label("Restore purchases").click();
    h.run();
    toast(&h, "1 purchased item needs restoring");
    toast(&h, "1 item could not be restored");
}

#[test]
fn engine_repairs_are_announced_once() {
    let e = FakeEngine::standard();
    e.set(
        Method::Get,
        "/api/plugins/health",
        reply!("health_backup.json"),
    );
    e.set(
        Method::Post,
        "/api/plugins/restore",
        reply!("restore_repaired.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    assert_eq!(
        e.posts_to("/api/plugins/restore").len(),
        1,
        "a backup pass runs on its own"
    );
    let t = toast(&h, "Repaired 1 Lucid Agent World after an update");
    assert!(
        t.desc.starts_with("Christmas was missing"),
        "store name: {}",
        t.desc
    );
    assert_eq!(t.timeout_ms, Some(10_000.0), "10 s");
    h.state_mut().toasts.clear();
    h.get_by_label("Restore purchases").click();
    h.run();
    assert!(
        !titles(&h).iter().any(|t| t.starts_with("Repaired")),
        "shown once: {:?}",
        titles(&h)
    );
}

fn evidence_dir() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence")
}

fn evidence(row: &str, theme_id: &str, size: Vec2, tag: &str) {
    let sheet = row == "134";
    let mut h = rig(FakeEngine::standard(), theme_id, size);
    if sheet {
        h.get_by_label("Remove Home Lab Monitor").scroll_to_me();
        h.run();
        h.get_by_label("Remove Home Lab Monitor").click();
        h.run();
        assert!(
            h.query_by_label("Remove Home Lab Monitor?").is_some(),
            "sheet open"
        );
    }
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{row} {theme_id} {tag}: {report:?}");
    h.snapshot_options(
        format!("PLUGINS-{row}-after-{theme_id}-{tag}"),
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
}

#[test]
fn evidence_120_dark_wide() {
    evidence("120", "lucid-dark", WIDE, "wide");
}

#[test]
fn evidence_120_dark_narrow() {
    evidence("120", "lucid-dark", NARROW, "narrow");
}

#[test]
fn evidence_120_light_wide() {
    evidence("120", "lucid-light", WIDE, "wide");
}

#[test]
fn evidence_120_light_narrow() {
    evidence("120", "lucid-light", NARROW, "narrow");
}

#[test]
fn evidence_134_dark_wide() {
    evidence("134", "lucid-dark", WIDE, "wide");
}

#[test]
fn evidence_134_dark_narrow() {
    evidence("134", "lucid-dark", NARROW, "narrow");
}

#[test]
fn evidence_134_light_wide() {
    evidence("134", "lucid-light", WIDE, "wide");
}

#[test]
fn evidence_134_light_narrow() {
    evidence("134", "lucid-light", NARROW, "narrow");
}

#[test]
fn a_row_without_a_source_is_not_shown_as_the_store() {
    let e = FakeEngine::standard();
    e.set(
        Method::Get,
        "/api/plugins",
        r#"{"ok":true,"data":{"plugins":[{"id":"odd","name":"Odd","version":"1","kind":"web","state":"stopped"}]}}"#,
    );
    let h = rig(e, "lucid-dark", TALL);
    assert!(h.query_by_label("LUCID store").is_none(), "no store chip");
    assert!(h.query_by_label("Private, unsigned").is_some());
    assert!(h.query_by_label("Remove Odd").is_none(), "nor removable");
}

#[test]
fn a_health_reply_without_items_is_not_an_all_clear() {
    let e = FakeEngine::standard();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    let odd = r#"{"ok":true,"data":{}}"#;
    e.set(Method::Get, "/api/plugins/health", odd);
    e.set(Method::Post, "/api/plugins/restore", odd);
    h.get_by_label("Restore purchases").click();
    h.run();
    assert_eq!(titles(&h), ["Purchases were not checked"]);
}

#[test]
fn an_add_on_that_does_not_start_says_so_on_this_tab() {
    let e = FakeEngine::standard();
    e.set(
        Method::Get,
        "/api/plugins",
        r#"{"ok":true,"data":{"plugins":[{"id":"herd","name":"Herd","version":"1","kind":"daemon","state":"stopped","source":"private","signed":true}]}}"#,
    );
    e.set(
        Method::Post,
        "/api/plugins/start",
        reply!("start_fail.json"),
    );
    let mut h = rig(e, "lucid-dark", TALL);
    h.get_by_label("Open Herd").click();
    h.run();
    h.run();
    assert!(
        h.query_by_label_contains("Herd did not start").is_some(),
        "the note shows on the Installed tab"
    );
}

#[test]
fn a_later_all_clear_dismisses_the_restore_warnings() {
    let e = FakeEngine::standard();
    let broken = reply!("health_broken.json");
    e.set(Method::Get, "/api/plugins/health", broken);
    e.set(Method::Post, "/api/plugins/restore", broken);
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    let keys: Vec<_> = h.state().toasts.iter().filter_map(|t| t.key).collect();
    assert_eq!(keys.len(), 2, "each lasting warning can be replaced");
    let ok = reply!("health_ok.json");
    e.set(Method::Get, "/api/plugins/health", ok);
    e.set(Method::Post, "/api/plugins/restore", ok);
    h.get_by_label("Restore purchases").click();
    h.run();
    let gone = &h.state().dismissed;
    assert!(keys.iter().all(|k| gone.contains(k)), "{gone:?}");
}
