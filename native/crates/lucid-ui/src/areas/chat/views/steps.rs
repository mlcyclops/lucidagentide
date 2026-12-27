// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The tool step window of an assistant turn (`tool_describe.ts`, `tool_fold.ts`): each call in
//! plain words, neighbouring short and repeated calls folded into a summary line, long and open calls on their
//! own row with their duration, and the arguments under a chevron.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use egui::{Id, Ui};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::hairline;
use lucid_ui_kit::parts::thread::{Fold, Lead, Open, Run};
use lucid_ui_kit::type_scale::{CODE_SMALL, LABEL, SMALL};

use super::super::answer::phase_icon;
use super::super::steps::{
    FateInput, QUICK_MS, RESTORED_FAILS_TITLE, StepFate, ToolCall, describe_tool, fold_summary,
    step_fate, step_key,
};
use super::super::subagent::human_ms;
use super::super::toolfail::ToolFailEntry;
use super::super::transcript::ToolStep;
use super::common::{FoldRow, HEAD, ROW, RowState, flip, is_open, padded, tool_code};
use super::judgment::TurnPhase;
use super::toolfail::{list_ui, list_width};
use lucid_base::number::to_fixed;

/// One row of the window.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    /// Index into the turn's steps.
    pub index: usize,
    /// The plain-words line.
    pub doing: String,
    /// "1 s", "running", "failed".
    pub state: String,
}

/// Calls folded into one summary line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepFold {
    /// [`fold_summary`] of the quick and processing calls.
    pub text: String,
    /// Some of them ran to an end ("summary"); else the line only counts what is processing.
    pub quick: bool,
    /// The calls: index into the turn's steps and plain-words line.
    pub calls: Vec<(usize, String)>,
}

/// One line of the window.
#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::exhaustive_enums, reason = "a row or a fold of them")]
pub enum StepLine {
    /// Neighbouring calls behind one summary.
    Fold(StepFold),
    /// A call of its own.
    Row(StepRow),
}

/// Sorts `steps` into lines in call order. `waits` says that an open call is too young for a row
/// ([`QUICK_MS`]); it then shows only in the window's head.
#[must_use]
pub fn window(steps: &[ToolStep], waits: &dyn Fn(usize) -> bool) -> Vec<StepLine> {
    let mut seen = HashSet::new();
    let mut lines: Vec<StepLine> = Vec::new();
    // What the last line folds, while it is a fold.
    let (mut quick, mut processing) = (Vec::new(), 0.0);
    for (index, s) in steps.iter().enumerate() {
        let d = describe_tool(&ToolCall {
            name: s.label(),
            title: Some(&s.detail),
            intent: s.intent.as_deref(),
            input: s.input.as_deref(),
            ..ToolCall::default()
        });
        let key = step_key(s.label(), s.input.as_deref(), s.intent.as_deref());
        let redundant = !key.is_empty() && !seen.insert(key);
        let state = match (s.ok, s.elapsed_ms) {
            (None, _) if waits(index) => continue,
            (None, _) => "running".to_owned(),
            (Some(false), _) => "failed".to_owned(),
            (Some(true), Some(ms)) => human_ms(ms),
            (Some(true), None) => "done".to_owned(),
        };
        let fate = if s.ok.is_none() {
            StepFate::Row
        } else {
            step_fate(&FateInput {
                informative: d.informative,
                redundant,
                ok: s.ok,
                elapsed_ms: s.elapsed_ms,
            })
        };
        if fate == StepFate::Row {
            lines.push(StepLine::Row(StepRow {
                index,
                doing: d.doing,
                state,
            }));
            continue;
        }
        if !matches!(lines.last(), Some(StepLine::Fold(_))) {
            (quick, processing) = (Vec::new(), 0.0);
            lines.push(StepLine::Fold(StepFold::default()));
        }
        if fate == StepFate::Quick {
            quick.push(s.label());
        } else {
            processing += 1.0;
        }
        if let Some(StepLine::Fold(f)) = lines.last_mut() {
            f.calls.push((index, d.doing));
            f.text = fold_summary(&quick, processing);
            f.quick = !quick.is_empty();
        }
    }
    lines
}

/// The head of a settled window: "12 steps \u{b7} 3 files \u{b7} 1 failed \u{b7} 4.2s".
#[must_use]
pub fn settled_head(steps: &[ToolStep], took_ms: Option<f64>) -> String {
    let mut out = format!("{} step{}", steps.len(), plural(steps.len()));
    let files: HashSet<&str> = steps
        .iter()
        .filter(|s| writes(s.label()) && !s.detail.trim().is_empty())
        .map(|s| s.detail.trim())
        .collect();
    if !files.is_empty() {
        let _ = write!(out, " \u{b7} {} file{}", files.len(), plural(files.len()));
    }
    let failed = steps.iter().filter(|s| s.ok == Some(false)).count();
    if failed > 0 {
        let _ = write!(out, " \u{b7} {failed} failed");
    }
    if let Some(secs) = took_ms.map(|ms| ms / 1000.0).filter(|s| *s >= 0.05) {
        let secs = if secs < 10.0 {
            to_fixed(secs, 1)
        } else {
            to_fixed(secs.round(), 0)
        };
        let _ = write!(out, " \u{b7} {secs}s");
    }
    out
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// app.ts: `/edit|write|notebook|patch|apply|create/i`.
fn writes(tool: &str) -> bool {
    let n = tool.to_lowercase();
    ["edit", "write", "notebook", "patch", "apply", "create"]
        .iter()
        .any(|w| n.contains(w))
}

/// Draws the window for `steps`; `id` must be unique to the turn. Open while the turn runs, its one-line
/// summary after.
pub fn steps_ui(ui: &mut Ui, id: Id, steps: &[ToolStep], phase: TurnPhase, took_ms: Option<f64>) {
    let Some(last) = steps.last() else {
        return;
    };
    let live = phase == TurnPhase::Live;
    let id = id.with(live);
    let head = if live {
        let d = describe_tool(&ToolCall {
            name: last.label(),
            title: Some(&last.detail),
            intent: last.intent.as_deref(),
            input: last.input.as_deref(),
            ..ToolCall::default()
        });
        if d.informative {
            d.doing
        } else {
            "Processing\u{2026}".to_owned()
        }
    } else {
        settled_head(steps, took_ms)
    };
    let time = ui.input(|i| i.time);
    let lines = window(steps, &|index| live && waits(ui, id, index, time));
    // How long each open call has run, counted from the first frame that saw it.
    let ran: HashMap<usize, String> = steps
        .iter()
        .enumerate()
        .filter(|(_, s)| live && s.ok.is_none())
        .filter_map(|(i, _)| {
            let since = ui.data(|d| d.get_temp::<f64>(id.with(("since", i))))?;
            Some((i, human_ms((time - since) * 1000.0)))
        })
        .collect();
    let drawn = draw_list(ui, id, steps, &lines, &ran, phase);
    let frame = Frame {
        id,
        head: &head,
        phase,
        width: rows_width(ui, &drawn),
    };
    window_ui(ui, &frame, steps, &drawn, |_| {});
}

/// The step window of a restored turn (`restoredTurnHtml`): collapsed under `head`, a row per call with
/// what was recorded of it, then the calls that failed. `id` must be unique to the turn.
///
/// The rows exist only while the window is open. `measured` keeps how wide they want to be, and the
/// pixels per point that was measured at: the closed window is that wide too.
pub(in super::super) fn restored_ui(
    ui: &mut Ui,
    id: Id,
    head: &str,
    steps: &[ToolStep],
    fails: &[ToolFailEntry],
    measured: &mut Option<(f32, f32)>,
) {
    /// More than the head's height.
    const HEAD_ROOM: f32 = 48.0;
    let pad = egui::vec2(11.0, 8.0);
    let open = is_open(ui, id, Open::No) == Open::Yes;
    let place =
        egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), HEAD_ROOM));
    let ppp = ui.ctx().pixels_per_point();
    let known = measured
        .filter(|(at, _)| at.to_bits() == ppp.to_bits())
        .map(|(_, width)| width);
    // A closed window that is out of sight is measured when it comes into view.
    let measure = known.is_none() && (open || ui.is_rect_visible(place));
    let drawn = if open || measure {
        restored_rows(ui, id, steps)
    } else {
        Vec::new()
    };
    if measure {
        let mut width = rows_width(ui, &drawn);
        if !fails.is_empty() {
            width = width.max(list_width(ui, fails) + pad.x * 2.0);
        }
        *measured = Some((ppp, width));
    }
    let frame = Frame {
        id,
        head,
        phase: TurnPhase::Settled,
        width: measured.map_or(0.0, |(_, width)| width),
    };
    window_ui(ui, &frame, steps, &drawn, |ui| {
        if fails.is_empty() {
            return;
        }
        if !steps.is_empty() {
            rule(ui);
        }
        padded(ui, pad, |ui| {
            list_ui(ui, id.with("fails"), RESTORED_FAILS_TITLE, fails);
        });
    });
}

/// A row per restored call.
fn restored_rows<'a>(ui: &Ui, id: Id, steps: &'a [ToolStep]) -> Vec<Drawn<'a>> {
    let l = look(ui.ctx());
    steps
        .iter()
        .enumerate()
        .map(|(index, s)| {
            let id = id.with(("row", index));
            let (tool, detail) = (s.label(), s.detail.as_str());
            let name = if detail.is_empty() {
                tool.to_owned()
            } else {
                format!("{tool} \u{b7} {detail}")
            };
            Drawn {
                row: FoldRow {
                    id,
                    name,
                    icon: "spark",
                    runs: vec![
                        Run {
                            text: tool,
                            style: ROW.weight(600.0),
                            color: l.cyan,
                        },
                        Run {
                            text: detail,
                            style: ROW,
                            color: l.txt_3,
                        },
                    ],
                    // Its outcome was not recorded.
                    state: None,
                    indent: 0.0,
                    open: is_open(ui, id, Open::No),
                },
                index: Some(index),
                doing: detail,
            }
        })
        .collect()
}

/// The width the widest of `drawn` wants.
fn rows_width(ui: &Ui, drawn: &[Drawn<'_>]) -> f32 {
    drawn.iter().map(|d| d.row.width(ui)).fold(0.0, f32::max)
}

/// The box around a turn's step rows.
struct Frame<'a> {
    id: Id,
    head: &'a str,
    phase: TurnPhase,
    /// The width its body wants, open or not.
    width: f32,
}

/// Draws `drawn` in the folding window `frame`, and `tail` under the rows.
fn window_ui(
    ui: &mut Ui,
    frame: &Frame<'_>,
    steps: &[ToolStep],
    drawn: &[Drawn<'_>],
    tail: impl FnOnce(&mut Ui),
) {
    let l = look(ui.ctx());
    let (id, head) = (frame.id, frame.head);
    let live = frame.phase == TurnPhase::Live;
    let open = is_open(ui, id, if live { Open::Yes } else { Open::No });
    let count = steps.len().to_string();
    let window = Fold::new(
        id,
        head,
        Lead::Icon("spark"),
        if live { l.accent_2 } else { l.green },
        vec![Run {
            text: head,
            style: HEAD,
            color: if live { l.txt_2 } else { l.txt_3 },
        }],
    )
    .count(live.then_some(count.as_str()))
    .body_width(frame.width)
    .max_height(ui.ctx().content_rect().height() * 0.7);
    let window = if live { window.follow() } else { window };
    let pressed = window.show(ui, open, |ui| {
        for d in drawn {
            step(
                ui,
                &d.row,
                steps.get(d.index.unwrap_or(usize::MAX)),
                d.doing,
            );
        }
        tail(ui);
    });
    if pressed {
        flip(ui, id, open);
    }
}

/// A line ready to draw: a call's row, or the summary of a fold (no index).
struct Drawn<'a> {
    row: FoldRow<'a>,
    index: Option<usize>,
    doing: &'a str,
}

/// The rows of `lines`, a fold's calls after it while it is open.
fn draw_list<'a>(
    ui: &Ui,
    id: Id,
    steps: &'a [ToolStep],
    lines: &'a [StepLine],
    ran: &'a HashMap<usize, String>,
    phase: TurnPhase,
) -> Vec<Drawn<'a>> {
    let l = look(ui.ctx());
    let run = |text, strong, color| Run {
        text,
        style: if strong { ROW.weight(600.0) } else { ROW },
        color,
    };
    let call = |index: usize, name: String, doing: &'a str, state, indent, salt: &str| {
        let id = id.with((salt, index));
        let tool = steps.get(index).map_or("", ToolStep::label);
        Drawn {
            row: FoldRow {
                id,
                name,
                icon: phase_icon(tool),
                runs: vec![run(tool, true, l.cyan), run(doing, false, l.txt_3)],
                state,
                indent,
                open: is_open(ui, id, Open::No),
            },
            index: Some(index),
            doing,
        }
    };
    let mut out = Vec::new();
    for line in lines {
        match line {
            StepLine::Row(r) => {
                let state = match steps.get(r.index).and_then(|s| s.ok) {
                    None if phase == TurnPhase::Live => {
                        RowState::Running(ran.get(&r.index).map_or("", String::as_str))
                    }
                    // It never got its report: say so instead of spinning on.
                    None => RowState::Unknown,
                    Some(true) => RowState::Done(&r.state),
                    Some(false) => RowState::Failed,
                };
                let mut name = format!("{} \u{b7} {}", r.doing, r.state);
                if let RowState::Running(ran) = state
                    && !ran.is_empty()
                {
                    name = format!("{name} {ran}");
                }
                out.push(call(r.index, name, &r.doing, Some(state), 0.0, "row"));
            }
            StepLine::Fold(f) => {
                let first = f.calls.first().map_or(0, |c| c.0);
                let fold_id = id.with(("fold", first));
                let open = is_open(ui, fold_id, Open::No);
                let word = if f.quick {
                    run("summary", true, l.cyan)
                } else {
                    run("processing", true, l.txt_4)
                };
                out.push(Drawn {
                    row: FoldRow {
                        id: fold_id,
                        name: f.text.clone(),
                        icon: "check",
                        runs: vec![word, run(&f.text, false, l.txt_3)],
                        state: None,
                        indent: 0.0,
                        open,
                    },
                    index: None,
                    doing: "",
                });
                if open == Open::Yes {
                    out.extend(
                        f.calls
                            .iter()
                            .map(|(i, doing)| call(*i, doing.clone(), doing, None, 13.0, "folded")),
                    );
                }
            }
        }
    }
    out
}

/// Whether an open call is younger than [`QUICK_MS`]. Most calls end before and fold, so the window does
/// not flicker with them.
fn waits(ui: &Ui, id: Id, index: usize, now: f64) -> bool {
    let since = ui.data_mut(|d| *d.get_temp_mut_or(id.with(("since", index)), now));
    let left = QUICK_MS / 1000.0 - (now - since);
    if left > 0.0 {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    left > 0.0
}

/// A step's row and, when open, what it is, its arguments and the code it wrote.
fn step(ui: &mut Ui, row: &FoldRow<'_>, step: Option<&ToolStep>, doing: &str) {
    let open = row.open;
    if row.show(ui) {
        flip(ui, row.id, open);
    }
    let Some(s) = step.filter(|_| open == Open::Yes) else {
        return;
    };
    let l = look(ui.ctx());
    let ground = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().min;
    let width = ui.available_width();
    padded(ui, egui::vec2(12.0, 6.0), |ui| {
        // A restored call may have no detail.
        if !doing.is_empty() {
            SMALL.label(ui, doing, l.txt_3);
        }
        CODE_SMALL.label(ui, &format!("Tool: {}", s.label()), l.txt_4);
    });
    if let Some(args) = s.input.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
        rule(ui);
        egui::ScrollArea::vertical()
            .id_salt(row.id.with("args"))
            .max_height(220.0)
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                padded(ui, egui::vec2(12.0, 8.0), |ui| {
                    LABEL.line(1.5).mono().label(ui, args, l.txt_2);
                });
            });
    }
    if let Some(code) = s.code.as_ref().filter(|c| c.shows()) {
        rule(ui);
        tool_code(ui, row.id.with("code"), code);
    }
    let all = egui::Rect::from_min_max(top, egui::pos2(top.x + width, ui.cursor().top()));
    ui.painter()
        .set(ground, egui::Shape::rect_filled(all, 0.0, l.bg_0));
}

fn rule(ui: &mut Ui) {
    let size = egui::vec2(ui.available_width(), 1.0);
    let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    hairline(ui.painter(), r, look(ui.ctx()).line_soft);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, input: &str, ok: Option<bool>, ms: Option<f64>) -> ToolStep {
        ToolStep::new(None, name, "", Some(input.to_owned()), None).settled(ok, ms)
    }

    #[test]
    fn short_calls_fold_and_long_and_open_calls_get_rows_in_call_order() {
        let steps = [
            step("read", "a.ts", Some(true), Some(200.0)),
            step("read", "b.ts", Some(true), Some(300.0)),
            step("bash", "cargo test", Some(true), Some(65_000.0)),
            step("read", "a.ts", Some(true), Some(100.0)),
            step("bash", "ls", None, None),
        ];
        let shown = |waits: bool| -> Vec<String> {
            window(&steps, &|_| waits)
                .into_iter()
                .map(|l| match l {
                    StepLine::Fold(f) => f.text,
                    StepLine::Row(r) => r.state,
                })
                .collect()
        };
        assert_eq!(
            shown(false),
            ["Read 2 files", "1 m 5 s", "Processing (1)", "running"]
        );
        // A call that just started shows in the head only.
        assert_eq!(shown(true), ["Read 2 files", "1 m 5 s", "Processing (1)"]);
    }

    #[test]
    fn a_settled_window_sums_up_its_steps() {
        let mut edit = step("edit", "x", Some(true), Some(20.0));
        edit.detail = "src/a.ts".to_owned();
        let steps = [edit, step("bash", "ls", Some(false), Some(10.0))];
        assert_eq!(
            settled_head(&steps, Some(4_230.0)),
            "2 steps \u{b7} 1 file \u{b7} 1 failed \u{b7} 4.2s"
        );
        assert_eq!(settled_head(&steps[1..], None), "1 step \u{b7} 1 failed");
    }
}
