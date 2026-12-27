// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The delegation card (`createSubagentCard` in app.ts): `"Delegated to <agent>"`, the assignments,
//! and once `/api/subagents` reports them, one row per run of this batch with its latest step, its
//! length and tool count, and its steps under a chevron.

use std::fmt::Write as _;

use egui::{Id, Rect, Role, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use lucid_ui_kit::look::{Look, look, reduced_motion};
use lucid_ui_kit::paint::{BoxShadow, alpha, box_shadows, hairline, paint_icon};
use lucid_ui_kit::parts::thread::{Fold, Lead, Open, Run, chevron, turned};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, MICRO, TypeStyle};
use serde_json::Value as Json;

use super::super::subagent::{
    BatchRun, SubagentBatch, TimedRun, filter_runs_for_batch, run_eta, run_length_ms,
};
use super::common::{HEAD, ROW, flip, is_open, named, padded};

/// One step of a run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunStep {
    /// "thinking", "tool" or "text".
    pub kind: String,
    /// Tool name of a tool step.
    pub tool: Option<String>,
    /// What it did.
    pub label: String,
}

/// One subagent run as `/api/subagents` reports it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunView {
    /// Lengths, liveness.
    pub timed: TimedRun,
    /// Full assignment.
    pub assignment: String,
    /// Tool calls so far.
    pub tools: u64,
    /// Recent steps.
    pub steps: Vec<RunStep>,
}

impl BatchRun for RunView {
    fn name(&self) -> &str {
        &self.timed.name
    }
    fn assignment(&self) -> &str {
        &self.assignment
    }
}

fn s(v: &Json, k: &str) -> String {
    v.get(k).and_then(Json::as_str).unwrap_or("").to_owned()
}

/// The runs of a `/api/subagents` reply (`{ok, data: {runs: [...]}}`); a malformed body is no runs.
#[must_use]
pub fn parse_runs(body: &str) -> Vec<RunView> {
    let v: Json = serde_json::from_str(body).unwrap_or(Json::Null);
    let runs = v
        .pointer("/data/runs")
        .and_then(Json::as_array)
        .map_or(&[][..], Vec::as_slice);
    runs.iter()
        .map(|r| RunView {
            timed: TimedRun {
                name: s(r, "name"),
                done: r.get("done").and_then(Json::as_bool).unwrap_or(false),
                last_at: r.get("lastAt").and_then(Json::as_f64).unwrap_or(0.0),
                started_at: r.get("startedAt").and_then(Json::as_f64),
                ended_at: r.get("endedAt").and_then(Json::as_f64),
            },
            assignment: s(r, "assignment"),
            tools: r.get("tools").and_then(Json::as_u64).unwrap_or(0),
            steps: r
                .get("steps")
                .and_then(Json::as_array)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .map(|st| RunStep {
                    kind: s(st, "kind"),
                    tool: st.get("tool").and_then(Json::as_str).map(str::to_owned),
                    label: s(st, "label"),
                })
                .collect(),
        })
        .collect()
}

/// One delegation of a turn.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Delegation {
    /// The agent delegated to.
    pub agent: String,
    /// Fallback row when no assignments came.
    pub title: String,
    /// Which runs are this card's.
    pub batch: SubagentBatch,
    /// Every run in the session, as last polled.
    pub runs: Vec<RunView>,
}

impl Delegation {
    /// A card for a `subagent` event.
    #[must_use]
    pub fn new(
        agent: String,
        title: String,
        assignments: Vec<String>,
        names: Option<Vec<String>>,
    ) -> Self {
        Self {
            agent,
            title,
            batch: SubagentBatch {
                names,
                assignments,
                sole_card: true,
            },
            runs: Vec::new(),
        }
    }

    /// The head line.
    #[must_use]
    pub fn head(&self) -> String {
        let n = self.batch.assignments.len();
        if n > 1 {
            format!("Delegated to {} \u{b7} {n} subtasks", self.agent)
        } else {
            format!("Delegated to {}", self.agent)
        }
    }
}

/// The latest-step line of a run.
fn now_line(r: &RunView) -> String {
    r.steps.last().map_or_else(
        || "starting\u{2026}".to_owned(),
        |st| match (st.kind.as_str(), &st.tool) {
            ("tool", t) => format!("{} \u{b7} {}", t.as_deref().unwrap_or("tool"), st.label),
            _ => st.label.clone(),
        },
    )
}

/// `.sa-name`, `.sa-now`, `.sa-eta`, `.sa-meta`, inside the message's line height.
const NAME: TypeStyle = LABEL.line(1.68).spacing(0.07).weight(600.0).mono();
const NOW: TypeStyle = LABEL.line(1.68).spacing(0.07);
const META: TypeStyle = MICRO.line(1.68).spacing(0.07).mono();
/// `.sa-dot`, `.subagent-chev` of a run and `.sa-run-head`'s gap and padding.
const DOT: f32 = 7.0;
const CHEVRON: f32 = 12.0;
const GAP: f32 = 8.0;
const PAD: Vec2 = vec2(9.0, 6.0);

/// One run as its row shows it.
struct Row<'a> {
    id: Id,
    run: &'a RunView,
    now: String,
    eta: String,
    tools: String,
    /// The accessible name.
    name: String,
}

impl<'a> Row<'a> {
    fn new(id: Id, run: &'a RunView, samples: &[f64], now: f64) -> Self {
        let eta = run_eta(&run.timed, samples, now);
        // P-PROGRESS.3: a live run's ETA is opt-in; a finished run's length is a fact.
        let eta = if eta.live { String::new() } else { eta.label };
        let tools = format!(
            "{} tool{}",
            run.tools,
            if run.tools == 1 { "" } else { "s" }
        );
        let line = now_line(run);
        let mut name = format!("{} \u{b7} {line}", run.timed.name);
        if !eta.is_empty() {
            let _ = write!(name, " \u{b7} {eta}");
        }
        let _ = write!(name, " \u{b7} {tools}");
        Self {
            id: id.with(&run.timed.name),
            run,
            now: line,
            eta,
            tools,
            name,
        }
    }

    /// Everything but the latest-step line, borders included.
    fn fixed(&self, ui: &Ui) -> f32 {
        let w = |style: TypeStyle, t: &str| super::common::text_width(ui, style, t);
        let eta = if self.eta.is_empty() {
            0.0
        } else {
            w(META, &self.eta) + GAP
        };
        2.0 + PAD.x * 2.0
            + DOT
            + CHEVRON
            + GAP * 4.0
            + w(NAME, &self.run.timed.name)
            + eta
            + w(META, &self.tools)
    }

    fn width(&self, ui: &Ui) -> f32 {
        self.fixed(ui) + super::common::text_width(ui, NOW, &self.now)
    }

    #[expect(
        clippy::many_single_char_names,
        reason = "one box drawn top to bottom; x, w, p, g and l are its own names"
    )]
    fn show(&self, ui: &mut Ui, l: &Look) {
        let open = is_open(ui, self.id, Open::No);
        let bg = ui.painter().add(egui::Shape::Noop);
        let head_h = PAD.y * 2.0 + NAME.line_px();
        let width = ui.available_width();
        let (outer, _) = ui.allocate_exact_size(vec2(width, head_h + 2.0), Sense::hover());
        let r = ui.interact(outer.shrink(1.0), self.id, Sense::click());
        named(&r, Role::DisclosureTriangle, &self.name);
        ui.ctx()
            .accesskit_node_builder(self.id, |n| n.set_expanded(open == Open::Yes));
        let over = ui.painter().add(egui::Shape::Noop);
        let p = ui.painter();
        let mid = outer.center().y;
        let mut x = outer.left() + 1.0 + PAD.x;
        dot(ui, pos2(x + DOT / 2.0, mid), l, self.run.timed.done);
        x += DOT + GAP;
        let put = |x: f32, style: TypeStyle, text: &str, color, max: f32| {
            let g = style.one_line(ui.ctx(), text, color, max.max(0.0));
            let w = g.size().x;
            p.galley(pos2(x, mid - g.size().y / 2.0), g, color);
            w
        };
        let name = &self.run.timed.name;
        x += put(x, NAME, name, l.txt, width / 2.0) + GAP;
        put(x, NOW, &self.now, l.txt_3, width - self.fixed(ui));
        let mut right = outer.right() - 1.0 - PAD.x - CHEVRON;
        let at = Rect::from_center_size(pos2(right + CHEVRON / 2.0, mid), Vec2::splat(CHEVRON));
        // An open card turns every chevron in it (`.subagent.open .subagent-chev`), kept here.
        let turn = 1.0 + turned(ui.ctx(), self.id, open);
        chevron(p, at, turn, l.txt_4);
        for (text, color) in [(&self.tools, l.txt_4), (&self.eta, l.txt_4)] {
            if !text.is_empty() {
                right -= GAP + super::common::text_width(ui, META, text);
                put(right, META, text, color, f32::INFINITY);
            }
        }
        if r.hovered() || r.has_focus() {
            p.set(
                over,
                egui::Shape::rect_filled(outer.shrink(1.0), 7.0, l.bg_2),
            );
        }
        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            flip(ui, self.id, open);
        }
        if open == Open::Yes {
            self.steps(ui, l);
        }
        let all = outer.with_max_y(ui.cursor().top().max(outer.bottom()));
        ui.painter().set(
            bg,
            egui::Shape::Vec(vec![
                egui::Shape::rect_filled(all, 8.0, l.bg_1),
                egui::Shape::rect_stroke(all, 8.0, Stroke::new(1.0, l.line), StrokeKind::Inside),
            ]),
        );
    }

    /// `.sa-steps`: the assignment, then the recent steps.
    fn steps(&self, ui: &mut Ui, l: &Look) {
        let run = self.run;
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter()
            .rect_filled(line.shrink2(vec2(1.0, 0.0)), 0.0, l.line_soft);
        padded(ui, vec2(11.0, 3.0), |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let small = LABEL.line(1.45).spacing(0.07);
            if !run.assignment.is_empty() {
                ui.add_space(3.0);
                CAPTION
                    .line(1.45)
                    .spacing(0.07)
                    .label(ui, &run.assignment, l.txt_4);
                ui.add_space(3.0);
            }
            if run.steps.is_empty() {
                small.label(ui, "no activity yet", l.txt_3);
            }
            for st in &run.steps {
                step(ui, l, st, small);
            }
            ui.add_space(5.0);
        });
    }
}

/// `.sa-step`: a glyph, the tool and what it did, read out as one line.
fn step(ui: &mut Ui, l: &Look, st: &RunStep, style: TypeStyle) {
    const ICON: f32 = 11.0;
    let tool = st.tool.as_deref().filter(|_| st.kind == "tool");
    let name = tool.map_or_else(|| st.label.clone(), |t| format!("{t} {}", st.label));
    let icon = match st.kind.as_str() {
        "thinking" => "spark",
        "tool" => "bolt",
        _ => "info",
    };
    let color = if st.kind == "thinking" {
        l.txt_4
    } else {
        l.txt_3
    };
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = (ui.available_width() - ICON - 6.0).max(40.0);
    if let Some(t) = tool {
        let mono = MICRO.line(1.45).spacing(0.07).mono();
        job.append(t, 0.0, mono.format(ui.ctx(), l.cyan));
    }
    let mut words = style.format(ui.ctx(), color);
    words.italics = st.kind == "thinking";
    job.append(&st.label, if tool.is_some() { 6.0 } else { 0.0 }, words);
    let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let size = vec2(ui.available_width(), g.size().y);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    named(&r, Role::Label, &name);
    let p = ui.painter();
    let at = Rect::from_min_size(rect.min + vec2(0.0, 3.0), Vec2::splat(ICON));
    paint_icon(p, at, icon, alpha(color, 0.7));
    p.galley(rect.min + vec2(ICON + 6.0, 0.0), g, color);
}

/// `.sa-dot`: green once done, a breathing cyan while it works.
#[expect(clippy::fn_params_excessive_bools, reason = "the run's one flag")]
fn dot(ui: &Ui, center: egui::Pos2, l: &Look, done: bool) {
    let p = ui.painter();
    if done {
        p.circle_filled(center, DOT / 2.0, l.green);
        return;
    }
    let share = if reduced_motion(ui.ctx()) {
        1.0
    } else {
        super::common::animate(
            ui,
            egui::Rect::from_center_size(center, Vec2::splat(DOT)),
            60,
        );
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "a share of the pulse, 0 to 1"
        )]
        let t = (ui.input(|i| i.time) / 1.6).fract() as f32;
        0.775 - 0.225 * (t * std::f32::consts::TAU).cos()
    };
    let glow = BoxShadow {
        offset: Vec2::ZERO,
        blur: 6.0,
        spread: 0.0,
        color: alpha(l.cyan, share),
        inset: false,
    };
    let at = Rect::from_center_size(center, Vec2::splat(DOT));
    box_shadows(p, at, DOT / 2.0, [glow].iter());
    p.circle_filled(center, DOT / 2.0, alpha(l.cyan, share));
}

/// Draws the card; `now` is epoch ms.
pub fn card_ui(ui: &mut Ui, id: Id, d: &Delegation, now: f64) {
    let l = look(ui.ctx());
    let head = d.head();
    let n = d.batch.assignments.len();
    let rest = if n > 1 {
        format!(" \u{b7} {n} subtasks")
    } else {
        String::new()
    };
    let run = |text, style, color| Run { text, style, color };
    let runs = vec![
        run("Delegated to ", HEAD, l.txt_2),
        run(&d.agent, HEAD.weight(600.0), l.cyan),
        run(&rest, HEAD, l.txt_2),
    ];
    let samples: Vec<f64> = d
        .runs
        .iter()
        .filter_map(|r| run_length_ms(&r.timed))
        .collect();
    let rows: Vec<Row<'_>> = filter_runs_for_batch(&d.runs, &d.batch)
        .into_iter()
        .map(|r| Row::new(id, r, &samples, now))
        .collect();
    let tasks = if d.batch.assignments.is_empty() {
        std::slice::from_ref(&d.title)
    } else {
        &d.batch.assignments[..]
    };
    let width = if rows.is_empty() {
        tasks
            .iter()
            .map(|t| super::common::text_width(ui, ROW, t) + 22.0 + 18.0)
            .fold(0.0, f32::max)
    } else {
        rows.iter().map(|r| r.width(ui)).fold(0.0, f32::max)
    };
    let open = is_open(ui, id, Open::Yes);
    let pressed = Fold::new(id, &head, Lead::Clipboard, l.green, runs)
        .edge(l.cyan)
        .body_width(width)
        .max_height(320.0)
        .show(ui, open, |ui| {
            for r in &rows {
                ui.add_space(4.0);
                r.show(ui, l);
            }
            if rows.is_empty() {
                for t in tasks {
                    task(ui, l, t);
                }
                ui.add_space(4.0);
            }
        });
    if pressed {
        flip(ui, id, open);
    }
}

/// `.subagent-task`: an assignment before its run reported.
fn task(ui: &mut Ui, l: &Look, text: &str) {
    const ICON: f32 = 11.0;
    let all = ui.available_width();
    let g = ROW.wrapped(ui.ctx(), text, l.txt_3, (all - 22.0 - ICON - 7.0).max(40.0));
    let (rect, r) = ui.allocate_exact_size(vec2(all, g.size().y + 13.0), Sense::hover());
    named(&r, Role::Label, &format!("\u{203a} {text}"));
    let p = ui.painter();
    hairline(p, rect.with_max_y(rect.top() + 1.0), l.line_soft);
    let at = rect.min + vec2(11.0, 7.0);
    let icon = Rect::from_min_size(at + vec2(0.0, 2.0), Vec2::splat(ICON));
    paint_icon(p, icon, "chevron", l.txt_4);
    p.galley(at + vec2(ICON + 7.0, 0.0), g, l.txt_3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_runs_and_scopes_by_name() {
        let body = r#"{"ok":true,"data":{"runs":[{"name":"a","done":true,"lastAt":5,"startedAt":0,"endedAt":65000,"assignment":"x","tools":1,"steps":[{"kind":"tool","tool":"read","label":"a.ts"}]},{"name":"b","assignment":"y"}]}}"#;
        let mut d = Delegation::new(
            "task".into(),
            "t".into(),
            vec!["x".into()],
            Some(vec!["a".into()]),
        );
        d.runs = parse_runs(body);
        assert_eq!(d.runs.len(), 2);
        let mine = filter_runs_for_batch(&d.runs, &d.batch);
        assert_eq!(mine.len(), 1);
        assert_eq!(now_line(mine[0]), "read \u{b7} a.ts");
        assert_eq!(parse_runs("nope").len(), 0);
    }
}
