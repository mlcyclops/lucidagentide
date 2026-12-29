// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the directory, the inspect modal and Skill Studio. Pure layout: every press comes
//! back as an [`Act`] that `SkillsArea` acts on.

use egui::accesskit::Role;
use egui::{
    Align, Color32, CornerRadius, Frame, Id, Label, Layout, Modal, RichText, ScrollArea, Stroke,
    TextEdit, Ui, WidgetInfo,
};
use lucid_ui_kit::widgets::{button, icon_button, one_line_label, tooltip};

use super::dir::{SkillDirRow, counts, findings_text, groups};
use super::gov::{SCAN_AGAIN_TIP, Trust, readiness_checklist, trust_tip};
use super::left_out;
use super::{Candidate, Inspect, InspectView, Load, Studio, StudioBody, Window};
use crate::areas::AreaCtx;

/// Width of the inspect and Studio cards (`min(720px, 92vw)`).
const CARD_W: f32 = 720.0;
/// Gap between controls; the kit's box audit wants at least 6.
const GAP: f32 = 8.0;
/// Height of one directory row: a heading line and a description line.
const ROW_H: f32 = 46.0;
/// Height of a one-line card header with a button.
const HEAD_H: f32 = 30.0;

/// A press the area acts on after drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Toggle(usize),
    Inspect(usize),
    Rescan(usize),
    AskRemove(usize),
    Remove,
    CancelRemove,
    OpenStudio,
    CloseInspect,
    CloseStudio,
    Window(Window),
    Analyze,
    Codify(usize),
}

/// What one frame draws.
#[derive(Debug)]
pub(crate) struct State<'a> {
    pub(crate) rows: &'a [SkillDirRow],
    pub(crate) left_out: &'a left_out::LeftOut,
    pub(crate) load: &'a Load,
    pub(crate) confirm: Option<&'a str>,
    pub(crate) inspect: Option<&'a Inspect>,
    pub(crate) studio: Option<&'a mut Studio>,
}

/// A palette color, or `fallback` for a token egui cannot draw (a `color-mix`).
fn tok(ctx: &AreaCtx<'_>, name: &str, fallback: Color32) -> Color32 {
    ctx.palette().color(name).unwrap_or(fallback)
}

fn muted(ctx: &AreaCtx<'_>) -> Color32 {
    tok(ctx, "txt-3", Color32::GRAY)
}

/// Draws the directory and any open modal; returns the presses of this frame.
pub(crate) fn draw(ui: &mut Ui, ctx: &AreaCtx<'_>, st: &mut State<'_>) -> Vec<Act> {
    let mut acts = Vec::new();
    ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
    // The title is in the panel's head, drawn by the shell.
    one_line_label(ui, "directory & governance");
    ui.horizontal(|ui| {
        let r = button(ui, "Draft skills from recent work");
        if tooltip(
            r,
            "Skill Studio - analyze your recent work and draft new skills (each scanned before it saves)",
        )
        .clicked()
        {
            acts.push(Act::OpenStudio);
        }
        if *st.load == Load::Updating {
            ui.label(RichText::new("updating…").small().color(muted(ctx)));
        }
    });

    if let Some(name) = st.confirm {
        confirm_bar(ui, ctx, name, &mut acts);
    }

    match st.load {
        Load::Cold => {
            ui.label(RichText::new("Loading skills…").color(muted(ctx)));
        }
        load => {
            if let Load::Failed(why) = load {
                ui.label(RichText::new(why.as_str()).color(tok(ctx, "amber", Color32::YELLOW)));
            }
            directory(ui, ctx, st.rows, st.left_out, &mut acts);
        }
    }

    if let Some(i) = st.inspect {
        inspect_modal(ui, ctx, i, &mut acts);
    }
    if let Some(s) = st.studio.as_deref_mut() {
        studio_modal(ui, ctx, s, &mut acts);
    }
    acts
}

/// The Remove confirmation (the TS confirm toast: title, description, Remove and Cancel).
fn confirm_bar(ui: &mut Ui, ctx: &AreaCtx<'_>, name: &str, acts: &mut Vec<Act>) {
    Frame::group(ui.style())
        .stroke(Stroke::new(1.0, tok(ctx, "red", Color32::RED)))
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(w, ROW_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if button(ui, "Cancel").clicked() {
                        acts.push(Act::CancelRemove);
                    }
                    if button(ui, "Remove").clicked() {
                        acts.push(Act::Remove);
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        one_line_label(ui, &format!("Remove skill “{name}”?"));
                        ui.add(
                            Label::new(
                                RichText::new(
                                    "Deletes its folder from disk. This can't be undone.",
                                )
                                .small()
                                .color(muted(ctx)),
                            )
                            .truncate(),
                        );
                    });
                },
            );
        });
}

fn directory(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    rows: &[SkillDirRow],
    unused: &left_out::LeftOut,
    acts: &mut Vec<Act>,
) {
    let (active, total) = counts(rows);
    ui.label(
        RichText::new(format!(
            "Skills cost only a few metadata tokens until a task triggers them; the full body + resources load on invocation. {active} of {total} enabled."
        ))
        .small()
        .color(muted(ctx)),
    );
    let gs = groups(rows);
    if gs.is_empty() {
        ui.label(RichText::new("No skills discovered.").color(muted(ctx)));
        left_out::section(ui, ctx, unused);
        return;
    }
    let max_h = (ui.ctx().content_rect().height() * 0.6).max(200.0);
    ScrollArea::vertical()
        .max_height(max_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (root, group) in gs {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(root.label()).strong());
                    ui.label(
                        RichText::new(group.len().to_string())
                            .small()
                            .color(muted(ctx)),
                    );
                });
                for r in group {
                    let i = rows
                        .iter()
                        .position(|x| std::ptr::eq(x, r))
                        .expect("a grouped row comes from rows");
                    row(ui, ctx, i, r, acts);
                }
            }
            left_out::section(ui, ctx, unused);
        });
}

/// A rounded pill of exactly its text's size, painted directly so no layout can stretch it.
fn pill(ui: &mut Ui, text: &str, fg: Color32, bg: Color32, radius: u8) -> egui::Response {
    let galley = egui::WidgetText::from(RichText::new(text).small().strong()).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Small,
    );
    let pad = egui::vec2(7.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(radius), bg);
    ui.painter().galley(rect.min + pad, galley, fg);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    resp
}

/// What the trust label of a skill means; `scan_again` as the engine's answer has it.
fn tip(trust: Trust, scan_again: bool) -> &'static str {
    if scan_again {
        SCAN_AGAIN_TIP
    } else {
        trust_tip(trust)
    }
}

/// The trust pill (`.skdir-trust`).
fn trust_pill(ui: &mut Ui, ctx: &AreaCtx<'_>, trust: Trust, scan_again: bool) {
    let (fg, token) = match trust {
        Trust::Trusted => (tok(ctx, "green", Color32::GREEN), "green-dim"),
        Trust::Untrusted => (muted(ctx), "bg-3"),
        Trust::Suspicious => (tok(ctx, "amber", Color32::YELLOW), "amber-dim"),
        Trust::Quarantined => (tok(ctx, "red", Color32::RED), "red-dim"),
    };
    let bg = ctx
        .palette()
        .color(token)
        .unwrap_or_else(|| fg.gamma_multiply(0.18));
    let r = pill(ui, trust.as_str(), fg, bg, 255);
    tooltip(r, tip(trust, scan_again));
}

fn row(ui: &mut Ui, ctx: &AreaCtx<'_>, i: usize, r: &SkillDirRow, acts: &mut Vec<Act>) {
    let frame =
        Frame::group(ui.style()).stroke(Stroke::new(1.0, tok(ctx, "line", Color32::DARK_GRAY)));
    let frame = if r.enabled {
        frame
    } else {
        frame.multiply_with_opacity(0.6)
    };
    frame.show(ui, |ui| {
        let w = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(w, ROW_H),
            Layout::right_to_left(Align::Center),
            |ui| {
                row_actions(ui, ctx, i, r, acts);
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.horizontal(|ui| {
                        // The name leads and gives way first: it ellipsizes past 45% of the line.
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width() * 0.45);
                            ui.add(Label::new(RichText::new(&r.name).strong()).truncate());
                        });
                        trust_pill(ui, ctx, r.trust, r.scan_again);
                        ui.scope(|ui| {
                            ui.set_max_width(ui.available_width() * 0.4);
                            ui.add(
                                Label::new(RichText::new(&r.invocation).code())
                                    .truncate()
                                    .show_tooltip_when_elided(true),
                            );
                        });
                        let ready = readiness_checklist(&r.name, &r.description, r.trust, None);
                        let ok = ready.iter().filter(|x| x.ok).count();
                        let tip: Vec<String> = ready
                            .iter()
                            .map(|x| format!("{} {}", if x.ok { "ok:" } else { "no:" }, x.label))
                            .collect();
                        let resp = ui.label(
                            RichText::new(format!("{ok}/{}", ready.len()))
                                .small()
                                .color(muted(ctx)),
                        );
                        tooltip(
                            resp,
                            &format!("Deployment readiness (advisory)|{}", tip.join("\n")),
                        );
                        if let Some(f) = findings_text(r.findings) {
                            ui.label(RichText::new(f).small().color(tok(
                                ctx,
                                "amber",
                                Color32::YELLOW,
                            )));
                        }
                    });
                    let desc = if r.description.is_empty() {
                        "-"
                    } else {
                        &r.description
                    };
                    ui.add(
                        Label::new(RichText::new(desc).color(tok(
                            ctx,
                            "txt-2",
                            Color32::LIGHT_GRAY,
                        )))
                        .truncate()
                        .show_tooltip_when_elided(true),
                    );
                });
            },
        );
    });
}

/// `rowActions`, drawn right to left: Remove, Re-scan, Inspect, then the toggle or locked pill.
fn row_actions(ui: &mut Ui, ctx: &AreaCtx<'_>, i: usize, r: &SkillDirRow, acts: &mut Vec<Act>) {
    if r.removable
        && icon_button(
            ui,
            "Remove",
            &format!("Remove {}|Remove this skill (deletes its folder)", r.name),
        )
        .clicked()
    {
        acts.push(Act::AskRemove(i));
    }
    if r.file_backed
        && icon_button(
            ui,
            "Re-scan",
            &format!(
                "Re-scan {}|Re-scan through the fail-closed security gate",
                r.name
            ),
        )
        .clicked()
    {
        acts.push(Act::Rescan(i));
    }
    if icon_button(
        ui,
        "Inspect",
        &format!(
            "Inspect {}|Inspect the skill body + bundled resources (as data)",
            r.name
        ),
    )
    .clicked()
    {
        acts.push(Act::Inspect(i));
    }
    if r.enableable {
        let (label, tip) = if r.enabled {
            ("On", "Disable|Stop offering + loading this skill")
        } else {
            ("Off", "Enable|Offer + load this skill")
        };
        let resp = button(ui, label);
        // The visible text is On/Off; the accessible name says which skill it switches.
        let name = format!("{label}: {}", r.name);
        let on = r.enabled;
        resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, &name));
        if tooltip(resp, tip).clicked() {
            acts.push(Act::Toggle(i));
        }
    } else {
        let red = tok(ctx, "red", Color32::RED);
        let bg = ctx
            .palette()
            .color("red-dim")
            .unwrap_or_else(|| red.gamma_multiply(0.18));
        let r2 = pill(ui, "locked", red, bg, 4);
        tooltip(
            r2,
            &format!(
                "The engine does not allow enabling this skill. {}",
                tip(r.trust, r.scan_again)
            ),
        );
    }
}

/// A header row with a title on the left and a named close button on the right.
fn modal_head(ui: &mut Ui, title: impl FnOnce(&mut Ui)) -> bool {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let c = icon_button(ui, "x", "Close").clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), title);
            c
        })
        .inner
    })
    .inner
}

fn inspect_modal(ui: &mut Ui, ctx: &AreaCtx<'_>, i: &Inspect, acts: &mut Vec<Act>) {
    let resp = Modal::new(Id::NULL.with("lucid-skills-inspect")).show(ui.ctx(), |ui| {
        ui.set_width(CARD_W.min(ui.ctx().content_rect().width() * 0.92));
        ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
        match i {
            Inspect::Loading(name) => {
                let close = modal_head(ui, |ui| {
                    one_line_label(ui, name);
                });
                ui.label(RichText::new("Loading…").color(muted(ctx)));
                close
            }
            Inspect::Shown(v) => inspect_body(ui, ctx, v),
        }
    });
    if resp.inner || resp.should_close() {
        acts.push(Act::CloseInspect);
    }
}

/// `renderSkillInspect`.
fn inspect_body(ui: &mut Ui, ctx: &AreaCtx<'_>, v: &InspectView) -> bool {
    if !v.ok {
        let close = modal_head(ui, |_| {});
        ui.label(
            RichText::new(format!(
                "Could not inspect “{}”: {}.",
                v.name,
                v.reason.as_deref().unwrap_or("unavailable")
            ))
            .color(muted(ctx)),
        );
        return close;
    }
    let trust = v.trust.unwrap_or(Trust::Untrusted);
    let close = modal_head(ui, |ui| {
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width() * 0.5);
            ui.add(Label::new(RichText::new(&v.name).strong()).truncate());
        });
        trust_pill(ui, ctx, trust, v.scan_again);
        one_line_label(ui, v.root.map_or("", |r| r.label()));
    });
    if let Some(p) = &v.provenance {
        ui.label(RichText::new(p.as_str()).small().color(muted(ctx)));
    }
    // What the engine's label means, shown for every label: this crate does not decide which
    // labels lock enabling (ADR-R001 amendment 1).
    ui.label(
        RichText::new(tip(trust, v.scan_again))
            .small()
            .color(muted(ctx)),
    );
    // The description is passed empty here, so the description check always fails.
    for item in readiness_checklist(&v.name, "", trust, v.body.as_deref()) {
        let (mark, color) = if item.ok {
            ("ok:", tok(ctx, "txt-2", Color32::LIGHT_GRAY))
        } else {
            ("no:", tok(ctx, "amber", Color32::YELLOW))
        };
        ui.label(
            RichText::new(format!("{mark} {}", item.label))
                .small()
                .color(color),
        );
    }
    ui.label(
        RichText::new("Skill body: shown as data, never run as instructions.")
            .small()
            .color(muted(ctx)),
    );
    let max_h = ui.ctx().content_rect().height() * 0.4;
    Frame::group(ui.style())
        .fill(tok(ctx, "bg-0", Color32::BLACK))
        .show(ui, |ui| {
            ScrollArea::vertical()
                .id_salt("lucid-skills-inspect-body")
                .max_height(max_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    // Untrusted data: plain monospace text, never markdown, never a link.
                    ui.add(
                        Label::new(
                            RichText::new(v.body.as_deref().unwrap_or_default())
                                .monospace()
                                .color(tok(ctx, "txt-2", Color32::LIGHT_GRAY)),
                        )
                        .wrap(),
                    );
                });
        });
    ui.label(RichText::new("Bundled resources").strong());
    if v.resources.is_empty() {
        ui.label(RichText::new("No bundled resources.").color(muted(ctx)));
    }
    for (dir, files) in &v.resources {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{dir}/")).strong());
            for f in files {
                ui.label(RichText::new(f).code());
            }
        });
    }
    close
}

fn studio_modal(ui: &mut Ui, ctx: &AreaCtx<'_>, s: &mut Studio, acts: &mut Vec<Act>) {
    let resp = Modal::new(Id::NULL.with("lucid-skills-studio")).show(ui.ctx(), |ui| {
        ui.set_width(CARD_W.min(ui.ctx().content_rect().width() * 0.92));
        ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
        let close = modal_head(ui, |ui| {
            ui.label(RichText::new("Skill Studio").strong());
            one_line_label(ui, "draft skills from your recent work");
        });
        ui.horizontal(|ui| {
            for (w, label) in [(Window::Today, "Today"), (Window::Week, "Past 7 days")] {
                if ui.selectable_label(s.window == w, label).clicked() {
                    acts.push(Act::Window(w));
                }
            }
            if button(ui, "Analyze").clicked() {
                acts.push(Act::Analyze);
            }
        });
        studio_body(ui, ctx, &mut s.body, acts);
        close
    });
    if resp.inner || resp.should_close() {
        acts.push(Act::CloseStudio);
    }
}

fn studio_body(ui: &mut Ui, ctx: &AreaCtx<'_>, body: &mut StudioBody, acts: &mut Vec<Act>) {
    let note = |ui: &mut Ui, t: &str| {
        ui.label(RichText::new(t).color(muted(ctx)));
    };
    match body {
        StudioBody::Intro => note(
            ui,
            "Pick a window and Analyze - LUCID reads your recent sessions, AI-authored code, and loop outcomes, then drafts candidate skills with your most-used model. Each is scanned before it can be saved; you review + edit before codifying.",
        ),
        StudioBody::Analyzing(w) => note(
            ui,
            &format!(
                "Analyzing your {}…",
                if *w == Window::Today { "day" } else { "week" }
            ),
        ),
        StudioBody::Empty(model) => note(
            ui,
            &format!(
                "No skill candidates{}. Try the wider window, or do more work first.",
                model
                    .as_ref()
                    .map(|m| format!(" (model: {m})"))
                    .unwrap_or_default()
            ),
        ),
        StudioBody::Candidates(model, cands) => {
            ui.label(format!(
                "{} candidate(s) from {model} - review + edit, then Codify. Each is scanned before it saves; a flagged draft is blocked.",
                cands.len()
            ));
            let max_h = ui.ctx().content_rect().height() * 0.55;
            ScrollArea::vertical()
                .id_salt("lucid-skills-studio-cands")
                .max_height(max_h)
                .min_scrolled_height(max_h.min(320.0))
                .show(ui, |ui| {
                    for (i, c) in cands.iter_mut().enumerate() {
                        candidate(ui, ctx, i, c, acts);
                    }
                });
        }
    }
}

/// `renderStudioCandidate`. Every field is model output, drawn as plain text.
fn candidate(ui: &mut Ui, ctx: &AreaCtx<'_>, i: usize, c: &mut Candidate, acts: &mut Vec<Act>) {
    Frame::group(ui.style())
        .stroke(Stroke::new(1.0, tok(ctx, "line", Color32::DARK_GRAY)))
        .show(ui, |ui| {
            let w = ui.available_width();
            ui.allocate_ui_with_layout(
                egui::vec2(w, HEAD_H),
                Layout::right_to_left(Align::Center),
                |ui| {
                    let label = if c.codified { "Codified" } else { "Codify" };
                    let resp = ui.add_enabled(!c.codified && !c.busy, egui::Button::new(label));
                    if tooltip(resp, "Scan through the security gate + save this skill").clicked() {
                        acts.push(Act::Codify(i));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(RichText::new(&c.name).strong()).truncate());
                    });
                },
            );
            ui.label(&c.description);
            if let Some(r) = &c.rationale {
                ui.label(RichText::new(r.as_str()).small().color(muted(ctx)));
            }
            let name = format!("Skill body: {}", c.name);
            let resp = ui.add(
                TextEdit::multiline(&mut c.body)
                    .code_editor()
                    .desired_rows(8)
                    .desired_width(f32::INFINITY)
                    .interactive(!c.codified),
            );
            resp.widget_info(|| WidgetInfo::labeled(Role::MultilineTextInput, true, &name));
        });
}
