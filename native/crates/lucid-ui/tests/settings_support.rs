// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Shared helpers for the Settings card tests, pulled in with
//! `#[path = "settings_support.rs"] mod support;`. Also built as its own (empty) test target.

#![allow(dead_code, reason = "each test file uses a different part")]

use std::cell::RefCell;

use egui::accesskit::Role;
use egui::{Pos2, Vec2};
use egui_kittest::kittest::{By, Queryable};
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::settings::nav::SettingsLayout;
use lucid_ui::areas::settings::{SettingsArea, drawn_cards};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method, Requests,
};
use lucid_ui::shell::Shell;
use lucid_ui_kit::audit::{audit_harness, report_card};
use lucid_ui_kit::theme::Palette;

/// The window layout at the default 860 px window height.
pub(crate) const WIDE: Vec2 = Vec2::new(1100.0, 860.0);
/// The side panel's width at the 600 px minimum window height.
pub(crate) const NARROW: Vec2 = Vec2::new(560.0, 600.0);

/// An engine that answers from fixtures, synchronously, and records every call.
#[derive(Debug, Default)]
pub(crate) struct FakeEngine {
    /// `(method, path)` to reply body; a missing route fails like a 404.
    pub(crate) routes: Vec<(Method, String, Result<String, EngineError>)>,
    /// Every call made, in order.
    pub(crate) calls: RefCell<Vec<EngineCall>>,
    /// `(method, path)` that are recorded and never answered, as a call still under way.
    pub(crate) silent: Vec<(Method, String)>,
    /// `(method, path)` answered only by [`FakeEngine::release`].
    pub(crate) held: Vec<(Method, String)>,
    parked: RefCell<Parked>,
}

/// Replies waiting for [`FakeEngine::release`].
#[derive(Default)]
struct Parked(Vec<(EngineReply, Result<String, EngineError>)>);

impl std::fmt::Debug for Parked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Parked({})", self.0.len())
    }
}

impl FakeEngine {
    /// Replies `body` to `GET path`.
    #[must_use]
    pub(crate) fn get(mut self, path: &str, body: &str) -> Self {
        self.routes
            .push((Method::Get, path.to_owned(), Ok(body.to_owned())));
        self
    }

    /// Replies `body` to `POST path`.
    #[must_use]
    pub(crate) fn post(mut self, path: &str, body: &str) -> Self {
        self.routes
            .push((Method::Post, path.to_owned(), Ok(body.to_owned())));
        self
    }

    /// Replies with an error to `method path`.
    #[must_use]
    pub(crate) fn fail(mut self, method: Method, path: &str, why: &str) -> Self {
        self.routes.push((
            method,
            path.to_owned(),
            Err(EngineError::Failed(why.to_owned())),
        ));
        self
    }

    /// Never answers `method path`.
    #[must_use]
    pub(crate) fn silent(mut self, method: Method, path: &str) -> Self {
        self.silent.push((method, path.to_owned()));
        self
    }

    /// Keeps the answer to `method path` until [`FakeEngine::release`].
    pub(crate) fn hold(&mut self, method: Method, path: &str) {
        self.held.push((method, path.to_owned()));
    }

    /// [`FakeEngine::hold`] while building the engine.
    #[must_use]
    pub(crate) fn holding(mut self, method: Method, path: &str) -> Self {
        self.hold(method, path);
        self
    }

    /// How many held calls wait for [`FakeEngine::release`].
    pub(crate) fn waiting(&self) -> usize {
        self.parked.borrow().0.len()
    }

    /// Answers every held call, oldest first.
    pub(crate) fn release(&self) {
        let parked = std::mem::take(&mut self.parked.borrow_mut().0);
        assert!(!parked.is_empty(), "nothing was held");
        for (reply, r) in parked {
            reply(r);
        }
    }

    /// The calls made to `path`, in order.
    pub(crate) fn calls_to(&self, path: &str) -> Vec<EngineCall> {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.path == path)
            .cloned()
            .collect()
    }
}

impl Engine for FakeEngine {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let r = self
            .routes
            .iter()
            .rev()
            .find(|(m, p, _)| *m == call.method && *p == call.path)
            .map_or_else(
                || match call.path.as_str() {
                    // Unless a test says otherwise, no policy manages this computer.
                    "/api/managed" => Ok(r#"{"ok":true,"data":{"managed":false}}"#.to_owned()),
                    path => Err(EngineError::Failed(format!("no route {path}"))),
                },
                |(_, _, r)| r.clone(),
            );
        let listed = |list: &[(Method, String)]| {
            list.iter()
                .any(|(m, p)| *m == call.method && *p == call.path)
        };
        let (silent, held) = (listed(&self.silent), listed(&self.held));
        self.calls.borrow_mut().push(call);
        if held {
            self.parked.borrow_mut().0.push((reply, r));
        } else if !silent {
            reply(r);
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// The harness state: the area, its theme, the shell request queue and the engine.
pub(crate) struct St {
    /// The Settings area under test.
    pub(crate) area: SettingsArea,
    /// Theme.
    pub(crate) palette: &'static Palette,
    /// What the area asked of the shell.
    pub(crate) requests: Requests,
    /// The fake engine.
    pub(crate) engine: FakeEngine,
    /// Skip drawing the area, as the shell does while the overlay is closed.
    pub(crate) closed: bool,
    /// The UI preferences, as they stay on disk over a restart.
    pub(crate) prefs: MemPrefs,
    /// Frames in which the area left an Escape for the shell's overlay, which closes on it.
    pub(crate) escapes_left: usize,
}

/// A harness drawing the area like the shell's overlay does.
pub(crate) fn harness(
    palette: &'static Palette,
    size: Vec2,
    engine: FakeEngine,
    setup: impl FnOnce(&mut SettingsArea),
) -> Harness<'static, St> {
    harness_at(palette, size, engine, 0.25, setup)
}

/// [`harness`] with `dt` seconds between frames: egui sees a double click only when frames are short.
pub(crate) fn harness_at(
    palette: &'static Palette,
    size: Vec2,
    engine: FakeEngine,
    dt: f32,
    setup: impl FnOnce(&mut SettingsArea),
) -> Harness<'static, St> {
    harness_kept(palette, size, engine, dt, MemPrefs::default(), setup)
}

/// [`harness_at`] over the preferences an earlier run kept.
pub(crate) fn harness_kept(
    palette: &'static Palette,
    size: Vec2,
    engine: FakeEngine,
    dt: f32,
    prefs: MemPrefs,
    setup: impl FnOnce(&mut SettingsArea),
) -> Harness<'static, St> {
    let mut area = SettingsArea::default();
    setup(&mut area);
    let st = St {
        area,
        palette,
        requests: Requests::default(),
        engine,
        closed: false,
        prefs,
        escapes_left: 0,
    };
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(dt)
        .with_max_steps(if dt < 0.1 { 60 } else { 4 })
        .build_ui_state(
            |ui, st: &mut St| {
                if !lucid_ui_kit::look::enabled(ui.ctx()) {
                    lucid_ui_kit::look::enable(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                lucid_ui_kit::theme::apply(ui.ctx(), st.palette);
                let time = ui.input(|i| i.time);
                let ctx = AreaCtx::new(st.palette, &st.requests, &st.engine)
                    .with_time(time)
                    .with_prefs(&st.prefs);
                st.area.background(&ctx);
                if st.closed {
                    return;
                }
                st.area.ui(ui, &ctx);
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    st.escapes_left += 1;
                }
            },
            st,
        );
    h.run();
    h
}

/// Runs the kit's box audit over the last frame, cards included; panics with the report.
pub(crate) fn audit(h: &Harness<'_, St>, name: &str) {
    for (n, rect, collapsed) in drawn_cards(&h.ctx) {
        report_card(&h.ctx, &n, rect, "set-cat", collapsed);
    }
    let report = audit_harness(h);
    assert!(report.is_clean(), "{name}: {report:?}");
}

/// Audits only the card titled `title` and what lies inside it. For a card reached by the deep
/// link's scroll: headers scrolled off the top keep accessibility boxes that would overlap the
/// header row, so a whole-frame audit cannot run there (the frame itself is audited unscrolled in
/// `settings_frame.rs`).
pub(crate) fn audit_card(h: &Harness<'_, St>, title: &str, name: &str) {
    let want = format!("card \"{title}\"");
    let cards = drawn_cards(&h.ctx);
    let (_, card, _) = cards
        .iter()
        .find(|(n, _, _)| *n == want)
        .unwrap_or_else(|| panic!("{name}: no card {want} drawn"));
    let all = lucid_ui_kit::audit::collect_boxes(h);
    let inside = |i: usize| card.contains_rect(all[i].rect) && all[i].rect != *card;
    // `parent` is an index into the list, so it follows the boxes that are dropped.
    let kept: Vec<usize> = (0..all.len()).filter(|&i| inside(i)).collect();
    let boxes: Vec<_> = kept
        .iter()
        .map(|&i| {
            let mut b = all[i].clone();
            let mut at = b.parent;
            while let Some(p) = at.filter(|&p| !inside(p)) {
                at = all[p].parent;
            }
            b.parent = at.and_then(|p| kept.binary_search(&p).ok());
            b
        })
        .collect();
    let report = lucid_ui_kit::audit::audit_boxes(&boxes, lucid_ui_kit::audit::MIN_GAP);
    assert!(report.is_clean(), "{name}: {report:?}");
}

/// Deep-links to a card (scrolls it to the top), audits that card alone and snapshots the frame.
pub(crate) fn evidence_card(h: &mut Harness<'_, St>, title: &str, name: &str) {
    audit_card(h, title, name);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

/// Saves the frame as `<dir>/<name>.png` when `LUCID_SHOTS` names a directory.
pub(crate) fn shot(h: &mut Harness<'_, St>, name: &str) {
    if let Ok(dir) = std::env::var("LUCID_SHOTS") {
        let png = h.render().expect("render");
        png.save(format!("{dir}/{name}.png")).expect("save");
    }
}

/// The window sizes a changed surface is checked at.
pub(crate) const SIZES: [Vec2; 4] = [
    Vec2::new(940.0, 600.0),
    Vec2::new(1320.0, 860.0),
    Vec2::new(1920.0, 1080.0),
    Vec2::new(2560.0, 1440.0),
];

/// A primary press and release at `pos`, as a mouse sends them.
pub(crate) fn real_click<S>(h: &mut Harness<'_, S>, pos: Pos2) {
    h.hover_at(pos);
    h.run_steps(1);
    h.drag_at(pos);
    h.run_steps(1);
    h.drop_at(pos);
    h.run_steps(8);
}

/// Real wheel turns until the node reading `label` lies inside the window, then a real click on
/// its center. `over` is where the wheel turns for a list; a tab strip is turned on its own row.
pub(crate) fn scroll_and_click<S>(h: &mut Harness<'_, S>, over: Pos2, label: &str) {
    let window = h.ctx.content_rect().shrink2(egui::vec2(24.0, 24.0));
    for _ in 0..40 {
        let at = h.get_by_label(label).rect();
        if window.contains_rect(at) {
            return real_click(h, at.center());
        }
        let (pos, delta) = if at.right() > window.right() {
            // The side panel is on the right, so its strip is turned near that edge.
            (
                Pos2::new(window.right() - 100.0, at.center().y),
                egui::vec2(-120.0, 0.0),
            )
        } else {
            (over, egui::vec2(0.0, -120.0))
        };
        h.hover_at(pos);
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(8);
    }
    let at = h.get_by_label(label).rect();
    panic!("{label} never came into view: {at:?} in {window:?}");
}

/// A shell on `engine`, its Settings opened by a real click on the rail.
pub(crate) fn shell_settings(
    engine: FakeEngine,
    theme: &str,
    size: Vec2,
) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .with_step_dt(0.05)
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(20);
    // Start toasts lie over the right edge: put them away as a user would.
    loop {
        let close = h.query_all_by_label("Close").next().map(|n| n.rect());
        let Some(close) = close else { break };
        real_click(&mut h, close.center());
    }
    let rail = h.get_by_role_and_label(Role::Button, "Settings").rect();
    real_click(&mut h, rail.center());
    assert_eq!(
        h.state().nav().overlay(),
        Some(AreaId::Settings),
        "Settings is open"
    );
    h
}

/// Esc closes Settings. Opened again from the keyboard alone, focus goes into it, and Esc puts it
/// back on the rail button. (After a mouse press the shell has no focused opener to give it to.)
pub(crate) fn esc_returns_to_the_rail(h: &mut Harness<'_, Shell>) {
    let rail = |h: &Harness<'_, Shell>| {
        h.get_by_role_and_label(Role::Button, "Settings")
            .is_focused()
    };
    h.key_press(egui::Key::Escape);
    h.run_steps(8);
    assert_eq!(h.state().nav().overlay(), None, "Esc closed Settings");
    let mut tabs = 0;
    while !rail(h) {
        assert!(tabs < 200, "Tab never reaches the rail's Settings");
        h.key_press(egui::Key::Tab);
        h.run_steps(2);
        tabs += 1;
    }
    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    assert_eq!(
        h.state().nav().overlay(),
        Some(AreaId::Settings),
        "Settings is open"
    );
    assert!(!rail(h), "focus went into Settings");
    h.key_press(egui::Key::Escape);
    h.run_steps(8);
    assert_eq!(h.state().nav().overlay(), None, "Esc closed Settings");
    assert!(rail(h), "focus came back");
}

/// Nothing lies over the node reading `part`: its center belongs to the Settings layer.
pub(crate) fn uncovered(h: &Harness<'_, Shell>, part: &str) {
    let at = h.get_by_label_contains(part).rect();
    assert!(h.ctx.content_rect().contains_rect(at), "{part}: {at:?}");
    let title = h
        .get_by_role_and_label(Role::Label, "Settings")
        .rect()
        .center();
    assert_eq!(
        h.ctx.layer_id_at(at.center()),
        h.ctx.layer_id_at(title),
        "{part}"
    );
}

/// Audits and snapshots the frame into `docs/parity/evidence/<name>.png`.
pub(crate) fn evidence(h: &mut Harness<'_, St>, name: &str) {
    audit(h, name);
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(out));
}

/// Opens one card in its category without the deep link's scroll (a scrolled-off header keeps an
/// accessibility box the audit would count).
pub(crate) fn show_card(a: &mut SettingsArea, cat: &str, sec: &str) {
    a.show_category(cat);
    if !a.is_open(sec) {
        a.toggle(sec);
    }
}

/// Sets the side-panel layout.
pub(crate) fn panel(a: &mut SettingsArea) {
    a.set_layout(SettingsLayout::Panel);
}

/// Reads a fixture under `native/fixtures/lucid-ui/settings/`.
pub(crate) fn fixture(name: &str) -> String {
    let p = format!(
        "{}/../../fixtures/lucid-ui/settings/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// The buttons that say `verb`, alone or before the name of their entry ("Remove Linear").
pub(crate) fn saying(verb: &'static str) -> By<'static> {
    By::new().role(Role::Button).predicate(move |n| {
        let label = n.label().unwrap_or_default();
        label
            .strip_prefix(verb)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}
