// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Spike tests: highlighting correctness, the incremental cache, kittest snapshots and the
//! 20,000-line measurements (the last are `#[ignore]`d; run them in release, see the report).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Event, Key, Modifiers};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotOptions};

use super::highlight::LineCache;
use super::{CodeEditor, EditorTheme, Highlighter, Status};

fn fixture(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/lucid-ui/ide");
    std::fs::read_to_string(p.join(name)).expect("fixture exists")
}

/// (file, expected grammar, three (line, token) picks that must get three different colors).
type Sample = (&'static str, &'static str, [(usize, &'static str); 3]);

const SAMPLES: &[Sample] = &[
    (
        "sample.ts",
        "TypeScript",
        [(1, "export"), (2, "// a comment"), (3, "42")],
    ),
    (
        "sample.rs",
        "Rust",
        [(1, "pub"), (2, "// a comment"), (3, "42")],
    ),
    (
        "sample.py",
        "Python",
        [(0, "def"), (1, "# a comment"), (2, "42")],
    ),
    ("sample.json", "JSON", [(0, "{"), (1, "name"), (2, "42")]),
    (
        "sample.md",
        "Markdown",
        [(0, "Heading"), (2, "bold"), (2, "code")],
    ),
];

#[test]
fn highlights_the_five_languages_in_both_themes() {
    let hl = Highlighter::new();
    for (file, grammar, picks) in SAMPLES {
        let lang = super::guess_language(file);
        assert_eq!(hl.syntax_name(&lang), *grammar, "{file}");
        for theme in [EditorTheme::Dark, EditorTheme::Light] {
            let mut cache = LineCache::default();
            cache.update(&hl, &lang, theme, &fixture(file));
            let colors: Vec<_> = picks
                .iter()
                .map(|(l, t)| cache.color_of(*l, t).expect("token found"))
                .collect();
            assert!(
                colors[0] != colors[1] && colors[1] != colors[2] && colors[0] != colors[2],
                "{file} {theme:?}: {colors:?}"
            );
        }
    }
}

#[test]
fn incremental_cache_reparses_only_the_edited_line() {
    let hl = Highlighter::new();
    let src = fixture("sample.ts").repeat(500);
    let mut cache = LineCache::default();
    let full = cache.update(&hl, "typescript", EditorTheme::Dark, &src);
    assert_eq!(full, src.lines().count());

    let at = src.len() / 2;
    let at = src[..at].rfind('\n').expect("newline") + 1;
    let mut edited = src.clone();
    edited.insert(at, 'x');
    assert_eq!(
        cache.update(&hl, "typescript", EditorTheme::Dark, &edited),
        1
    );

    // Opening a block comment changes the state of every later line, so the cache must reparse
    // to the end rather than reuse stale lines.
    let mut opened = src.clone();
    opened.insert_str(at, "/*");
    let mut fresh = LineCache::default();
    fresh.update(&hl, "typescript", EditorTheme::Dark, &opened);
    let n = cache.update(&hl, "typescript", EditorTheme::Dark, &opened);
    assert!(n > 1000, "reparsed {n}");
    let last = src.lines().count() - 2;
    assert_eq!(
        cache.color_of(last, "42"),
        fresh.color_of(last, "42"),
        "cache equals a fresh parse"
    );
}

#[test]
fn read_only_toggle_and_dirty_follow_ide_panel() {
    let mut ed = CodeEditor::open("lib.rs", "fn main() {}\n", None);
    assert_eq!(ed.language(), "rust");
    assert_eq!(ed.status(), Status::ReadOnly);
    ed.toggle_read_only();
    assert_eq!(ed.status(), Status::Editing);
    assert!(!ed.dirty());
}

fn harness(mut ed: CodeEditor, theme: EditorTheme) -> Harness<'static, (CodeEditor, Highlighter)> {
    Harness::builder()
        .with_size(egui::vec2(720.0, 420.0))
        .with_theme(match theme {
            EditorTheme::Dark => egui::Theme::Dark,
            EditorTheme::Light => egui::Theme::Light,
        })
        .build_ui_state(
            |ui, (ed, hl): &mut (CodeEditor, Highlighter)| ed.show(ui, hl),
            {
                ed.theme = theme;
                (ed, Highlighter::new())
            },
        )
}

/// Type `s` into the focused editor, one key at a time.
fn type_text(h: &mut Harness<'_, (CodeEditor, Highlighter)>, s: &str) {
    for ch in s.chars() {
        h.event(Event::Text(ch.to_string()));
        h.step();
    }
}

fn click_at<S>(h: &mut Harness<'_, S>, pos: egui::Pos2) {
    h.event(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run();
}

fn focus_and_edit(h: &mut Harness<'_, (CodeEditor, Highlighter)>) {
    h.get_by_label("Edit").click();
    h.run();
    // Click into the text area on line 3 (a node click would aim at the center of a
    // 20,000-line rect, far off screen).
    click_at(h, egui::pos2(300.0, 70.0));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Home);
    h.run();
    for k in [Key::ArrowDown, Key::ArrowDown, Key::End] {
        h.key_press(k);
        h.run();
    }
}

#[test]
fn typing_marks_modified_and_moves_cursor() {
    let ed = CodeEditor::open("sample.ts", &fixture("sample.ts"), None);
    let mut h = harness(ed, EditorTheme::Dark);
    h.run();
    focus_and_edit(&mut h);
    type_text(&mut h, " ok");
    h.run();
    let ed = &h.state().0;
    assert_eq!(ed.status(), Status::Modified);
    let at = ed.text().find(" ok").expect("typed text landed") + 3;
    let before = &ed.text()[..at];
    let want = (
        before.matches('\n').count() + 1,
        before.rsplit('\n').next().expect("line").chars().count() + 1,
    );
    assert_eq!(ed.cursor(), want);
    h.get_by_label(&format!("Ln {}, Col {}", want.0, want.1));
    h.get_by_label("Modified");
}

#[test]
fn read_only_refuses_typing() {
    let ed = CodeEditor::open("sample.rs", &fixture("sample.rs"), None);
    let mut h = harness(ed, EditorTheme::Dark);
    h.run();
    h.get_by_role(egui::accesskit::Role::MultilineTextInput)
        .click();
    h.run();
    type_text(&mut h, "zzz");
    assert_eq!(h.state().0.text(), fixture("sample.rs"));
    h.get_by_label("Read-only");
}

fn evidence() -> SnapshotOptions {
    SnapshotOptions::new().output_path(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/parity/evidence"),
    )
}

/// Snapshots need a wgpu adapter (CI runners without one skip via `LUCID_NO_GPU=1`).
fn gpu() -> bool {
    std::env::var_os("LUCID_NO_GPU").is_none()
}

fn snapshot(theme: EditorTheme, name: &str) {
    if !gpu() {
        return;
    }
    let ed = CodeEditor::open("sample.ts", &fixture("sample.ts"), None);
    let mut h = harness(ed, theme);
    h.run();
    h.snapshot_options(name, &evidence());
}

#[test]
fn snapshot_dark() {
    snapshot(EditorTheme::Dark, "IDE-editor-dark");
}

#[test]
fn snapshot_light() {
    snapshot(EditorTheme::Light, "IDE-editor-light");
}

/// Opens dark, switches live, must render the same pixels as an editor opened in light
/// (no stale token colors). Compared with a fresh render, not with a stored snapshot this
/// test could itself have written.
#[test]
fn live_switch_to_light_matches_opening_in_light() {
    if !gpu() {
        return;
    }
    let mut switched = harness(
        CodeEditor::open("sample.ts", &fixture("sample.ts"), None),
        EditorTheme::Dark,
    );
    switched.run();
    switched.state_mut().0.theme = EditorTheme::Light;
    switched.ctx.set_theme(egui::Theme::Light);
    switched.run();
    let mut direct = harness(
        CodeEditor::open("sample.ts", &fixture("sample.ts"), None),
        EditorTheme::Light,
    );
    direct.run();
    let (a, b) = (
        switched.render().expect("render"),
        direct.render().expect("render"),
    );
    let differing = a.pixels().zip(b.pixels()).filter(|(x, y)| x != y).count();
    assert_eq!(differing, 0, "live switch left {differing} stale pixels");
}

#[test]
fn every_language_id_has_a_grammar() {
    let hl = Highlighter::new();
    let ids =
        super::lang::LANG_EXT
            .iter()
            .map(|(l, _)| *l)
            .chain(["diff", "dockerfile", "scss", "less"]);
    for id in ids {
        assert_ne!(hl.syntax_name(id), "Plain Text", "{id}");
    }
}

/// `n` lines of TypeScript, built from the sample.
fn big_ts(n: usize) -> String {
    let unit = fixture("sample.ts");
    let per = unit.lines().count();
    unit.repeat(n / per + 1)
        .lines()
        .take(n)
        .flat_map(|l| [l, "\n"])
        .collect()
}

fn rss_kib() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |pages| pages * 4)
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

#[test]
#[ignore = "measurement; run in release: cargo test -p lucid-ui --release -- --ignored --nocapture measure_"]
fn measure_2k_and_20k_lines() {
    for n in [2_000, 20_000] {
        measure(n);
    }
}

fn measure(n: usize) {
    let src = big_ts(n);
    let rss0 = rss_kib();
    let t = Instant::now();
    let hl = Highlighter::new();
    let load = t.elapsed();

    // `build_ui_state` runs frames itself, so build it empty, then open the file and time
    // the one frame that parses and lays it out.
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_ui_state(
            |ui, (ed, hl): &mut (CodeEditor, Highlighter)| ed.show(ui, hl),
            (CodeEditor::open("big.ts", "", None), hl),
        );
    h.state_mut().0 = CodeEditor::open("big.ts", &src, None);
    let t = Instant::now();
    h.step();
    let open = t.elapsed();
    h.run();
    let rss1 = rss_kib();

    focus_and_edit(&mut h);
    let mut frames = Vec::new();
    let mut parsed = Vec::new();
    for ch in "const typed = 1;".chars() {
        h.event(Event::Text(ch.to_string()));
        let t = Instant::now();
        h.step();
        frames.push(t.elapsed());
        parsed.push(h.state().0.last_parsed_lines());
    }
    let idle = {
        let t = Instant::now();
        h.step();
        t.elapsed()
    };
    let typed = h.state().0.text().contains("const typed = 1;");

    // Baseline: egui's own TextEdit, no highlighting, no gutter, same text.
    let mut plain = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, text: &mut String| {
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(text).code_editor());
                });
            },
            src,
        );
    plain.run();
    let plain_idle = median(
        (0..5)
            .map(|_| {
                let t = Instant::now();
                plain.step();
                t.elapsed()
            })
            .collect(),
    );
    let render = if gpu() {
        let t = Instant::now();
        h.render().expect("render");
        Some(t.elapsed())
    } else {
        None
    };
    eprintln!(
        "SPIKE lines={n} syntax_load={load:?} open_first_frame={open:?} typing_frame_median={:?} typing_frame_max={:?} idle_frame={idle:?} render={render:?} typed={typed} plain_textedit_idle={plain_idle:?} parsed_per_key={parsed:?} rss_delta_kib={}",
        median(frames.clone()),
        frames.iter().max().expect("frames"),
        rss1.saturating_sub(rss0)
    );
}
