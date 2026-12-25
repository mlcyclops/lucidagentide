// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Plugins drawer (`plugins_flyout.ts`) driven through a fake engine that answers with the
//! bridge's route shapes (`native/fixtures/lucid-ui/skills_plugins/drawer/`), plus snapshot
//! evidence with the kit's box audit. The drawer runs signed out with nothing entitled (no store
//! seam in the Rust app).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::{Key, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::skills_plugins::catalog::{self, DrawerTab, PLUGIN_LICENSE_URL};
use lucid_ui::areas::skills_plugins::plugins::{PluginsDrawer, STORE_TITLE, TABS_TITLE};
use lucid_ui::areas::{
    AreaCtx, Engine, EngineCall, EngineError, EngineReply, FileDialog, FileDialogResult, Method,
    Requests,
};
use lucid_ui::shell::MIN_SIZE;
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};
use lucid_ui_kit::theme;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

macro_rules! reply {
    ($f:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/lucid-ui/skills_plugins/drawer/",
            $f
        ))
    };
}

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const TALL: Vec2 = Vec2::new(1320.0, 2600.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);

/// Answers each call from a `(method, path)` table, queued so a test can hold replies back.
#[derive(Debug, Clone, Default)]
struct FakeEngine {
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    replies: HashMap<(String, String), VecDeque<String>>,
    calls: Vec<EngineCall>,
    held: Vec<(EngineCall, EngineReply)>,
    hold: bool,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inner")
            .field("calls", &self.calls)
            .finish_non_exhaustive()
    }
}

fn key(m: Method, path: &str) -> (String, String) {
    (format!("{m:?}"), path.to_owned())
}

impl FakeEngine {
    fn with_list(list: &str) -> Self {
        let e = Self::default();
        e.on(Method::Get, "/api/plugins", list);
        e
    }

    /// Adds a reply; the last one for a route repeats.
    fn on(&self, m: Method, path: &str, body: &str) {
        self.inner
            .lock()
            .expect("lock")
            .replies
            .entry(key(m, path))
            .or_default()
            .push_back(body.to_owned());
    }

    /// Replaces every reply of a route.
    fn set(&self, m: Method, path: &str, body: &str) {
        let mut i = self.inner.lock().expect("lock");
        i.replies
            .insert(key(m, path), VecDeque::from([body.to_owned()]));
    }

    fn hold(&self) {
        self.inner.lock().expect("lock").hold = true;
    }

    fn release(&self) {
        self.inner.lock().expect("lock").hold = false;
        let held = std::mem::take(&mut self.inner.lock().expect("lock").held);
        for (call, reply) in held {
            reply(self.answer(&call));
        }
    }

    fn answer(&self, call: &EngineCall) -> Result<String, EngineError> {
        let mut i = self.inner.lock().expect("lock");
        let q = i.replies.get_mut(&key(call.method, &call.path));
        match q {
            Some(q) if q.len() > 1 => Ok(q.pop_front().expect("non-empty")),
            Some(q) => q.front().cloned().ok_or(EngineError::NotStarted),
            None => Err(EngineError::Failed(format!("no fixture for {}", call.path))),
        }
    }

    fn calls(&self) -> Vec<EngineCall> {
        self.inner.lock().expect("lock").calls.clone()
    }

    fn gets_of(&self, path: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| c.method == Method::Get && c.path == path)
            .count()
    }

    fn posts_to(&self, path: &str) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|c| c.method == Method::Post && c.path == path)
            .map(|c| c.body.unwrap_or_default())
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let hold = {
            let mut i = self.inner.lock().expect("lock");
            i.calls.push(call.clone());
            i.hold
        };
        if hold {
            self.inner.lock().expect("lock").held.push((call, reply));
        } else {
            let r = self.answer(&call);
            reply(r);
        }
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
    external: Vec<String>,
    /// What the file picker answers, in order; the titles it was opened with.
    picks: VecDeque<FileDialogResult>,
    picked: Vec<FileDialog>,
}

fn rig(engine: FakeEngine, theme_id: &str, size: Vec2) -> Harness<'static, Rig> {
    let palette = theme::palette(theme_id).expect("theme");
    let mut drawer = PluginsDrawer::default();
    drawer.open();
    let state = Rig {
        drawer,
        requests: Requests::default(),
        engine,
        toasts: Vec::new(),
        external: Vec::new(),
        picks: VecDeque::new(),
        picked: Vec::new(),
    };
    let mut h = Harness::builder()
        .with_size(size)
        .allow_missing_glyphs()
        .build_ui_state(
            move |ui, r: &mut Rig| {
                theme::apply(ui.ctx(), palette);
                let ctx = AreaCtx::new(palette, &r.requests, &r.engine);
                egui::CentralPanel::default().show(ui, |ui| r.drawer.ui(ui, &ctx));
                r.toasts.extend(r.requests.take_toasts());
                r.external.extend(r.requests.take_external());
                for (ticket, dialog) in r.requests.take_dialogs() {
                    r.picked.push(dialog);
                    if let Some(result) = r.picks.pop_front() {
                        r.requests.deliver_dialog(ticket, result);
                        ui.ctx().request_repaint();
                    }
                }
            },
            state,
        );
    h.run();
    h
}

fn last_toast(h: &Harness<'_, Rig>) -> ToastOpts {
    h.state().toasts.last().cloned().expect("a toast")
}

fn search(h: &mut Harness<'_, Rig>, q: &str) {
    h.get_by_label("Search plugins").click();
    h.run();
    h.get_by_label("Search plugins").type_text(q);
    h.run();
}

fn press(h: &mut Harness<'_, Rig>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
}

fn has(h: &Harness<'_, Rig>, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

#[test]
fn opens_on_premium_with_its_sections_and_refreshes_every_open() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    assert_eq!(h.state().drawer.tab(), DrawerTab::Premium);
    assert!(has(&h, "Plugins"), "title");
    for t in ["Premium", "Free", "Installed"] {
        assert!(has(&h, t), "tab {t}");
    }
    for s in [
        "Lucid Agent World Packs",
        "Lucid Agent Worlds",
        "Civilian",
        "Government",
        "Many worlds in one purchase. The worlds a pack unlocks install from their own cards.",
        "Sold only after government access is verified. Black Arrow Systems partner apps open on the partner's site.",
    ] {
        assert!(has(&h, s), "section {s}");
    }
    assert!(has(
        &h,
        "Government plugins are sold only to verified government accounts. Sign in, then request access; a verified .gov or .mil email is approved right away."
    ));
    let lists = e.gets_of("/api/plugins");
    assert!(lists >= 1, "the open lists");
    // Switch away, close, reopen: lands on Premium again and lists again.
    press(&mut h, "Free");
    assert_eq!(h.state().drawer.tab(), DrawerTab::Free);
    press(&mut h, "Close plugins");
    assert!(!h.state().drawer.is_open());
    h.state_mut().drawer.open();
    h.run();
    assert_eq!(h.state().drawer.tab(), DrawerTab::Premium);
    let again = e.gets_of("/api/plugins");
    assert!(again > lists, "every open refreshes");
    // A named tab while open only switches.
    h.state_mut().drawer.open_tab(DrawerTab::Free);
    h.run();
    assert_eq!(h.state().drawer.tab(), DrawerTab::Free);
    assert_eq!(e.gets_of("/api/plugins"), again);
}

#[test]
fn arrow_keys_move_between_tabs_and_wrap() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        WIDE,
    );
    h.run();
    // The active tab has focus after the open.
    h.key_press(Key::ArrowLeft);
    h.run();
    assert_eq!(h.state().drawer.tab(), DrawerTab::Installed, "wraps left");
    h.run();
    assert!(
        h.query_all_by_label("Installed").any(|n| n.is_focused()),
        "focus follows the tab"
    );
    h.run();
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(h.state().drawer.tab(), DrawerTab::Premium, "wraps right");
    h.run();
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(h.state().drawer.tab(), DrawerTab::Free);
    h.run();
    assert!(
        h.query_all_by_label("Free").any(|n| n.is_focused()),
        "focus follows the tab"
    );
}

#[test]
fn search_filters_and_says_when_nothing_matches() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    search(&mut h, "black arrow");
    assert!(has(&h, "MDMP Engine"), "partner matches");
    assert!(!has(&h, "Patron Class"));
    assert!(!has(&h, "Lucid Agent World Packs"), "empty sections hide");
    search(&mut h, "zzzz");
    assert!(has(&h, "No plugins match \"black arrowzzzz\"."));
    // The query is kept across tabs and opens.
    press(&mut h, "Free");
    assert!(has(&h, "No plugins match \"black arrowzzzz\"."));
}

#[test]
fn escape_closes_the_sheet_first_then_the_drawer() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    e.on(
        Method::Get,
        "/api/plugins/license?id=quantum-cloak",
        reply!("license_ok.json"),
    );
    let mut h = rig(e, "lucid-dark", TALL);
    search(&mut h, "quantum");
    press(&mut h, "License: Quantum Cloak");
    assert!(has(&h, "Quantum Cloak 1.0.0 license"), "sheet title");
    assert!(
        h.query_by_label_contains("A perpetual license for one user.")
            .is_some()
    );
    press(&mut h, "Published copy");
    assert_eq!(h.state().external, [PLUGIN_LICENSE_URL]);
    h.key_press(Key::Escape);
    h.run();
    assert!(!has(&h, "Quantum Cloak 1.0.0 license"), "sheet closed");
    assert!(h.state().drawer.is_open(), "drawer stays");
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().drawer.is_open(), "then the drawer closes");
}

#[test]
fn license_terms_on_a_card_not_installed_opens_the_published_license() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    search(&mut h, "quantum");
    press(&mut h, "License terms: Quantum Cloak");
    assert_eq!(h.state().external, [PLUGIN_LICENSE_URL]);
    assert!(
        e.calls()
            .iter()
            .all(|c| !c.path.starts_with("/api/plugins/license"))
    );
}

#[test]
fn worlds_fold_to_two_rows_and_unfold() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    assert!(has(&h, "Show all 70 worlds"));
    assert!(!has(&h, "Utah"), "past the two rows");
    press(&mut h, "Show all 70 worlds");
    assert!(has(&h, "Show fewer worlds"));
    press(&mut h, "Show fewer worlds");
    assert!(has(&h, "Show all 70 worlds"));
    search(&mut h, "utah");
    assert!(has(&h, "Utah"));
    assert!(
        !has(&h, "Show all 1 worlds") && !has(&h, "Show fewer worlds"),
        "no toggle while searching"
    );
}

#[test]
fn link_out_cards_visit_the_partner_and_say_whose_it_is() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    search(&mut h, "MDMP");
    assert!(has(&h, "Partner: Black Arrow Systems"));
    press(&mut h, "Visit partner: MDMP Engine");
    assert_eq!(h.state().external, ["https://tacticalmdmp.com/"]);
}

#[test]
fn own_subscription_and_coming_soon_and_no_price_anywhere() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    press(&mut h, "Show all 70 worlds");
    assert!(has(&h, "Own subscription"), "LEAPS meta");
    assert!(
        h.get_by_label("Coming soon: RAPID-SURVEY")
            .accesskit_node()
            .is_disabled(),
        "coming soon is disabled"
    );
    assert!(
        h.query_by_label_contains("$").is_none(),
        "no price is ever drawn (owner rule)"
    );
    assert!(h.query_by_label_contains("One-time").is_none());
}

#[test]
fn store_presses_say_the_store_is_not_here_yet() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    press(&mut h, "Sign in to buy: Patron Class");
    let t = last_toast(&h);
    assert_eq!(t.title, STORE_TITLE);
    assert_eq!(
        t.desc,
        "Sign-in and purchases are not in the Rust app yet. Use the Electron app for them."
    );
    assert_eq!(t.tone, ToastTone::Warn);
    press(&mut h, "Sign in for government access");
    assert_eq!(h.state().toasts.len(), 2);
    assert_eq!(last_toast(&h).title, STORE_TITLE);
}

#[test]
fn open_starts_an_installed_app_and_says_tabs_are_not_here() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    e.on(
        Method::Post,
        "/api/plugins/start",
        reply!("start_fail.json"),
    );
    e.on(Method::Post, "/api/plugins/start", reply!("start_ok.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    search(&mut h, "quantum");
    assert!(has(&h, "License: Quantum Cloak"), "installed says License");
    press(&mut h, "Open: Quantum Cloak");
    assert_eq!(
        e.posts_to("/api/plugins/start"),
        [r#"{"id":"quantum-cloak"}"#]
    );
    assert!(has(&h, "Quantum Cloak did not start: port 47811 is busy"));
    press(&mut h, "Open: Quantum Cloak");
    assert!(
        !has(&h, "Quantum Cloak did not start: port 47811 is busy"),
        "note cleared"
    );
    assert_eq!(last_toast(&h).title, TABS_TITLE);
}

#[test]
fn the_focus_stays_with_the_plugin_when_the_cards_move() {
    let mut h = rig(FakeEngine::default(), "lucid-dark", TALL);
    let focused = |h: &Harness<'_, Rig>| {
        h.query_all_by_label_contains(": ")
            .find(|n| n.accesskit_node().is_focused())
            .and_then(|n| n.accesskit_node().label())
    };
    let names: Vec<String> = h
        .query_all_by_label_contains("License terms: ")
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert!(names.len() > 3, "{names:?}");
    let mut moved = 0;
    for name in names {
        h.set_size(TALL);
        h.run();
        h.get_by_label(&name).focus();
        h.run();
        assert_eq!(focused(&h).as_deref(), Some(name.as_str()));
        // One column less: most cards are in another place, and the last of the folded worlds are gone.
        h.set_size(Vec2::new(900.0, TALL.y));
        h.run();
        if has(&h, &name) {
            assert_eq!(focused(&h).as_deref(), Some(name.as_str()));
            moved += 1;
        }
    }
    assert!(moved > 3, "{moved}");
}

#[test]
fn an_installed_world_points_to_visualize() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_installed.json")),
        "lucid-dark",
        TALL,
    );
    search(&mut h, "utah");
    press(&mut h, "Open in Visualize: Utah");
    let t = last_toast(&h);
    assert_eq!(t.title, "Utah is installed");
    assert_eq!(
        t.desc,
        "Open the Visualize view and pick it in the style picker."
    );
}

#[test]
fn free_tab_lists_sorted_cards_with_chips_downloads_and_links() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    press(&mut h, "Free");
    assert!(has(
        &h,
        "Integrations that are free with LUCID Agent: the ones already built in, optional add-ons that install only when you press Install, and the ones on the way."
    ));
    for c in ["Featured", "Built in", "Planned", "Optional add-on"] {
        assert!(h.query_all_by_label(c).count() >= 1, "chip {c}");
    }
    assert!(has(&h, "6.5M Obsidian downloads"));
    assert!(h.query_all_by_label("In LUCID now").count() >= 1);
    // Featured first: Excalidraw's card is above Git's.
    let ex = h.get_by_label("Excalidraw").rect().min;
    let git = h.get_by_label("Git").rect().min;
    assert!((ex.y, ex.x) < (git.y, git.x), "Excalidraw first");
    press(&mut h, "View project: Excalidraw");
    assert_eq!(
        h.state().external,
        ["https://github.com/excalidraw/excalidraw"]
    );
}

#[test]
fn addon_checks_then_installs_with_a_note_and_toast() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    e.hold();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    press(&mut h, "Free");
    assert!(
        h.get_by_label("Checking: Herd")
            .accesskit_node()
            .is_disabled(),
        "until the list answers"
    );
    e.release();
    h.run();
    assert!(has(&h, "Free, version 1.2.0"));
    e.on(
        Method::Post,
        "/api/plugins/install-offered",
        reply!("install_ok.json"),
    );
    e.set(Method::Get, "/api/plugins", reply!("list_installed.json"));
    press(&mut h, "Install: Herd");
    assert_eq!(
        e.posts_to("/api/plugins/install-offered"),
        [r#"{"id":"herd"}"#]
    );
    assert!(has(
        &h,
        "Installed version 1.2.0. Nothing runs until you open it."
    ));
    let t = last_toast(&h);
    assert_eq!(t.title, "Herd is installed");
    assert_eq!(t.desc, "Open it to start it and see how to use it.");
    assert!(has(&h, "Open: Herd"));
}

#[test]
fn addon_install_failures_say_why() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    e.on(
        Method::Post,
        "/api/plugins/install-offered",
        reply!("install_refused.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    press(&mut h, "Free");
    press(&mut h, "Install: Herd");
    assert!(has(
        &h,
        "Not installed. The security scan stopped the package: a file was flagged"
    ));
    let t = last_toast(&h);
    assert_eq!(t.title, "Herd was not installed");
    assert_eq!(t.tone, ToastTone::Danger);
    e.set(Method::Post, "/api/plugins/install-offered", "<html>");
    press(&mut h, "Install: Herd");
    assert!(has(
        &h,
        "The install service did not answer. Is the LUCID engine running?"
    ));
}

#[test]
fn addon_not_in_this_build_explains() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_none_offered.json")),
        "lucid-dark",
        TALL,
    );
    press(&mut h, "Free");
    assert!(
        h.get_by_label("Not in this build: Herd")
            .accesskit_node()
            .is_disabled()
    );
    assert!(has(&h, "Free, not included in this copy"));
    assert!(has(
        &h,
        "This copy of LUCID does not include the signed Herd package. If you have the package file, install it here."
    ));
}

#[test]
fn addon_update_shows_both_versions() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_herd_old.json")),
        "lucid-dark",
        TALL,
    );
    press(&mut h, "Free");
    assert!(has(&h, "Free, version 1.1.0, 1.2.0 available"));
    assert!(has(&h, "Update: Herd"));
    assert!(has(&h, "Remove: Herd"));
}

#[test]
fn addon_open_shows_its_running_sheet_or_why_it_did_not_start() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    e.on(
        Method::Post,
        "/api/plugins/start",
        reply!("start_fail.json"),
    );
    e.on(Method::Post, "/api/plugins/start", reply!("start_ok.json"));
    let mut h = rig(e, "lucid-dark", TALL);
    press(&mut h, "Free");
    press(&mut h, "Open: Herd");
    assert!(has(&h, "Herd did not start: port 47811 is busy"));
    press(&mut h, "Open: Herd");
    assert!(has(&h, "Herd is running"));
    assert!(
        h.query_by_label_contains("Use it from any terminal:")
            .is_some()
    );
    for s in catalog::FREE_PLUGINS.iter().flat_map(|p| p.how_to) {
        assert!(
            has(&h, s.command) && has(&h, s.what),
            "how-to {}",
            s.command
        );
    }
    assert_eq!(
        last_toast(&h).title,
        TABS_TITLE,
        "its page needs a Preview tab"
    );
    h.query_all_by_label("Close").last().expect("Close").click();
    h.run();
    assert!(!has(&h, "Herd is running"));
}

#[test]
fn addon_remove_sheet_uninstalls_keeping_data_unless_ticked() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    e.on(
        Method::Post,
        "/api/plugins/uninstall",
        reply!("uninstall_ok.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    press(&mut h, "Free");
    press(&mut h, "Remove: Herd");
    assert!(has(&h, "Remove Herd?"));
    assert!(has(
        &h,
        "It stops if it is running, and its files are deleted from this machine."
    ));
    press(&mut h, "Remove");
    assert_eq!(
        e.posts_to("/api/plugins/uninstall"),
        [r#"{"id":"herd","keepData":true}"#]
    );
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Herd was removed", "Its data folder was kept.")
    );
    press(&mut h, "Remove: Herd");
    press(&mut h, "Also delete its data folder");
    press(&mut h, "Remove");
    assert_eq!(
        e.posts_to("/api/plugins/uninstall")[1],
        r#"{"id":"herd","keepData":false}"#
    );
    assert_eq!(last_toast(&h).desc, "Its data folder was deleted too.");
}

fn evidence_dir() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence")
}

fn evidence(row: &str, theme_id: &str, size: Vec2, tag: &str, setup: fn(&mut Harness<'_, Rig>)) {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_installed.json")),
        theme_id,
        size,
    );
    setup(&mut h);
    let report = audit_boxes(&collect_boxes(&h), MIN_GAP);
    assert!(report.is_clean(), "{row} {tag}: {report:?}");
    h.snapshot_options(
        format!("{row}-after-{tag}"),
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
}

fn premium(_: &mut Harness<'_, Rig>) {}

fn free(h: &mut Harness<'_, Rig>) {
    press(h, "Free");
}

#[test]
fn evidence_premium_dark_wide() {
    evidence(
        "PLUGINS-030",
        "lucid-dark",
        WIDE,
        "lucid-dark-wide",
        premium,
    );
}

#[test]
fn evidence_premium_dark_narrow() {
    evidence(
        "PLUGINS-030",
        "lucid-dark",
        NARROW,
        "lucid-dark-narrow",
        premium,
    );
}

#[test]
fn evidence_premium_light_wide() {
    evidence(
        "PLUGINS-030",
        "lucid-light",
        WIDE,
        "lucid-light-wide",
        premium,
    );
}

#[test]
fn evidence_premium_light_narrow() {
    evidence(
        "PLUGINS-030",
        "lucid-light",
        NARROW,
        "lucid-light-narrow",
        premium,
    );
}

#[test]
fn evidence_free_dark_wide() {
    evidence("PLUGINS-098", "lucid-dark", WIDE, "lucid-dark-wide", free);
}

#[test]
fn evidence_free_dark_narrow() {
    evidence(
        "PLUGINS-098",
        "lucid-dark",
        NARROW,
        "lucid-dark-narrow",
        free,
    );
}

#[test]
fn evidence_free_light_wide() {
    evidence("PLUGINS-098", "lucid-light", WIDE, "lucid-light-wide", free);
}

#[test]
fn evidence_free_light_narrow() {
    evidence(
        "PLUGINS-098",
        "lucid-light",
        NARROW,
        "lucid-light-narrow",
        free,
    );
}

/// The signed-out action of a premium card with nothing installed, as the drawer decides it.
fn signed_out_label(p: &catalog::PremiumPlugin) -> String {
    catalog::card_action_label(&catalog::decide_card_action(
        p,
        &catalog::CardFacts {
            signed_in: false,
            entitlement: None,
            sponsor: None,
            gov: catalog::GovAccessStatus::None,
            installed_version: None,
            busy: false,
            now_iso: "",
        },
    ))
}

/// PLUGINS-147 to 249: every catalog card draws, found by its name, with its name, its kicker
/// (premium) or description (free), and its signed-out action; no price anywhere.
/// Replaces the search text (select all, then type).
fn set_search(h: &mut Harness<'_, Rig>, q: &str) {
    h.get_by_label("Search plugins").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run();
    h.get_by_label("Search plugins").type_text(q);
    h.run();
}

#[test]
fn every_catalog_card_draws_with_its_action() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    for p in catalog::PREMIUM_PLUGINS {
        set_search(&mut h, p.name);
        assert!(has(&h, p.name), "name {}", p.id);
        assert!(has(&h, p.kicker), "kicker {}", p.id);
        let label = signed_out_label(p);
        assert!(
            has(&h, &format!("{label}: {}", p.name)),
            "action {label} {}",
            p.id
        );
        assert!(
            h.query_by_label_contains("$").is_none(),
            "no price {}",
            p.id
        );
    }
    h.state_mut().drawer.open_tab(DrawerTab::Free);
    h.run();
    for p in catalog::FREE_PLUGINS {
        set_search(&mut h, p.name);
        assert!(has(&h, p.name), "name {}", p.id);
        assert!(has(&h, p.desc), "desc {}", p.id);
        if p.status == catalog::FreeStatus::AddOn {
            let label = catalog::addon_action_label(&catalog::AddonAction::Install {
                version: "1.2.0".to_owned(),
            });
            assert!(has(&h, &format!("{label}: {}", p.name)), "add-on {}", p.id);
        } else if p.repo.is_some() {
            assert!(
                has(&h, &format!("View project: {}", p.name)),
                "repo {}",
                p.id
            );
        } else {
            assert!(has(&h, "In LUCID now"), "built in {}", p.id);
        }
        assert!(
            h.query_by_label_contains("$").is_none(),
            "no price {}",
            p.id
        );
    }
}

#[test]
fn an_automatic_restore_reports_while_premium_is_on_screen() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    let health = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/lucid-ui/skills_plugins/installed/health_broken.json"
    ));
    e.on(Method::Get, "/api/plugins/health", health);
    e.on(Method::Post, "/api/plugins/restore", health);
    let mut h = rig(e, "lucid-dark", TALL);
    h.run();
    assert_eq!(h.state().drawer.tab(), DrawerTab::Premium);
    assert!(
        h.state()
            .toasts
            .iter()
            .any(|t| t.title == "1 purchased item needs restoring"),
        "restore toast without the Installed tab: {:?}",
        h.state()
            .toasts
            .iter()
            .map(|t| &t.title)
            .collect::<Vec<_>>()
    );
    assert!(
        h.state()
            .toasts
            .iter()
            .any(|t| t.title == "1 item could not be restored"),
        "not-in-store toast without the Installed tab"
    );
}

#[test]
fn addon_stays_busy_until_the_list_lands() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    e.on(
        Method::Post,
        "/api/plugins/install-offered",
        reply!("install_ok.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    press(&mut h, "Free");
    e.hold();
    press(&mut h, "Install: Herd");
    // The install answers; the list it triggers is held.
    e.release();
    e.hold();
    h.run();
    h.run();
    assert!(
        h.get_by_label("Installing: Herd")
            .accesskit_node()
            .is_disabled(),
        "still busy while the list is out"
    );
    h.get_by_label("Installing: Herd").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/plugins/install-offered").len(),
        1,
        "no second post"
    );
    e.set(Method::Get, "/api/plugins", reply!("list_installed.json"));
    e.release();
    h.run();
    assert!(has(&h, "Open: Herd"), "the list landed");
}

#[test]
fn premium_sections_in_order_and_the_lede_links_the_license() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    let y = |h: &Harness<'_, Rig>, l: &str| h.get_by_label(l).rect().min.y;
    let ys = [
        y(&h, "Lucid Agent World Packs"),
        y(&h, "Lucid Agent Worlds"),
        y(&h, "Civilian"),
        y(&h, "Government"),
    ];
    assert!(
        ys.windows(2).all(|w| w[0] < w[1]),
        "packs, worlds, civilian, government: {ys:?}"
    );
    assert!(
        h.query_by_label_contains(
            "Lucid Agent World Packs and Lucid Agent Worlds for the Visualize view"
        )
        .is_some()
    );
    // The link wraps across two lines in the lede, so press it through accesskit.
    h.get_by_label(catalog::PLUGIN_LICENSE_NAME)
        .click_accesskit();
    h.run();
    assert_eq!(h.state().external, [PLUGIN_LICENSE_URL]);
}

#[test]
fn request_a_quote_opens_the_quote_page() {
    let mut h = rig(
        FakeEngine::with_list(reply!("list_offered.json")),
        "lucid-dark",
        TALL,
    );
    search(&mut h, "meeting hub");
    press(&mut h, "Request a quote: LUCID Meeting Hub");
    assert_eq!(
        h.state().external,
        ["https://meetinghub.lucid-agents.com/#insider"]
    );
    assert!(h.state().toasts.is_empty(), "a plain link, no store toast");
}

#[test]
fn a_private_copy_under_a_store_id_is_not_the_purchase() {
    let list = reply!("list_installed.json").replace(
        r#""id":"quantum-cloak","name":"Quantum Cloak","version":"1.0.0","kind":"web","tier":"premium","section":"government","state":"stopped","license":"LUCID-Premium-Plugin-1.0","hasMcp":true,"source":"catalog""#,
        r#""id":"quantum-cloak","name":"Quantum Cloak","version":"1.0.0","kind":"web","tier":"premium","section":"government","state":"stopped","license":"LUCID-Premium-Plugin-1.0","hasMcp":true,"source":"private""#,
    );
    assert!(
        list.contains(r#""source":"private","signed":true},{"id":"world-utah""#),
        "fixture edited"
    );
    let mut h = rig(FakeEngine::with_list(&list), "lucid-dark", TALL);
    search(&mut h, "quantum");
    assert!(has(&h, "Sign in to buy: Quantum Cloak"), "not Open");
    assert!(
        has(&h, "License terms: Quantum Cloak"),
        "not installed for the store"
    );
}

#[test]
fn addon_shows_installing_while_it_installs() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    e.on(
        Method::Post,
        "/api/plugins/install-offered",
        reply!("install_ok.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    press(&mut h, "Free");
    e.hold();
    press(&mut h, "Install: Herd");
    assert!(
        h.get_by_label("Installing: Herd")
            .accesskit_node()
            .is_disabled()
    );
    assert!(has(
        &h,
        "Checking the signature, checksums, and security scan."
    ));
    e.release();
    h.run();
    h.run();
    assert!(!has(&h, "Installing: Herd"));
}

#[test]
fn remove_checks_again_that_the_plugin_is_still_private() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.state_mut().drawer.close();
    h.run();
    // The reopen's list is held back and will say the id now belongs to the store.
    e.set(
        Method::Get,
        "/api/plugins",
        &reply!("list_installed.json").replace(r#""source":"private""#, r#""source":"catalog""#),
    );
    e.hold();
    h.state_mut().drawer.open();
    h.run();
    press(&mut h, "Free");
    press(&mut h, "Remove: Herd");
    e.release();
    h.run();
    press(&mut h, "Remove");
    assert_eq!(e.posts_to("/api/plugins/uninstall"), Vec::<String>::new());
}

#[test]
fn a_late_answer_opens_no_sheet_in_a_reopened_drawer() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    e.on(
        Method::Get,
        "/api/plugins/license?id=quantum-cloak",
        r#"{"ok":true,"data":{"ok":true,"version":"1.0.0","text":"LATE TERMS"}}"#,
    );
    e.on(Method::Post, "/api/plugins/start", reply!("start_ok.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    e.hold();
    press(&mut h, "License: Quantum Cloak");
    press(&mut h, "Free");
    press(&mut h, "Open: Herd");
    h.state_mut().drawer.close();
    h.run();
    h.state_mut().drawer.open();
    h.run();
    e.release();
    h.run();
    assert!(!has(&h, "LATE TERMS"), "no license sheet");
    assert!(!has(&h, "Herd is running"), "no add-on sheet");
    assert_eq!(
        h.state().external,
        Vec::<String>::new(),
        "no browser tab either"
    );
}

#[test]
fn the_running_sheet_does_not_claim_a_preview_tab() {
    let e = FakeEngine::with_list(reply!("list_installed.json"));
    e.on(Method::Post, "/api/plugins/start", reply!("start_ok.json"));
    let mut h = rig(e, "lucid-dark", TALL);
    press(&mut h, "Free");
    press(&mut h, "Open: Herd");
    assert!(has(&h, "Herd is running"));
    assert!(h.query_by_label_contains("Preview tab.").is_none());
}

const UNSIGNED: &str = r#"{"ok":true,"data":{"ok":true,"id":"acme-notes","name":"Acme Notes","version":"2.0.0","publisher":"Acme","kind":"web","permissions":["network:internet","fs:plugin-data"],"hasMcp":true,"signed":false,"sha256":"abc123","replaces":"1.0.0"}}"#;

/// The Installed tab with a picked file waiting in the fake picker.
fn picking(e: FakeEngine) -> Harness<'static, Rig> {
    let mut h = rig(e, "lucid-dark", TALL);
    press(&mut h, "Installed");
    h.state_mut().picks.push_back(FileDialogResult::Picked(
        "/tmp/a \"b\"/notes.lplugin.zip".into(),
    ));
    press(&mut h, "Install from file");
    h.run();
    h
}

#[test]
fn an_unsigned_package_installs_only_after_the_box_is_ticked() {
    let e = FakeEngine::with_list(reply!("list_offered.json"));
    e.on(Method::Post, "/api/plugins/inspect-file", UNSIGNED);
    e.on(
        Method::Post,
        "/api/plugins/install-file",
        r#"{"ok":true,"data":{"ok":true,"id":"acme-notes","version":"2.0.0","signed":false}}"#,
    );
    let mut h = picking(e.clone());
    assert!(matches!(
        h.state().picked.as_slice(),
        [FileDialog::PickFile { title, .. }] if title == "Choose a LUCID plugin package (.lplugin.zip)"
    ));
    assert_eq!(
        e.posts_to("/api/plugins/inspect-file"),
        [r#"{"path":"/tmp/a \"b\"/notes.lplugin.zip"}"#]
    );
    for text in [
        "Install Acme Notes 2.0.0",
        "This plugin is not signed.",
        "Plugin id: acme-notes",
        "Publisher: Acme (not verified)",
        "Web app, adds tools the agent can call while it runs",
        "Replaces the installed version 1.0.0; its data folder is kept.",
        "Reach the internet",
        "Keep its own data folder",
    ] {
        assert!(has(&h, text), "{text:?} shows");
    }
    press(&mut h, "Install");
    assert_eq!(
        e.posts_to("/api/plugins/install-file"),
        Vec::<String>::new()
    );
    press(
        &mut h,
        "I understand this plugin is unsigned and want to install it.",
    );
    press(&mut h, "Install");
    assert_eq!(
        e.posts_to("/api/plugins/install-file"),
        [r#"{"path":"/tmp/a \"b\"/notes.lplugin.zip","sha256":"abc123","acceptUnsigned":true}"#]
    );
    assert_eq!(last_toast(&h).title, "Acme Notes is installed");
}

#[test]
fn a_refused_or_unanswered_check_opens_no_sheet() {
    for (reply, title) in [
        (
            Some(r#"{"ok":true,"data":{"ok":false,"gate":"signature","reason":"bad signature"}}"#),
            "This plugin cannot be installed",
        ),
        // No `signed` fact: not an answer the sheet can be built from.
        (
            Some(
                r#"{"ok":true,"data":{"ok":true,"id":"x","name":"X","version":"1","permissions":[],"sha256":"a"}}"#,
            ),
            "The plugin was not checked",
        ),
        (None, "The plugin was not checked"),
    ] {
        let e = FakeEngine::with_list(reply!("list_offered.json"));
        if let Some(r) = reply {
            e.on(Method::Post, "/api/plugins/inspect-file", r);
        }
        let h = picking(e.clone());
        assert_eq!(last_toast(&h).title, title);
        assert!(!has(&h, "Install"), "no review sheet for {reply:?}");
        assert_eq!(
            e.posts_to("/api/plugins/install-file"),
            Vec::<String>::new()
        );
    }
}

#[test]
fn a_list_that_does_not_come_is_not_an_empty_list() {
    let e = FakeEngine::default();
    let mut h = rig(e, "lucid-dark", TALL);
    press(&mut h, "Installed");
    assert!(has(
        &h,
        "Could not read the installed plugins. The install service did not answer."
    ));
    assert!(!has(&h, "No plugins are installed yet."));
}
