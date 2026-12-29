// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The new side of the old/new comparison (`docs/parity/visual/README.md`): draws the shell in the
//! state a screen manifest names, over the `/api` answers the old app got, and writes a screenshot
//! and the measured elements. Nothing here ships: boxes come from the accesskit tree, styles from
//! the painted shapes.
//!
//! `capture` is ignored and driven by `tools/visual_compare/cli.ts` through `LUCID_VISUAL_*`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use egui::epaint::{ClippedShape, RectShape, TextShape};
use egui::{Color32, FontFamily, IdSalt, Rect, Shape, Vec2, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use lucid_api::{ChatEvent, stream_end};
use lucid_ui::areas::{
    Engine, EngineCall, EngineReply, EngineStream, Method, StreamCall, StreamSink,
};
use lucid_ui::shell::Shell;
use serde_json::{Value, json};

/// Replays the answers the old app got: exact method and path, else the path without its query.
/// A call with no recording never answers, and is listed as a problem.
#[derive(Debug, Default, Clone)]
struct Replay {
    answers: Arc<BTreeMap<String, (u64, String)>>,
    missed: Arc<Mutex<BTreeSet<String>>>,
    held: Arc<Mutex<Vec<StreamSink>>>,
}

fn method(m: Method) -> &'static str {
    match m {
        Method::Get => "GET",
        Method::Post => "POST",
        Method::Put => "PUT",
        Method::Delete => "DELETE",
        _ => "OTHER",
    }
}

impl Replay {
    fn load(file: &Path) -> Self {
        let mut answers = BTreeMap::new();
        let recorded: Vec<Value> = fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for e in recorded {
            let (Some(m), Some(path)) = (e["method"].as_str(), e["path"].as_str()) else {
                continue;
            };
            let answer = (
                e["status"].as_u64().unwrap_or(0),
                e["body"].as_str().unwrap_or("").to_owned(),
            );
            let bare = path.split('?').next().unwrap_or(path);
            answers.insert(format!("{m} {bare}"), answer.clone());
            answers.insert(format!("{m} {path}"), answer);
        }
        Self {
            answers: Arc::new(answers),
            ..Self::default()
        }
    }

    fn find(&self, method: &str, path: &str) -> Option<&(u64, String)> {
        let bare = path.split('?').next().unwrap_or(path);
        let found = self
            .answers
            .get(&format!("{method} {path}"))
            .or_else(|| self.answers.get(&format!("{method} {bare}")));
        if found.is_none() {
            self.missed
                .lock()
                .expect("missed")
                .insert(format!("{method} {bare}"));
        }
        found
    }
}

impl Engine for Replay {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if let Some((status, body)) = self.find(method(call.method), &call.path) {
            reply(if (200..300).contains(status) {
                Ok(body.clone())
            } else {
                Err(lucid_ui::areas::EngineError::Failed(format!(
                    "the engine answered HTTP {status}"
                )))
            });
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        let (stream, sink) = EngineStream::new();
        let (path, lines) = match call {
            StreamCall::Lines { path, .. } => (path, true),
            _ => ("/api/chat".to_owned(), false),
        };
        if let Some((_, body)) = self.find("POST", &path) {
            for line in body.lines().filter(|l| !l.trim().is_empty()) {
                if lines {
                    sink.line(line.to_owned());
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let end = v["type"].as_str().is_some_and(stream_end::is_terminal);
                sink.push(ChatEvent::from_value(v));
                if end {
                    sink.finish(Ok(()));
                    return stream;
                }
            }
            if lines {
                sink.finish(Ok(()));
            }
        }
        // A turn the old app left running (an approval card) keeps running here.
        self.held.lock().expect("held").push(sink);
        stream
    }
}

struct App {
    shell: Shell,
    /// Scope id of the root `Ui`, for the panels' ids.
    root: egui::Id,
}

fn harness(shell: Shell, size: Vec2) -> Harness<'static, App> {
    let app = App {
        shell,
        root: egui::Id::NULL,
    };
    // `size` is the window in screen pixels; at a UI scale the app lays out in fewer points.
    let scale = env::var("LUCID_VISUAL_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0_f32);
    Harness::builder()
        .with_size(size / scale)
        .with_pixels_per_point(scale)
        .build_ui_state(
            |ui, app: &mut App| {
                // The harness draws inside an 8 px margin; the window has none.
                let window = ui.ctx().content_rect();
                ui.scope_builder(egui::UiBuilder::new().max_rect(window), |ui| {
                    ui.set_clip_rect(window);
                    app.root = ui.scope_id();
                    app.shell.ui(ui);
                });
            },
            app,
        )
}

/// The painted shapes in paint order, each with its clip rect.
fn flatten(shapes: &[ClippedShape]) -> Vec<(Rect, &Shape)> {
    fn walk<'a>(clip: Rect, shape: &'a Shape, out: &mut Vec<(Rect, &'a Shape)>) {
        match shape {
            Shape::Vec(list) => list.iter().for_each(|s| walk(clip, s, out)),
            other => out.push((clip, other)),
        }
    }
    let mut out = Vec::new();
    for c in shapes {
        walk(c.clip_rect, &c.shape, &mut out);
    }
    out
}

fn over(top: Color32, under: Color32) -> Color32 {
    // `Color32` is premultiplied and egui blends in gamma space.
    let keep = 255 - u16::from(top.a());
    let ch = |t: u8, u: u8| {
        t.saturating_add(u8::try_from((u16::from(u) * keep + 127) / 255).unwrap_or(u8::MAX))
    };
    Color32::from_rgba_premultiplied(
        ch(top.r(), under.r()),
        ch(top.g(), under.g()),
        ch(top.b(), under.b()),
        ch(top.a(), under.a()),
    )
}

fn rgba(c: Color32) -> Value {
    json!([c.r(), c.g(), c.b(), f32::from(c.a()) / 255.0])
}

fn round(v: f32) -> f64 {
    (f64::from(v) * 10.0).round() / 10.0
}

/// Family name and `usWeightClass` of the first font egui draws `family` with.
fn font(ctx: &egui::Context, family: &FontFamily) -> (String, u16) {
    ctx.fonts(|f| {
        let defs = f.definitions();
        let Some(name) = defs.families.get(family).and_then(|v| v.first()) else {
            return (family.to_string(), 0);
        };
        let weight = defs.font_data.get(name).and_then(|d| {
            let b: &[u8] = (*d.font).as_ref();
            let be16 = |at: usize| Some(u16::from_be_bytes([*b.get(at)?, *b.get(at + 1)?]));
            let tables = usize::from(be16(4)?);
            let record = (0..tables)
                .map(|i| 12 + 16 * i)
                .find(|&at| b.get(at..at + 4) == Some(&b"OS/2"[..]))?;
            let offset = (usize::from(be16(record + 8)?) << 16) | usize::from(be16(record + 10)?);
            be16(offset + 4)
        });
        (name.clone(), weight.unwrap_or(0))
    })
}

fn text_rect(t: &TextShape) -> Rect {
    t.galley.rect.translate(t.pos.to_vec2())
}

/// Box, background, corner radius, border, shadow and first text of the element at `r`.
fn measure(ctx: &egui::Context, shapes: &[(Rect, &Shape)], r: Rect) -> Value {
    let text = shapes
        .iter()
        .enumerate()
        .find_map(|(i, (clip, s))| match s {
            Shape::Text(t)
                if r.expand(1.0).contains(text_rect(t).center())
                    && clip.contains(text_rect(t).center())
                    && !t.galley.text().trim().is_empty() =>
            {
                Some((i, t))
            }
            _ => None,
        });
    // What is painted after the element's own text lies over it, not behind it.
    let below = &shapes[..text.map_or(shapes.len(), |(i, _)| i)];
    let rects = || {
        below.iter().filter_map(|(clip, s)| match s {
            Shape::Rect(q) if clip.contains(r.center()) => Some(q),
            _ => None,
        })
    };
    let background = rects()
        .filter(|q| q.blur_width == 0.0 && q.rect.expand(1.0).contains_rect(r))
        .fold(ctx.global_style().visuals.panel_fill, |acc, q| {
            over(q.fill, acc)
        });
    let near = |q: &&RectShape, tol: f32| {
        (q.rect.min - r.min).abs().max_elem() <= tol && (q.rect.max - r.max).abs().max_elem() <= tol
    };
    let own: Vec<&RectShape> = rects()
        .filter(|q| q.blur_width == 0.0 && near(q, 2.0))
        .collect();
    let radius = own.iter().map(|q| q.corner_radius.nw).max().unwrap_or(0);
    // The old side is measured in screen pixels.
    let ppp = ctx.pixels_per_point();
    let px = |v: f32| round(v * ppp);
    let border = own
        .iter()
        .rev()
        .find(|q| q.stroke.width > 0.0 && q.stroke.color.a() > 0)
        .map(|q| json!({ "width": px(q.stroke.width), "color": rgba(over(q.stroke.color, background)) }));
    let shadow = rects().any(|q| q.blur_width > 0.0 && near(&q, 40.0));
    let text = text.map(|(_, t)| {
        let format = t
            .galley
            .job
            .sections
            .first()
            .map(|s| s.format.clone())
            .unwrap_or_default();
        let (family, weight) = font(ctx, &format.font_id.family);
        let colour = t
            .override_text_color
            .unwrap_or(if format.color == Color32::PLACEHOLDER {
                t.fallback_color
            } else {
                format.color
            });
        let at = text_rect(t).min - r.min;
        json!({
            "sample": t.galley.text().chars().take(40).collect::<String>(),
            "size": px(format.font_id.size),
            "weight": weight,
            "family": family,
            "lineHeight": t.galley.rows.first().map(|row| px(row.rect().height())),
            "color": rgba(over(colour.gamma_multiply(t.opacity_factor), background)),
            "inset": [px(at.x), px(at.y)],
        })
    });
    json!({
        "x": px(r.min.x), "y": px(r.min.y), "w": px(r.width()), "h": px(r.height()),
        "background": rgba(background), "radius": px(f32::from(radius)), "border": border, "shadow": shadow,
        "text": text,
    })
}

fn panel(h: &Harness<'_, App>, id: &str) -> Option<Rect> {
    let id = h.state().root.with_salt(IdSalt::new(id.to_owned()));
    egui::PanelState::load(&h.ctx, id).map(|s| s.outer_rect)
}

/// Cards and dialogs have no accesskit node: the `level`-th smallest painted box around `inner`.
fn frame(h: &Harness<'_, App>, inner: Rect, level: u64) -> Option<Rect> {
    let mut boxes: Vec<Rect> = flatten(&h.output().shapes)
        .into_iter()
        .filter_map(|(_, s)| match s {
            Shape::Rect(q)
                if q.blur_width == 0.0
                    && (q.fill.a() > 0 || q.stroke.width > 0.0)
                    && q.rect.expand(1.0).contains_rect(inner)
                    && q.rect.area() > inner.area() * 1.5 =>
            {
                Some(q.rect)
            }
            _ => None,
        })
        .collect();
    boxes.sort_by(|a, b| a.area().total_cmp(&b.area()));
    // A fill and its border are one box.
    boxes.dedup_by(|a, b| (a.min - b.min).length() < 3.0 && (a.max - b.max).length() < 3.0);
    boxes
        .get(usize::try_from(level.saturating_sub(1)).ok()?)
        .copied()
}

/// The box a manifest's `new` locator names: `{"panel": id}`, or an accesskit node by any of
/// `role` (its debug name), `label`, `contains` (part of the label or value), inside the panel
/// `within`, picked with `nth`; `frame: k` takes the k-th painted box around that node instead.
fn locate(h: &Harness<'_, App>, spec: &Value) -> Option<Rect> {
    if let Some(id) = spec["panel"].as_str() {
        return panel(h, id);
    }
    let within = match spec["within"].as_str() {
        Some(id) => panel(h, id)?,
        None => Rect::EVERYTHING,
    };
    let role = spec["role"].as_str();
    let label = spec["label"].as_str();
    let part = spec["contains"].as_str();
    let by = By::new().predicate(move |n| {
        n.bounding_box().is_some() // `rect` panics without one
            && role.is_none_or(|r| format!("{:?}", n.role()) == r)
            // A label widget carries its text as the value.
            && label.is_none_or(|l| n.label().or_else(|| n.value()).as_deref() == Some(l))
            && part.is_none_or(|p| {
                n.label().is_some_and(|l| l.contains(p)) || n.value().is_some_and(|v| v.contains(p))
            })
    });
    let nth = usize::try_from(spec["nth"].as_u64().unwrap_or(0)).ok()?;
    h.query_all(by)
        .map(|n| n.rect())
        .filter(|r| r.width() > 0.0 && r.height() > 0.0 && within.contains(r.center()))
        .nth(nth)
        .and_then(|r| match spec["frame"].as_u64() {
            Some(level) => frame(h, r, level),
            None => Some(r),
        })
}

fn key(chord: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let key = egui::Key::from_name(parts.pop()?)?;
    let mut mods = egui::Modifiers::NONE;
    for p in parts {
        mods = mods.plus(match p {
            "Ctrl" => egui::Modifiers::COMMAND,
            "Shift" => egui::Modifiers::SHIFT,
            "Alt" => egui::Modifiers::ALT,
            _ => return None,
        });
    }
    Some((mods, key))
}

/// Runs one manifest step (`click`, `type` with `text`, `key`); `Err` names what is not there.
fn step(h: &mut Harness<'_, App>, s: &Value) -> Result<(), String> {
    if let Some(chord) = s["key"].as_str() {
        let (mods, key) = key(chord).ok_or_else(|| format!("bad key {chord}"))?;
        h.key_press_modifiers(mods, key);
    } else {
        let target = if s["click"].is_null() {
            &s["type"]
        } else {
            &s["click"]
        };
        let at = locate(h, target)
            .ok_or_else(|| format!("no control {target}"))?
            .center();
        h.hover_at(at);
        h.run_steps(1);
        h.drag_at(at);
        h.run_steps(1);
        h.drop_at(at);
        if let Some(text) = s["text"].as_str() {
            h.run_steps(2);
            h.input_mut()
                .events
                .push(egui::Event::Text(text.to_owned()));
        }
    }
    h.run_steps(8);
    Ok(())
}

#[expect(clippy::print_stdout, reason = "the run log is this test's output")]
fn capture_one(screen: &Value, theme: &str, size: Vec2, old: &Path, out: &Path) {
    let id = screen["id"].as_str().expect("a screen id");
    let stem = format!("{id}-{theme}-{}x{}", size.x, size.y);
    let engine = Replay::load(&old.join(format!("{stem}.net.json")));
    let missed = Arc::clone(&engine.missed);
    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme(theme);
    let mut h = harness(shell, size);
    // A character the app's fonts lack is drawn as a box and shows on the sheet, instead of ending the run.
    h.ctx
        .set_missing_glyph_policy(egui::epaint::text::MissingGlyphPolicy::Tofu);
    // `LUCID_VISUAL_FONT=Inter-Regular.ttf` draws the new side with the old side's font.
    if let Ok(file) = env::var("LUCID_VISUAL_FONT") {
        let mut fonts = egui::FontDefinitions::default();
        let data = egui::FontData::from_owned(fs::read(&file).expect("LUCID_VISUAL_FONT"));
        fonts.font_data.insert("Inter".to_owned(), Arc::new(data));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "Inter".to_owned());
        h.ctx.set_fonts(fonts);
    }
    h.run_steps(10);

    let mut problems = Vec::new();
    for s in screen["new"]["steps"].as_array().into_iter().flatten() {
        if let Err(why) = step(&mut h, s) {
            problems.push(format!("state not reached: {why}"));
            break;
        }
    }
    h.run_steps(8);

    let shapes = flatten(&h.output().shapes);
    let elements: serde_json::Map<String, Value> = screen["elements"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| !e["new"].is_null())
        .map(|e| {
            let name = e["name"].as_str().expect("an element name").to_owned();
            let found = locate(&h, &e["new"]).map(|r| measure(&h.ctx, &shapes, r));
            (name, found.unwrap_or(Value::Null))
        })
        .collect();
    let missed = missed.lock().expect("missed");
    if !missed.is_empty() {
        // Not a failure of the comparison: the old app never asked, so there was nothing to replay.
        println!(
            "{stem}: no recording for {}",
            missed.iter().cloned().collect::<Vec<_>>().join(", ")
        );
    }
    if env::var_os("LUCID_VISUAL_OUTLINE").is_some() {
        for n in h.query_all(By::new().predicate(|n| n.bounding_box().is_some())) {
            let (node, r) = (n.accesskit_node(), n.rect());
            println!(
                "{stem} {:?} label={:?} value={:?} [{},{},{},{}]",
                node.role(),
                node.label(),
                node.value(),
                round(r.min.x),
                round(r.min.y),
                round(r.width()),
                round(r.height())
            );
        }
    }
    let dump = json!({
        "side": "new", "screen": id, "theme": theme, "width": size.x, "height": size.y,
        "elements": elements, "problems": problems,
    });
    drop(shapes);
    fs::write(
        out.join(format!("{stem}.json")),
        serde_json::to_vec_pretty(&dump).expect("json"),
    )
    .expect("write dump");
    h.render()
        .expect("render")
        .save(out.join(format!("{stem}.png")))
        .expect("write png");
}

#[test]
#[ignore = "driven by tools/visual_compare/cli.ts"]
fn capture() {
    let var = |name: &str| env::var(name).unwrap_or_else(|_| panic!("set {name} (see cli.ts)"));
    let (out, old) = (
        PathBuf::from(var("LUCID_VISUAL_OUT")),
        PathBuf::from(var("LUCID_VISUAL_OLD")),
    );
    let screens = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/parity/visual/screens");
    for id in var("LUCID_VISUAL_SCREENS").split(',') {
        let file = screens.join(format!("{id}.json"));
        let screen: Value = serde_json::from_slice(&fs::read(&file).expect("screen manifest"))
            .expect("screen json");
        for shot in var("LUCID_VISUAL_SHOTS").split(',') {
            let (theme, size) = shot.split_once(':').expect("theme:WxH");
            let (w, h) = size.split_once('x').expect("WxH");
            let size = vec2(w.parse().expect("width"), h.parse().expect("height"));
            capture_one(&screen, theme, size, &old, &out);
        }
    }
}

/// The measurer is honest: a 6 px shift and a colour step come out as exactly that, and the same
/// input twice measures the same.
#[test]
fn measures_a_known_shift_and_colour_step() {
    let dump = |x: f32, fill: Color32| {
        let mut h = Harness::builder()
            .with_size(vec2(300.0, 200.0))
            .build_ui(move |ui| {
                let at = Rect::from_min_size(pos2(x, 40.0), vec2(120.0, 32.0));
                ui.put(at, egui::Button::new("Send").fill(fill).corner_radius(8));
            });
        h.run();
        let r = h.get_by_label("Send").rect();
        let shapes = flatten(&h.output().shapes);
        measure(&h.ctx, &shapes, r)
    };
    let blue = Color32::from_rgb(48, 96, 192);
    let base = dump(20.0, blue);
    assert_eq!(base, dump(20.0, blue));
    let moved = dump(26.0, Color32::from_rgb(72, 120, 216));
    assert_eq!(base["x"], 20.0);
    assert_eq!(moved["x"], 26.0);
    assert_eq!(base["background"], json!([48, 96, 192, 1.0]));
    assert_eq!(moved["background"], json!([72, 120, 216, 1.0]));
    assert_eq!(base["radius"], 8.0);
    assert_eq!(base["text"]["sample"], "Send");
    assert_eq!(base["text"]["family"], "Ubuntu-Light");
    assert_eq!(base["text"]["weight"], 300);
}
