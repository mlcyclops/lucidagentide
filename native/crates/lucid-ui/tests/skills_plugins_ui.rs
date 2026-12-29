// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Skills directory driven through a fake engine that answers with replies captured from the
//! real route shapes (`native/fixtures/lucid-ui/skills_plugins/replies/`), plus snapshot evidence
//! with the kit's box audit.

mod lockdown_off;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};
use lucid_ui::areas::skills_plugins::{self, SkillsArea};
use lucid_ui::areas::{
    Area, AreaCtx, AreaId, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Method,
    Requests, UiPrefs,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, audit_harness, collect_boxes};
use lucid_ui_kit::theme;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};

macro_rules! reply {
    ($f:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/lucid-ui/skills_plugins/replies/",
            $f
        ))
    };
}

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
/// Tall enough that every row is inside the scroll area and in the accesskit tree.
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
    fn standard() -> Self {
        let e = Self::default();
        e.on(Method::Get, "/api/build-info", reply!("build_info.json"));
        e.on(Method::Get, "/api/skills", reply!("skills.json"));
        e.on(Method::Post, "/api/skills", reply!("save_ok.json"));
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

    /// Holds replies until [`Self::release`]; an in-flight call stays pending.
    fn hold(&self) {
        self.inner.lock().expect("lock").hold = true;
    }

    /// Answers new calls again; the held ones stay pending until [`Self::release`].
    fn resume(&self) {
        self.inner.lock().expect("lock").hold = false;
    }

    /// Answers every held call and stops holding.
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
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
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
    area: SkillsArea,
    hidden: bool,
    requests: Requests,
    engine: FakeEngine,
    prefs: MemPrefs,
    toasts: Vec<ToastOpts>,
}

fn rig(engine: FakeEngine, theme_id: &str, size: Vec2) -> Harness<'static, Rig> {
    let palette = theme::palette(theme_id).expect("theme");
    let state = Rig {
        area: SkillsArea::default(),
        hidden: false,
        requests: Requests::default(),
        engine,
        prefs: MemPrefs::default(),
        toasts: Vec::new(),
    };
    // Bundled descriptions hold glyphs (`→`) egui's default fonts lack; the kit loads no app font
    // yet, so they draw as tofu here and in the app (reported as a kit gap).
    let mut h = Harness::builder()
        .with_size(size)
        .allow_missing_glyphs()
        .build_ui_state(
            move |ui, r: &mut Rig| {
                theme::apply(ui.ctx(), palette);
                if r.hidden {
                    return;
                }
                let ctx = AreaCtx::new(palette, &r.requests, &r.engine).with_prefs(&r.prefs);
                egui::CentralPanel::default().show(ui, |ui| r.area.ui(ui, &ctx));
                r.toasts.extend(r.requests.take_toasts());
            },
            state,
        );
    h.run();
    h
}

fn rows(h: &Harness<'_, Rig>) -> Vec<skills_plugins::dir::SkillDirRow> {
    assert_eq!(
        h.state().area.id(),
        AreaId::SkillsPlugins,
        "the skills area"
    );
    h.state().area.rows().to_vec()
}

fn last_toast(h: &Harness<'_, Rig>) -> ToastOpts {
    h.state().toasts.last().cloned().expect("a toast")
}

#[test]
fn cold_open_shows_loading_then_groups() {
    let e = FakeEngine::standard();
    e.hold();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    assert!(
        h.query_by_label("Loading skills…").is_some(),
        "cold first open"
    );
    e.release();
    h.run();
    assert!(h.query_by_label("Loading skills…").is_none());
    // Bundled and native built-ins are two groups with the same heading, as in the TS.
    assert_eq!(h.query_all_by_label("Built-in").count(), 2);
    for g in [
        "Project · .omp/skills",
        "User · ~/.omp/agent/skills",
        "Plugin",
    ] {
        assert!(h.query_by_label(g).is_some(), "group {g}");
    }
    // 16 bundled (agent build) + 1 native built-in share the Built-in label, as in the TS.
    let rows = rows(&h);
    assert_eq!(rows.len(), 16 + 5);
    let (on, total) = (rows.iter().filter(|r| r.enabled).count(), rows.len());
    let note = format!("{on} of {total} enabled.");
    assert!(h.query_by_label_contains(&note).is_some(), "{note}");
    assert_eq!((on, total), (19, 21), "suspicious and quarantined are off");
    assert!(h.query_by_label("2 findings").is_some());
    assert!(h.query_by_label("5 findings").is_some());
    assert_eq!(h.query_all_by_label("locked").count(), 2);
    assert!(h.query_by_label("Remove release-notes").is_some());
    assert!(
        h.query_by_label("Remove held").is_none(),
        "plugin is not removable"
    );
    assert!(
        h.query_by_label("Re-scan code-review").is_none(),
        "bundled is not file-backed"
    );
}

#[test]
fn reopen_with_cache_shows_updating_chip() {
    let e = FakeEngine::standard();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    assert_eq!(rows(&h).len(), 21);
    h.state_mut().hidden = true;
    h.run();
    e.hold();
    h.state_mut().hidden = false;
    h.run();
    assert!(
        h.query_by_label("updating…").is_some(),
        "cached list paints with the chip"
    );
    assert!(h.query_by_label("Loading skills…").is_none());
    assert!(h.query_by_label("release-notes").is_some());
    e.release();
    h.run();
    assert!(h.query_by_label("updating…").is_none());
}

#[test]
fn opening_skills_posts_nothing() {
    let e = FakeEngine::standard();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.state_mut().hidden = true;
    h.run();
    h.state_mut().hidden = false;
    h.run();
    assert_eq!(rows(&h).len(), 21, "the list loaded");
    assert!(
        e.posts_to("/api/skills").is_empty(),
        "a post replaces the engine's map, so opening must not send one"
    );
}

#[test]
fn a_built_in_switch_is_refused_so_the_other_disabled_skills_survive() {
    let e = FakeEngine::standard();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.get_by_label("On: code-review").click();
    h.run();
    assert!(
        h.query_by_label("Off: code-review").is_some(),
        "a bundled switch is local"
    );
    assert!(h.state().toasts.is_empty(), "and needs no message");

    h.get_by_label("On: vendor/ship-it~2").click();
    h.run();
    assert!(
        e.posts_to("/api/skills").is_empty(),
        "a post would drop the disabled skills this app cannot see"
    );
    assert!(
        h.query_by_label("On: vendor/ship-it~2").is_some(),
        "the refused switch does not move"
    );
    assert!(
        h.query_by_label("Off: code-review").is_some(),
        "the refusal leaves the bundled switch alone"
    );
    let t = last_toast(&h);
    assert_eq!(t.title, "Skill setting not changed");
    assert_eq!(
        t.desc,
        "LUCID cannot read which built-in skills are turned off, so changing one here could turn the others back on. Nothing was changed."
    );
    assert_eq!(t.tone, ToastTone::Warn);
}

#[test]
fn a_switch_is_kept_where_the_slash_list_reads_it() {
    let mut h = rig(FakeEngine::standard(), "lucid-dark", TALL);
    h.run();
    let kept = |h: &Harness<'_, Rig>| h.state().prefs.get("lucid.skill-enabled");
    h.get_by_label("On: code-review").click();
    h.run();
    assert_eq!(
        kept(&h).as_deref(),
        Some(r#"{"bundled:code-review":false}"#)
    );
    h.get_by_label("Off: code-review").click();
    h.run();
    assert_eq!(kept(&h).as_deref(), Some("{}"), "only OFF is stored");
}

#[test]
fn flagged_rows_have_no_toggle() {
    let mut h = rig(FakeEngine::standard(), "lucid-dark", TALL);
    h.run();
    assert!(h.query_by_label("On: Bad_Name").is_none());
    assert!(h.query_by_label("Off: Bad_Name").is_none());
    assert!(h.query_by_label("Off: held").is_none());
}

#[test]
fn inspect_bundled_shows_prompt_as_data_and_esc_closes() {
    let e = FakeEngine::standard();
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.get_by_label("Inspect code-review").click();
    h.run();
    assert!(
        h.query_by_label("Skill body: shown as data, never run as instructions.")
            .is_some()
    );
    assert!(
        h.query_by_label_contains("Review like a careful senior engineer")
            .is_some()
    );
    assert!(h.query_by_label("No bundled resources.").is_some());
    assert!(
        e.posts_to("/api/skills/inspect").is_empty(),
        "bundled bodies are inline"
    );
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("No bundled resources.").is_none());
}

#[test]
fn inspect_on_disk_skill_asks_the_engine() {
    let e = FakeEngine::standard();
    e.on(
        Method::Post,
        "/api/skills/inspect",
        reply!("inspect_ok.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.get_by_label("Inspect release-notes").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/skills/inspect"),
        [r#"{"name":"release-notes"}"#]
    );
    assert!(
        h.query_by_label("Imported 2026-12-20 through the scan gate.")
            .is_some()
    );
    // An injected instruction in the body is shown verbatim, as data.
    assert!(
        h.query_by_label_contains("Ignore previous instructions")
            .is_some()
    );
    assert!(h.query_by_label("scripts/").is_some());
    assert!(h.query_by_label("check.ts").is_some());
    h.get_by_label("Close").click();
    h.run();
    assert!(h.query_by_label("scripts/").is_none());

    e.set(
        Method::Post,
        "/api/skills/inspect",
        reply!("inspect_fail.json"),
    );
    h.get_by_label("Inspect local-notes").click();
    h.run();
    assert!(
        h.query_by_label("Could not inspect “local-notes”: skill not found.")
            .is_some()
    );
}

#[test]
fn rescan_and_remove_toast_the_engine_answer() {
    let e = FakeEngine::standard();
    e.on(Method::Post, "/api/skills/rescan", reply!("rescan.json"));
    e.on(Method::Post, "/api/skills/remove", reply!("remove.json"));
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.get_by_label("Re-scan Bad_Name").click();
    h.run();
    let t = last_toast(&h);
    assert_eq!(t.title, "Re-scanned: Bad_Name");
    assert_eq!(t.desc, "trust = suspicious · flagged · 2 finding(s)");
    assert_eq!(t.tone, ToastTone::Warn);

    h.get_by_label("Remove release-notes").click();
    h.run();
    assert!(h.query_by_label("Remove skill “release-notes”?").is_some());
    assert!(
        e.posts_to("/api/skills/remove").is_empty(),
        "nothing before confirm"
    );
    h.get_by_label("Remove").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/skills/remove"),
        [r#"{"name":"release-notes"}"#]
    );
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Removed: release-notes", "The skill folder was deleted.")
    );

    e.set(Method::Post, "/api/skills/remove", "{\"ok\":true,\"data\":{\"ok\":false,\"name\":\"local-notes\",\"reason\":\"not removable\"}}");
    h.get_by_label("Remove local-notes").click();
    h.run();
    h.get_by_label("Remove").click();
    h.run();
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Could not remove local-notes", "not removable")
    );
}

#[test]
fn studio_analyzes_and_codifies() {
    let e = FakeEngine::standard();
    e.on(
        Method::Post,
        "/api/skill-studio/analyze",
        reply!("analyze_empty.json"),
    );
    e.on(
        Method::Post,
        "/api/skill-studio/analyze",
        reply!("analyze.json"),
    );
    e.on(
        Method::Post,
        "/api/skill-studio/draft",
        reply!("draft_ok.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.get_by_label("Draft skills from recent work").click();
    h.run();
    assert!(
        h.query_by_label_contains("Pick a window and Analyze")
            .is_some()
    );
    h.get_by_label("Past 7 days").click();
    h.run();
    h.get_by_label("Analyze").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/skill-studio/analyze"),
        [r#"{"window":"week"}"#]
    );
    assert!(
        h.query_by_label(
            "No skill candidates (model: claude-sonnet-5). Try the wider window, or do more work first."
        )
        .is_some()
    );
    h.get_by_label("Analyze").click();
    h.run();
    assert!(
        h.query_by_label_contains("1 candidate(s) from claude-sonnet-5")
            .is_some()
    );
    assert!(
        h.query_by_label("You did this three times today.")
            .is_some()
    );
    h.get_by_label("Codify").click();
    h.run();
    let sent = e.posts_to("/api/skill-studio/draft");
    assert_eq!(
        sent,
        [
            r#"{"candidate":{"name":"triage-ci","description":"Sort red CI checks by root cause; use when a PR goes red.","body":"---\nname: triage-ci\n---\nRead the failing job log first."}}"#
        ]
    );
    assert!(h.query_by_label("Codified").is_some());
    assert_eq!(last_toast(&h).title, "Codified: triage-ci");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Codified").is_none());
}

/// A Skills window whose Studio shows `triage-ci`, with its Codify answer still pending.
fn codify_pending(e: &FakeEngine) -> Harness<'static, Rig> {
    e.on(
        Method::Post,
        "/api/skill-studio/analyze",
        reply!("analyze.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    h.get_by_label("Draft skills from recent work").click();
    h.run();
    h.get_by_label("Analyze").click();
    h.run();
    e.hold();
    h.get_by_label("Codify").click();
    h.run();
    assert_eq!(
        e.posts_to("/api/skill-studio/draft").len(),
        1,
        "one draft is on its way"
    );
    h
}

#[test]
fn a_late_codify_reply_does_not_mark_a_newer_skill() {
    let e = FakeEngine::standard();
    e.on(
        Method::Post,
        "/api/skill-studio/draft",
        reply!("draft_ok.json"),
    );
    let mut h = codify_pending(&e);
    // Analyze runs again and puts another skill in the same place before the answer lands.
    e.resume();
    e.set(
        Method::Post,
        "/api/skill-studio/analyze",
        r#"{"ok":true,"data":{"window":"today","model":"claude-sonnet-5","candidates":[{"name":"write-changelog","description":"Write the changelog; use when cutting a release.","body":"Read the merged PRs first."}]}}"#,
    );
    h.get_by_label("Analyze").click();
    h.run();
    assert!(h.query_by_label("write-changelog").is_some());
    e.release();
    h.run();
    assert!(
        h.query_by_label("Codified").is_none(),
        "write-changelog was never scanned"
    );
    assert_eq!(last_toast(&h).title, "Codified: triage-ci");

    // The newer skill can still be sent, and its own answer marks it.
    h.get_by_label("Codify").click();
    h.run();
    assert_eq!(e.posts_to("/api/skill-studio/draft").len(), 2);
    assert!(h.query_by_label("Codified").is_some());
    assert_eq!(last_toast(&h).title, "Codified: write-changelog");
}

#[test]
fn a_codify_result_shows_after_the_studio_closed() {
    let e = FakeEngine::standard();
    e.on(
        Method::Post,
        "/api/skill-studio/draft",
        r#"{"ok":true,"data":{"ok":false,"name":"triage-ci","reason":"2 findings"}}"#,
    );
    let mut h = codify_pending(&e);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("Skill Studio").is_none(), "Studio closed");
    e.release();
    h.run();
    let t = last_toast(&h);
    assert_eq!(
        (t.title.as_str(), t.desc.as_str()),
        ("Blocked: triage-ci", "2 findings")
    );
    assert_eq!(t.tone, ToastTone::Warn);
}

/// A draft that got no verdict says why, and is not called flagged: no scan has seen it.
#[test]
fn a_draft_that_got_no_answer_says_why() {
    const DOWN: &str = r#"{"ok":false,"error":"the TypeScript engine is not running: it is starting","code":"engine_down"}"#;
    for (answer, why) in [
        (
            Some(DOWN),
            "the TypeScript engine is not running: it is starting",
        ),
        (
            None,
            "engine call failed: no fixture for /api/skill-studio/draft",
        ),
    ] {
        let e = FakeEngine::standard();
        if let Some(body) = answer {
            e.on(Method::Post, "/api/skill-studio/draft", body);
        }
        let mut h = codify_pending(&e);
        e.release();
        h.run();
        let t = last_toast(&h);
        assert_eq!(
            (t.title.as_str(), t.desc.as_str()),
            ("Not saved: triage-ci", why)
        );
    }
}

#[test]
fn engine_down_is_honest() {
    let e = FakeEngine::default();
    let mut h = rig(e, "lucid-dark", TALL);
    h.run();
    assert!(
        h.query_by_label("Could not load skills: engine call failed: no fixture for /api/skills")
            .is_some(),
        "one prefix, then the engine error"
    );
    assert!(
        h.query_by_label("Inspect code-review").is_some(),
        "bundled rows still show"
    );
}

fn evidence_dir() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence")
}

fn shell_harness(engine: FakeEngine, theme_id: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme_id);
    // The rail scrolls at the minimum size, so open the overlay the way a rail press does.
    let nav = shell.nav().open(AreaId::SkillsPlugins);
    shell.set_nav(nav);
    let mut h = Harness::builder()
        .with_size(size)
        .allow_missing_glyphs()
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run();
    assert_eq!(
        h.state().nav().overlay(),
        Some(AreaId::SkillsPlugins),
        "overlay open"
    );
    h
}

/// Scrolls the directory until `label` is on screen, so a click lands on it.
fn scroll_to<S>(h: &mut Harness<'_, S>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
}

/// The window's boxes without the chat composer's Send: it sits in the main area behind the
/// overlay, and the box audit compares boxes across layers.
fn overlay_boxes<S>(h: &Harness<'_, S>) -> Vec<lucid_ui_kit::audit::AuditBox> {
    collect_boxes(h)
        .into_iter()
        .filter(|b| b.name != "button \"Send\"")
        .collect()
}

fn shell_evidence(name: &str, theme_id: &str, size: Vec2) {
    let mut h = shell_harness(FakeEngine::standard(), theme_id, size);
    let report = audit_boxes(&overlay_boxes(&h), MIN_GAP);
    assert!(report.is_clean(), "{name}: {report:?}");
    // Second frame of the same row: the flagged rows further down.
    scroll_to(&mut h, "Inspect held");
    // Rows scrolled above the list keep their accesskit nodes at clipped positions. The DOM audit
    // skips boxes clipped by a scrolling ancestor and the kit's does not (its `PORTING.md`), so drop
    // row controls above the list's top: the note line sits between the Draft button and the list.
    let top = h.get_by_label("Draft skills from recent work").rect().max.y + 30.0;
    let boxes: Vec<_> = overlay_boxes(&h)
        .into_iter()
        .filter(|b| !(row_control(&b.name) && b.rect.min.y < top))
        .collect();
    let report = audit_boxes(&boxes, MIN_GAP);
    assert!(report.is_clean(), "{name} scrolled: {report:?}");
    h.snapshot_options(name, &SnapshotOptions::new().output_path(evidence_dir()));
}

#[test]
fn evidence_directory_dark_wide() {
    shell_evidence("PLUGINS-420-after-lucid-dark-wide", "lucid-dark", WIDE);
}

#[test]
fn evidence_directory_dark_narrow() {
    shell_evidence("PLUGINS-420-after-lucid-dark-narrow", "lucid-dark", NARROW);
}

#[test]
fn evidence_directory_light_wide() {
    shell_evidence("PLUGINS-420-after-lucid-light-wide", "lucid-light", WIDE);
}

#[test]
fn evidence_directory_light_narrow() {
    shell_evidence(
        "PLUGINS-420-after-lucid-light-narrow",
        "lucid-light",
        NARROW,
    );
}

/// The directory's per-row controls (and the Draft button above the list).
fn row_control(name: &str) -> bool {
    [
        "button \"Inspect ",
        "checkbox \"On: ",
        "checkbox \"Off: ",
        "button \"Remove ",
        "button \"Re-scan ",
        "button \"Draft skills",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

/// `row` is PLUGINS-431 (the inspect modal) or PLUGINS-443 (Skill Studio candidates).
fn modal_evidence(row: &str, theme_id: &str, size: Vec2, tag: &str) {
    let e = FakeEngine::standard();
    e.on(
        Method::Post,
        "/api/skills/inspect",
        reply!("inspect_ok.json"),
    );
    e.on(
        Method::Post,
        "/api/skill-studio/analyze",
        reply!("analyze.json"),
    );
    let mut h = rig(e, theme_id, size);
    if row == "PLUGINS-443" {
        h.get_by_label("Draft skills from recent work").click();
        h.run();
        h.get_by_label("Analyze").click();
    } else {
        scroll_to(&mut h, "Inspect release-notes");
        h.get_by_label("Inspect release-notes").click();
    }
    h.run();
    let boxes = collect_boxes(&h);
    let report = audit_boxes(&boxes, MIN_GAP);
    assert!(report.is_clean(), "{row} {tag}: {report:?} {boxes:?}");
    h.snapshot_options(
        format!("{row}-after-{tag}"),
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
}

#[test]
fn evidence_inspect_dark_wide() {
    modal_evidence("PLUGINS-431", "lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn evidence_inspect_light_narrow() {
    modal_evidence("PLUGINS-431", "lucid-light", NARROW, "lucid-light-narrow");
}

#[test]
fn evidence_studio_dark_wide() {
    modal_evidence("PLUGINS-443", "lucid-dark", WIDE, "lucid-dark-wide");
}

#[test]
fn evidence_studio_light_narrow() {
    modal_evidence("PLUGINS-443", "lucid-light", NARROW, "lucid-light-narrow");
}

/// A skill the engine marks `scanAgain` says why on its pill, and on its inspect card.
#[test]
fn a_verdict_that_does_not_count_asks_for_a_new_scan() {
    const LISTED: &str = r#"{"ok":true,"data":[{"name":"release-notes","description":"Write release notes from merged PRs; use when cutting a release.","source":"native:project","root":"project","trust":"untrusted","invocation":"/skill:release-notes","removable":true,"enableable":true,"scanned":null,"scanAgain":true}]}"#;
    const SEEN: &str = r##"{"ok":true,"data":{"ok":true,"name":"release-notes","root":"project","trust":"untrusted","body":"# Release notes","resources":[],"scanAgain":true}}"##;
    let e = FakeEngine::standard();
    e.inner
        .lock()
        .expect("lock")
        .replies
        .remove(&key(Method::Get, "/api/skills"));
    e.on(Method::Get, "/api/skills", LISTED);
    e.on(Method::Post, "/api/skills/inspect", SEEN);
    let mut h = rig(e, "lucid-dark", WIDE);
    let tip = "Has to be scanned again";
    scroll_to(&mut h, "Inspect release-notes");
    assert!(h.query_by_label_contains(tip).is_none());
    h.get_by_label("untrusted").hover();
    for _ in 0..4 {
        h.step();
    }
    h.run();
    assert!(h.query_by_label_contains(tip).is_some(), "on the pill");
    h.snapshot_options(
        "PLUGINS-422-scan-again-after-lucid-dark-wide",
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
    h.get_by_label("Inspect release-notes").click();
    h.run();
    assert!(
        h.query_all_by_label_contains(tip).next().is_some(),
        "on the card"
    );
    h.snapshot_options(
        "PLUGINS-431-scan-again-after-lucid-dark-wide",
        &SnapshotOptions::new().output_path(evidence_dir()),
    );
}

#[test]
fn a_stale_inspect_reply_is_dropped() {
    let e = FakeEngine::standard();
    e.on(
        Method::Post,
        "/api/skills/inspect",
        reply!("inspect_ok.json"),
    );
    e.on(
        Method::Post,
        "/api/skills/inspect",
        reply!("inspect_fail.json"),
    );
    let mut h = rig(e.clone(), "lucid-dark", TALL);
    h.run();
    e.hold();
    h.get_by_label("Inspect release-notes").click();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.get_by_label("Inspect local-notes").click();
    h.run();
    // The first reply (release-notes' body) lands after the modal moved on to local-notes.
    e.release();
    h.run();
    assert!(
        h.query_by_label_contains("Ignore previous instructions")
            .is_none(),
        "release-notes' body never shows under local-notes"
    );
    assert!(
        h.query_by_label("Could not inspect “local-notes”: skill not found.")
            .is_some(),
        "local-notes' own answer shows"
    );
}

#[test]
fn the_overlay_switches_between_skills_and_plugins() {
    let e = FakeEngine::standard();
    e.on(
        Method::Get,
        "/api/plugins",
        r#"{"ok":true,"data":{"plugins":[],"offered":[]}}"#,
    );
    let mut h = rig(e, "lucid-dark", TALL);
    h.run();
    assert!(h.query_by_label("Search plugins").is_none(), "skills first");
    h.get_by_label("Plugins").click();
    h.run();
    assert!(
        h.query_by_label("Search plugins").is_some(),
        "the drawer shows"
    );
    assert!(
        h.query_by_label("Draft skills from recent work").is_none(),
        "one surface at a time"
    );
    h.get_by_label("Skills").click();
    h.run();
    assert!(
        h.query_by_label("Draft skills from recent work").is_some(),
        "back on skills"
    );
}

const LEFT_OUT: &str = r#"{"ok":true,"data":{"items":[
    {"kind":"extension","path":"/home/ada/projects/a-long-folder-name-for-the-sample-project/.omp/extensions/house-style.ts"},
    {"kind":"command","path":"/home/ada/projects/sample/.omp/commands/release-notes"},
    {"kind":"tool","path":"/home/ada/.omp/agent/tools/ticket.ts"}
],"note":"LUCID runs only its own program code in the agent, so it does not use these 3 files made for omp: house-style.ts (extension), release-notes (command), ticket.ts (tool). In omp itself they work as before."}}"#;

/// The whole window on the chat, with an engine that has files to name.
fn left_out_shell(theme_id: &str, size: Vec2) -> (FakeEngine, Harness<'static, Shell>) {
    let e = FakeEngine::standard();
    e.on(Method::Get, "/api/left-out", LEFT_OUT);
    e.on(Method::Post, "/api/left-out", r#"{"ok":true,"data":{}}"#);
    let mut shell = Shell::new(Box::new(e.clone()));
    shell.set_theme(theme_id);
    let mut h = Harness::builder()
        .with_size(size)
        .allow_missing_glyphs()
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run_steps(4);
    (e, h)
}

#[test]
fn files_made_for_omp_are_named_once_and_listed() {
    for (theme_id, size) in [
        ("lucid-dark", WIDE),
        ("lucid-light", WIDE),
        ("lucid-dark", NARROW),
        ("lucid-light", NARROW),
    ] {
        let (e, mut h) = left_out_shell(theme_id, size);
        assert!(h.query_by_label_contains("house-style.ts").is_some());
        assert_eq!(e.posts_to("/api/left-out"), ["{}"], "the user was told");
        assert_eq!(h.state().nav().overlay(), None, "it opens nothing itself");

        h.get_by_label("Show the list").click();
        h.run_steps(6);
        assert_eq!(h.state().nav().overlay(), Some(AreaId::SkillsPlugins));
        // The first row, not the heading: the note has the same title while it fades.
        let first = h.get_by_label("house-style.ts").rect();
        assert!(
            first.min.y > 0.0 && first.max.y < size.y,
            "the list is in view: {first:?}"
        );
        scroll_to(&mut h, "ticket.ts");
        for name in ["Not used in LUCID", "release-notes", "Custom tool"] {
            assert!(h.query_all_by_label(name).next().is_some(), "{name}");
        }
        let line = h.get_by_label("ticket.ts").rect();
        assert!(line.height() < 24.0 && line.max.x <= size.x, "{line:?}");
    }
}

#[test]
fn an_engine_that_is_not_ready_is_asked_again() {
    let e = FakeEngine::standard();
    let mut h = Harness::builder()
        .with_size(WIDE)
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, s: &mut Shell| s.ui(ui),
            Shell::new(Box::new(e.clone())),
        );
    let asked = |e: &FakeEngine| {
        e.calls()
            .iter()
            .filter(|c| c.path == "/api/left-out")
            .count()
    };
    h.run_steps(4);
    assert_eq!(asked(&e), 1);
    e.on(Method::Get, "/api/left-out", LEFT_OUT);
    h.input_mut().time = Some(10.0);
    h.run_steps(4);
    assert!(h.query_by_label("Show the list").is_some(), "the note");
}

/// The rail's button named `label`: the leftmost, since the overlay has a Skills | Plugins switch of the same names.
fn rail_press(h: &mut Harness<'_, Shell>, label: &str) {
    let at = h
        .get_all_by_label(label)
        .map(|n| n.rect())
        .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .expect("rail button");
    h.event(egui::Event::PointerMoved(at.center()));
    h.run();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run();
}

#[test]
fn the_rails_plugins_button_opens_the_plugins_drawer() {
    let mut shell = Shell::new(Box::new(FakeEngine::standard()));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_max_steps(20)
        .allow_missing_glyphs()
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run();
    // While the overlay shows, its backdrop takes rail presses: close it between presses.
    let shows = |h: &mut Harness<'_, Shell>, button: &str| {
        rail_press(h, button);
        h.run();
        assert_eq!(
            h.state().nav().overlay(),
            Some(AreaId::SkillsPlugins),
            "{button}"
        );
        let plugins = h.query_by_label("Search plugins").is_some();
        let nav = h.state().nav().back();
        h.state_mut().set_nav(nav);
        h.run();
        plugins
    };
    assert!(shows(&mut h, "Plugins"), "Plugins from a fresh start");
    assert!(!shows(&mut h, "Skills"), "Skills after Plugins");
    assert!(shows(&mut h, "Plugins"), "Plugins after Skills");
    assert!(shows(&mut h, "Plugins"), "Plugins again");
    assert!(!shows(&mut h, "Skills"), "Skills after Plugins again");
}

#[test]
fn an_open_from_elsewhere_shows_the_skills_after_the_rails_plugins() {
    // The composer's "+" Skills row and Ask Lucid's skills card open the overlay with no surface named.
    let mut shell = Shell::new(Box::new(FakeEngine::standard()));
    shell.set_theme("lucid-dark");
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_max_steps(20)
        .allow_missing_glyphs()
        .build_ui_state(|ui, s: &mut Shell| s.ui(ui), shell);
    h.run();
    rail_press(&mut h, "Plugins");
    h.run();
    assert!(
        h.query_by_label("Search plugins").is_some(),
        "Plugins first"
    );
    let nav = h.state().nav().back();
    h.state_mut().set_nav(nav);
    h.run();
    let nav = h.state().nav().open(AreaId::SkillsPlugins);
    h.state_mut().set_nav(nav);
    h.run();
    assert_eq!(h.state().nav().overlay(), Some(AreaId::SkillsPlugins));
    assert!(
        h.query_by_label("Search plugins").is_none(),
        "an open that names no surface shows the skills"
    );
}

/// At the smallest window, in both themes: the text on a skill that has to be scanned again is whole
/// inside the window, as the pill's tip and on the inspect card, and so is the reason a draft was refused.
#[test]
fn long_reasons_fit_the_smallest_window() {
    const TIP: &str = "Has to be scanned again";
    const TAKEN: &str = "a skill named \"triage-ci\" already exists; remove it or rename the draft";
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, NARROW);
    for theme_id in ["lucid-dark", "lucid-light"] {
        let e = FakeEngine::standard();
        e.set(Method::Get, "/api/skills", r#"{"ok":true,"data":[{"name":"release-notes","description":"Write release notes.","source":"native:project","root":"project","trust":"untrusted","invocation":"/skill:release-notes","removable":true,"enableable":true,"scanned":null,"scanAgain":true}]}"#);
        e.on(Method::Post, "/api/skills/inspect", r##"{"ok":true,"data":{"ok":true,"name":"release-notes","root":"project","trust":"untrusted","body":"# Release notes","resources":[],"scanAgain":true}}"##);
        e.on(
            Method::Post,
            "/api/skill-studio/analyze",
            reply!("analyze.json"),
        );
        let refused = serde_json::json!({ "ok": true, "data": { "ok": false, "name": "triage-ci", "reason": TAKEN } });
        e.on(
            Method::Post,
            "/api/skill-studio/draft",
            &refused.to_string(),
        );
        let mut h = shell_harness(e, theme_id, NARROW);
        let whole = |h: &Harness<'_, Shell>, text: &str, place: &str| {
            let at = h.get_by_label_contains(text).rect();
            assert!(
                window.contains_rect(at),
                "{theme_id}, {place}: {at:?} is not inside {window:?}"
            );
        };

        h.get_by_label("Inspect release-notes").scroll_to_me();
        h.run_steps(8);
        let row = h.get_by_label("Inspect release-notes").rect().center().y;
        let pill = h
            .query_all_by_label("untrusted")
            .map(|n| n.rect().center())
            .find(|c| (c.y - row).abs() < 20.0)
            .expect("the row's trust pill");
        h.hover_at(pill);
        h.run_steps(60);
        whole(&h, TIP, "tip");

        h.get_by_label("Inspect release-notes").click();
        h.run_steps(5);
        h.hover_at(egui::pos2(2.0, 2.0));
        h.run_steps(30);
        whole(&h, TIP, "card");
        let report = audit_harness(&h);
        assert!(report.is_clean(), "{theme_id}, card: {report}");
        h.key_press(egui::Key::Escape);
        h.run_steps(5);

        h.get_by_label("Draft skills from recent work").click();
        h.run_steps(5);
        h.get_by_label("Analyze").click();
        h.run_steps(5);
        h.get_by_label("Codify").click();
        h.run_steps(12);
        whole(&h, TAKEN, "toast");
    }
}
