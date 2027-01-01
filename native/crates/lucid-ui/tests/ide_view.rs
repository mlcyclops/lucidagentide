// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The read-only Editor panel in the real shell (WORKSPACE-435..465): a code block in an answer
//! opens it through "View in IDE", it reports `Ln, Col`, hands the code to the composer, closes on
//! Esc, resizes, follows the theme and gives way to the other right-edge surfaces.

mod chat_fake;
mod lockdown_off;

use std::sync::Arc;

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::epaint::Shape;
use egui::{Color32, Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{
    AreaId, Engine, EngineCall, EngineReply, EngineStream, MemPrefs, StreamCall, UiPrefs,
};
use lucid_ui::shell::{MIN_SIZE, Nav, Shell};
use lucid_ui_kit::audit::{MIN_GAP, audit_boxes, collect_boxes};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const EVIDENCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
const CODE: &str =
    "// Greets.\nexport function greet(name: string): string {\n  return `hi ${name}`;\n}\n";

/// Answers every prompt with one TypeScript block.
#[derive(Debug, Clone, Default)]
struct Fake;

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some(body) = lockdown_off::answer(&call.path) {
            return reply(Ok(body.to_owned()));
        }
        if call.path != "/api/chat" {
            return reply(Ok(r#"{"ok":true}"#.to_owned()));
        }
        let text = format!("Here:\n\n```ts\n{CODE}```\n");
        let body = [
            serde_json::json!({"type": "token", "text": text}),
            serde_json::json!({"type": "done", "text": text, "model": "m"}),
        ]
        .map(|v| v.to_string())
        .join("\n");
        reply(Ok(body));
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }

    fn is_running(&self) -> bool {
        true
    }
}

/// Preferences shared between two shells, as the file store outlives a launch.
#[derive(Debug, Clone, Default)]
struct Shared(Arc<std::sync::Mutex<MemPrefs>>);

impl UiPrefs for Shared {
    fn get(&self, key: &str) -> Option<String> {
        self.0.lock().expect("prefs").get(key)
    }
    fn set(&self, key: &str, value: &str) -> Result<(), lucid_ui::areas::PrefsWriteError> {
        self.0.lock().expect("prefs").set(key, value)
    }
    fn remove(&self, key: &str) -> Result<(), lucid_ui::areas::PrefsWriteError> {
        self.0.lock().expect("prefs").remove(key)
    }
}

type App = Harness<'static, Shell>;

/// A shell whose conversation holds one answered prompt.
fn chat(theme: &str, size: Vec2, prefs: Shared) -> App {
    let mut shell = Shell::new(Box::new(Fake)).with_prefs(Box::new(prefs));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        // Several timers of the window may fall due one after the other.
        .with_max_steps(16)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    // A blinking caret keeps asking for frames; the theme turns blinking back on.
    h.ctx
        .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    h.get_by_role(Role::MultilineTextInput).type_text("greet");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h
}

/// The same with the answer's block opened in the panel.
fn opened(theme: &str, size: Vec2) -> App {
    let mut h = chat(theme, size, Shared::default());
    view(&mut h);
    h
}

fn view(h: &mut App) {
    h.get_by_label("View in IDE").click();
    h.run();
    h.run();
}

fn is_open(h: &App) -> bool {
    h.query_by_label("Close (Esc)").is_some()
}

fn composer_text(h: &App) -> String {
    h.query_all_by_role(Role::MultilineTextInput)
        .filter(|n| n.accesskit_node().label().as_deref() != Some("Snippet \u{b7} ts"))
        .find_map(|n| n.value())
        .unwrap_or_default()
}

/// Color of the panel's painted word `export`.
fn keyword_color(h: &App) -> Color32 {
    fn find(shape: &Shape) -> Option<Color32> {
        match shape {
            Shape::Vec(v) => v.iter().find_map(find),
            Shape::Text(t) => {
                let job = &t.galley.job;
                let at = job.text.find("export function")?;
                let section = job
                    .sections
                    .iter()
                    .find(|s| s.byte_range.start.0 <= at && at < s.byte_range.end.0)?;
                (job.sections.len() > 1).then_some(section.format.color)
            }
            _ => None,
        }
    }
    h.output()
        .shapes
        .iter()
        .find_map(|c| find(&c.shape))
        .expect("highlighted code painted")
}

#[test]
fn view_in_ide_opens_the_block_titled_and_read_only() {
    let mut h = chat("lucid-dark", WIDE, Shared::default());
    assert!(!is_open(&h), "closed until asked");
    view(&mut h);
    assert!(is_open(&h));
    assert_eq!(
        h.query_all_by_label("Snippet \u{b7} ts").count(),
        2,
        "header title and the field's name"
    );
    for label in ["TYPESCRIPT", "Ln 1, Col 1", "Read-only"] {
        assert!(h.query_by_label(label).is_some(), "{label}");
    }
    let body = h.get_by_role_and_label(Role::MultilineTextInput, "Snippet \u{b7} ts");
    assert_eq!(
        body.value().as_deref(),
        Some(CODE),
        "the block's exact text"
    );
    body.focus();
    h.run();
    h.get_by_role_and_label(Role::MultilineTextInput, "Snippet \u{b7} ts")
        .type_text("x");
    h.run();
    for _ in 0..8 {
        h.key_press(Key::ArrowUp);
    }
    h.key_press(Key::Home);
    h.key_press(Key::ArrowDown);
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(
        h.get_by_role_and_label(Role::MultilineTextInput, "Snippet \u{b7} ts")
            .value()
            .as_deref(),
        Some(CODE),
        "typing changes nothing"
    );
    assert!(
        h.query_by_label("Ln 2, Col 2").is_some(),
        "the cursor moved"
    );
}

#[test]
fn send_to_chat_appends_a_fenced_block_to_the_draft() {
    let mut h = opened("lucid-dark", WIDE);
    h.get_by_label("Send to chat").click();
    h.run_steps(4);
    assert_eq!(composer_text(&h), format!("```typescript\n{CODE}\n```\n"));
    assert!(h.query_by_label("Sent to chat").is_some());
    assert!(
        h.query_all_by_label_contains("Added to the composer")
            .next()
            .is_some()
    );
    // The toast lies over the header until its time is up; a pointer on it would hold it.
    h.event(Event::PointerGone);
    h.run_steps(32);
    h.get_by_label("Send to chat").click();
    h.run_steps(4);
    assert_eq!(
        composer_text(&h),
        format!("```typescript\n{CODE}\n```\n```typescript\n{CODE}\n```\n"),
        "a second send keeps the draft"
    );
}

#[test]
fn esc_and_the_close_button_close_and_the_rail_page_reopens() {
    let mut h = opened("lucid-dark", WIDE);
    h.key_press(Key::Escape);
    h.run();
    assert!(!is_open(&h), "Esc");
    view(&mut h);
    h.get_by_label("Close (Esc)").click();
    h.run();
    assert!(!is_open(&h), "close button");
    // Not on the rail, as in the original; search opens it.
    h.state_mut().set_nav(Nav::default().open(AreaId::Ide));
    h.run();
    h.get_by_label("Show snippet").click();
    h.run();
    assert!(is_open(&h));
}

#[test]
fn rail_page_without_a_snippet_says_how_to_open_one() {
    let mut h = chat("lucid-dark", WIDE, Shared::default());
    // Not on the rail, as in the original; search opens it.
    h.state_mut().set_nav(Nav::default().open(AreaId::Ide));
    h.run();
    assert!(h.query_by_label_contains("Nothing open yet").is_some());
    assert!(!is_open(&h));
}

fn drag_handle(h: &mut App, to_x: f32) -> f32 {
    let from = h.get_by_label("Resize editor panel").rect().center();
    let to = Pos2::new(to_x, from.y);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.event(Event::PointerMoved(from));
    h.event(button(from, true));
    h.run();
    h.event(Event::PointerMoved(to));
    h.run();
    h.event(button(to, false));
    h.run();
    h.get_by_label("Resize editor panel").rect().min.x
}

#[test]
fn drag_resizes_stops_at_360_and_the_width_is_remembered() {
    let prefs = Shared::default();
    let mut h = chat("lucid-dark", WIDE, prefs.clone());
    view(&mut h);
    let start = h.get_by_label("Resize editor panel").rect().min.x;
    assert!(
        (WIDE.x - start - 560.0).abs() < 8.0,
        "default width: {start}"
    );
    let wider = drag_handle(&mut h, 500.0);
    assert!(wider < start - 200.0, "{wider} {start}");
    let narrowest = drag_handle(&mut h, WIDE.x - 40.0);
    assert!((WIDE.x - narrowest - 360.0).abs() < 8.0, "{narrowest}");
    assert_eq!(prefs.get("lucid.ide-w").as_deref(), Some("360"));
    let mut again = chat("lucid-dark", WIDE, prefs);
    view(&mut again);
    let x = again.get_by_label("Resize editor panel").rect().min.x;
    assert!((x - narrowest).abs() < 1.0, "{x} {narrowest}");
}

#[test]
fn colors_follow_the_app_theme_while_open() {
    let mut h = opened("lucid-dark", WIDE);
    assert_eq!(keyword_color(&h), Color32::from_rgb(0x56, 0x9c, 0xd6));
    h.state_mut().set_theme("lucid-light");
    h.run();
    assert_eq!(keyword_color(&h), Color32::from_rgb(0, 0, 0xff));
}

#[test]
fn other_right_edge_surfaces_close_it_and_it_closes_them() {
    for id in [
        AreaId::Settings,
        AreaId::KnowledgeFlat,
        AreaId::Preview,
        AreaId::AgentBuilder,
    ] {
        let mut h = opened("lucid-dark", WIDE);
        h.state_mut().set_nav(Nav::default().open(id));
        h.run();
        h.run();
        assert!(!is_open(&h), "{id:?} closes the panel");
    }
    // Opening the panel again from the rail page leaves no overlay behind.
    let mut h = opened("lucid-dark", WIDE);
    assert_eq!(h.state().nav().overlay(), None);
    assert!(h.state().main_rect().is_none(), "a web view would cover it");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().main_rect().is_some());
}

#[test]
fn opening_it_closes_the_agent_builder() {
    let mut h = chat("lucid-dark", WIDE, Shared::default());
    h.state_mut()
        .set_nav(Nav::default().open(AreaId::AgentBuilder));
    h.run();
    h.run();
    view(&mut h);
    assert!(is_open(&h));
    assert_eq!(h.state().nav().main(), AreaId::Chat);
}

#[test]
fn pop_out_opens_a_detached_copy_that_outlives_the_panel() {
    let mut h = opened("lucid-dark", WIDE);
    h.get_by_label("Pop out").click();
    h.run();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!is_open(&h));
    assert!(
        h.query_by_label_contains("detached copy (edits here don't save)")
            .is_some()
    );
}

/// The audit's boxes without the chat controls the drawer or the detached copy lie over: they are
/// behind it, so they do not collide with anything in it. (In the app the copy is its own window;
/// the harness embeds it.)
fn visible_boxes(h: &App) -> Vec<lucid_ui_kit::audit::AuditBox> {
    let mut boxes = collect_boxes(h);
    if let Some(handle) = h.query_by_label("Resize editor panel") {
        let left = handle.rect().min.x;
        let own = [
            "Close (Esc)",
            "Pop out",
            "Send to chat",
            "Snippet \u{b7} ts",
        ];
        boxes.retain(|b| b.rect.max.x <= left || own.iter().any(|n| b.name.contains(n)));
    }
    let copy = boxes
        .iter()
        .find(|b| b.name.contains("detached copy"))
        .map(|b| b.rect.expand(40.0));
    if let Some(copy) = copy {
        boxes.retain(|b| b.name.contains("detached copy") || !b.rect.intersects(copy));
    }
    boxes
}

#[test]
fn evidence_snapshots() {
    let mut results = SnapshotResults::new();
    for theme in ["lucid-dark", "lucid-light"] {
        for (size, width) in [(WIDE, "wide"), (NARROW, "narrow")] {
            let mut shoot = |row: &str, h: &mut App| {
                let name = format!("WORKSPACE-{row}-after-{theme}-{width}");
                h.run_steps(2);
                let report = audit_boxes(&visible_boxes(h), MIN_GAP);
                assert!(report.is_clean(), "{name}: {report:?}");
                h.snapshot_options(&name, &SnapshotOptions::new().output_path(EVIDENCE));
                results.extend(h.take_snapshot_results());
            };
            // The button on the chat's code block.
            let mut h = chat(theme, size, Shared::default());
            shoot("436", &mut h);
            view(&mut h);
            shoot("435", &mut h);
            h.get_by_label("Send to chat").click();
            h.run_steps(8);
            shoot("457", &mut h);
            // The detached copy, with the panel closed.
            let mut h = opened(theme, size);
            h.get_by_label("Pop out").click();
            h.run_steps(2);
            h.key_press(Key::Escape);
            h.run_steps(2);
            shoot("458", &mut h);
        }
    }
}
