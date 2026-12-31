// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the jobs area: the tile, its hover card, the sheet and the form. Every press
//! becomes an [`Action`] the area applies after the frame's drawing.

use egui::{
    Align, Button, Checkbox, Color32, ComboBox, DragValue, Frame, Layout, Modal, RichText, Role,
    ScrollArea, Sense, TextEdit, Ui, Vec2, WidgetInfo, vec2,
};
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::widgets::{clipboard_menu, field_id, icon_button, one_line_label, text_field};

use super::cron::DOW;
use super::report::{OWN_MODEL, REPORT_LABEL, Reports};
use super::view::{self, CadenceKind, Fill, Missed};
use super::{Action, AreaCtx, JobsArea, Sheet};
use crate::areas::fleet::sched::cron::FixedZone;
use crate::areas::settings::form::clicked_once;

/// The sheet's widest size.
const SHEET_W: f32 = 680.0;
/// One hover grid cell.
/// One hover grid cell; wide enough that the "today" head fits its column.
const CELL: Vec2 = vec2(22.0, 7.0);

fn color(ctx: &AreaCtx<'_>, token: &str, fallback: Color32) -> Color32 {
    ctx.palette().color(token).unwrap_or(fallback)
}

/// Shown while times are drawn at UTC (the system zone cannot be read), since the engine
/// fires cron at local time and the two can disagree by hours.
pub(super) const UTC_NOTE: &str = "Times are shown in UTC.";
/// Added to the form while [`UTC_NOTE`] shows: what is typed is not a UTC time.
const SCHEDULE_NOTE: &str = "The schedule you enter is in this computer's local time, not UTC.";

/// The whole area: a heading, the tile (or its honest empty and error states), the sheet.
pub(super) fn area(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    a: &mut JobsArea,
    now: i64,
    tz: i32,
    zone: Option<&str>,
) -> Vec<Action> {
    let mut out = Vec::new();
    one_line_label(
        ui,
        "The jobs tile of the right rail lives here until the shell has a metrics rail.",
    );
    if let Some(zone) = zone {
        one_line_label(ui, zone);
    }
    ui.add_space(8.0);
    match (&a.data, view::jobs_tile(a.data.as_ref(), now, tz)) {
        (Some(d), Some(t)) => {
            let r = tile(ui, ctx, &t, d, now, tz, zone);
            a.opener = Some(r.id);
            if r.clicked() {
                out.push(Action::Open);
            }
        }
        (Some(_), None) => {
            one_line_label(ui, "No scheduled jobs yet.");
            let r = ui.button("Add a scheduled job");
            a.opener = Some(r.id);
            if r.clicked() {
                out.push(Action::Open);
            }
        }
        (None, _) => match &a.list_error {
            Some(e) => {
                one_line_label(
                    ui,
                    &format!(
                        "Scheduled jobs are unavailable: {}.",
                        e.trim_end_matches('.')
                    ),
                );
            }
            None => {
                one_line_label(ui, "Loading scheduled jobs\u{2026}");
            }
        },
    }
    // A frame after the close, when the sheet no longer holds the input back from the tile.
    if a.sheet.is_none() && std::mem::take(&mut a.focus_back) {
        if let Some(id) = a.opener {
            ui.memory_mut(|m| m.request_focus(id));
        }
        ui.ctx().request_repaint();
    }
    if a.opening.is_some() {
        one_line_label(ui, "Opening scheduled jobs\u{2026}");
    }
    if let Some(sh) = a.sheet.as_mut() {
        let r = Modal::new(ui.scope_id().with("jobs_sheet"))
            .show(ui.ctx(), |ui| sheet(ui, ctx, sh, now, tz, zone, &mut out));
        // `should_close` also fires for presses on parts of the sheet outside the modal area's
        // hit rect (the form's Save and Cancel): close only on Esc or a press off the card.
        let esc =
            r.is_top_modal && !r.any_popup_open && ui.input(|i| i.key_pressed(egui::Key::Escape));
        let off_card = r.backdrop_response.clicked()
            && r.backdrop_response
                .interact_pointer_pos()
                .is_some_and(|p| !r.response.rect.contains(p));
        if esc || off_card {
            out.push(Action::Close);
        }
    }
    out
}

/// The tile: value over label, attention ring, the week card on hover. True when pressed.
fn tile(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    t: &view::Tile,
    d: &view::JobsData,
    now: i64,
    tz: i32,
    zone: Option<&str>,
) -> egui::Response {
    let stroke = if t.attn {
        (1.5, color(ctx, "amber", Color32::YELLOW))
    } else {
        (1.0, color(ctx, "line", Color32::GRAY))
    };
    let text = RichText::new(format!("{}\n{}", t.n, t.label));
    let resp = ui.add(Button::new(text).stroke(stroke).min_size(vec2(88.0, 48.0)));
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Scheduled jobs"));
    resp.on_hover_ui(|ui| hover_card(ui, ctx, d, now, tz, zone))
}

/// The hover card (`jobsHoverHtml`): the 7 by 24 grid, the next five runs, the summary.
fn hover_card(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    d: &view::JobsData,
    now: i64,
    tz: i32,
    zone: Option<&str>,
) {
    let card = view::jobs_hover(d, now, tz);
    ui.set_max_width(340.0);
    ui.label(RichText::new("Scheduled jobs").strong());
    if let Some(zone) = zone {
        ui.label(RichText::new(zone).weak());
    }
    let label_w = 22.0;
    let head_h = 14.0;
    let size = vec2(
        label_w + 7.0 * (CELL.x + 2.0),
        head_h + 24.0 * (CELL.y + 1.0),
    );
    let (rect, grid) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let font = egui::FontId::proportional(9.0);
    let weak = ui.visuals().weak_text_color();
    let one = color(ctx, "accent", Color32::LIGHT_BLUE);
    let many = color(ctx, "accent-2", Color32::LIGHT_GREEN);
    let empty = color(ctx, "bg-3", Color32::DARK_GRAY);
    let mut tip = String::new();
    let hovered = grid.hover_pos();
    for (col, head) in card.head.iter().enumerate() {
        let left = rect.left() + label_w + f32_of(col) * (CELL.x + 2.0);
        let short = head.as_str();
        painter.text(
            egui::pos2(left, rect.top()),
            egui::Align2::LEFT_TOP,
            short,
            font.clone(),
            weak,
        );
    }
    for hour in 0..24 {
        let top = rect.top() + head_h + f32_of(hour) * (CELL.y + 1.0);
        if hour % 6 == 0 {
            painter.text(
                egui::pos2(rect.left(), top - 1.0),
                egui::Align2::LEFT_TOP,
                format!("{hour:02}"),
                font.clone(),
                weak,
            );
        }
        for (day, col) in card.cells.iter().enumerate() {
            let cell = &col[hour];
            let left = rect.left() + label_w + f32_of(day) * (CELL.x + 2.0);
            let cell_rect = egui::Rect::from_min_size(egui::pos2(left, top), CELL);
            let fill = match cell.fill {
                Fill::One => one,
                Fill::Many => many,
                _ => empty,
            };
            painter.rect_filled(cell_rect, 1.5, fill);
            if hovered.is_some_and(|q| cell_rect.contains(q)) && !cell.tip.is_empty() {
                tip.clone_from(&cell.tip);
            }
        }
    }
    if !tip.is_empty() {
        one_line_label(ui, &tip);
    }
    if card.next.is_empty() {
        ui.label(RichText::new(card.empty).weak());
    } else {
        for next in &card.next {
            one_line_label(
                ui,
                &format!("{}  {}  {}  {}", next.when, next.repo, next.name, next.lane),
            );
        }
    }
    ui.label(RichText::new(card.foot).weak());
}

fn f32_of(n: usize) -> f32 {
    u16::try_from(n).map_or(0.0, f32::from)
}

/// The sheet body (`jobsSheetHtml`).
fn sheet(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    sh: &mut Sheet,
    now: i64,
    tz: i32,
    zone: Option<&str>,
    out: &mut Vec<Action>,
) {
    let w = SHEET_W.min(ui.ctx().content_rect().width() - 48.0);
    ui.set_width(w);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Scheduled jobs").strong().size(16.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let close = icon_button(ui, "\u{00D7}", "Close");
            if std::mem::take(&mut sh.focus_in) {
                close.request_focus();
            }
            if close.clicked() {
                out.push(Action::Close);
            }
        });
    });
    ui.label(RichText::new(view::jobs_sub_text(&sh.data.jobs)).weak());
    if let Some(zone) = zone {
        ui.label(RichText::new(zone).weak());
    }
    ui.separator();
    // egui centers the modal: what the head leaves must keep it clear of the shell's title bar
    // (40 px), which lies over it, and as far from the bottom.
    let frame = 2.0 * 40.0 + 16.0;
    let max_h = (ui.ctx().content_rect().height() - frame - ui.min_rect().height()).max(120.0);
    // An Area sizes from its last frame, so without a floor the viewport never grows past it.
    ScrollArea::vertical()
        .max_height(max_h)
        .min_scrolled_height(max_h)
        .show(ui, |ui| {
            if let Some(wk) = view::external_wake(sh.data.external_wake.as_ref()) {
                let mut on = wk.checked;
                let label = "Run armed jobs while LUCID is closed";
                if ui
                    .add_enabled(!wk.disabled, Checkbox::new(&mut on, label))
                    .changed()
                {
                    out.push(Action::Wake(on));
                }
                note_line(ui, ctx, Note::from(wk.on), &wk.note);
                ui.add_space(6.0);
            }
            if sh.data.jobs.is_empty() {
                ui.label(RichText::new(view::EMPTY_LIST).weak());
            }
            for j in &sh.data.jobs {
                let running = view::Running::from(sh.data.is_running(&j.id));
                let st = RowState {
                    hist_open: sh.hist_open.contains(&j.id),
                    focus_edit: sh.focus_edit.as_deref() == Some(j.id.as_str()),
                };
                // The list is read again while the sheet is open: a press stays with its job.
                keyed(ui, ("job", &j.id), |ui| {
                    let history = st.hist_open.then_some((&sh.reports, running, tz));
                    row(
                        ui,
                        ctx,
                        j,
                        &view::job_row(j, now, running, tz),
                        st,
                        history,
                        out,
                    );
                });
            }
            sh.focus_edit = None;
            ui.add_space(8.0);
            form(ui, ctx, sh, now, tz, zone, out);
        });
}

/// Whether a note's subject (OS task, wake) is in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Note {
    On,
    Off,
}

impl From<bool> for Note {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

/// An OS task or wake note: a green (on) or weak (off) mark and one ellipsized line.
fn note_line(ui: &mut Ui, ctx: &AreaCtx<'_>, state: Note, text: &str) {
    ui.horizontal(|ui| {
        let tone = if state == Note::On {
            color(ctx, "green", Color32::GREEN)
        } else {
            ui.visuals().weak_text_color()
        };
        ui.label(RichText::new("\u{2022}").color(tone));
        one_line_label(ui, text);
    });
}

/// Per-row UI state.
#[derive(Debug, Clone, Copy)]
struct RowState {
    /// History is open.
    hist_open: bool,
    /// Give the Edit button focus (Cancel or save of this row's edit).
    focus_edit: bool,
}

/// One job row (`jobRowHtml`).
fn row(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    j: &view::Job,
    r: &view::JobRow,
    st: RowState,
    history: Option<(&Reports, view::Running, i32)>,
    out: &mut Vec<Action>,
) {
    let RowState {
        hist_open,
        focus_edit,
    } = st;
    Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // The name takes at most 40% of the row, so the pill and meta stay in view.
            let name_w = ui.available_width() * 0.4;
            ui.scope(|ui| {
                ui.set_max_width(name_w);
                ui.add(egui::Label::new(RichText::new(&j.name).strong()).truncate());
            });
            let tone = match r.pill.class {
                "quarantined" => color(ctx, "red", Color32::RED),
                "dismissed" => color(ctx, "amber", Color32::YELLOW),
                _ => color(ctx, "green", Color32::GREEN),
            };
            Frame::new()
                .stroke((1.0, tone))
                .corner_radius(8.0)
                .inner_margin(vec2(6.0, 1.0))
                .show(ui, |ui| {
                    ui.label(RichText::new(&r.pill.text).small().color(tone))
                });
            one_line_label(ui, &r.meta);
        });
        one_line_label(ui, &r.target);
        if let Some(os) = &r.os {
            note_line(ui, ctx, Note::from(os.registered), &os.text);
        }
        ui.label(RichText::new(&r.prompt).weak());
        ui.horizontal(|ui| {
            if ui.button(if r.disarm { "Disarm" } else { "Arm" }).clicked() {
                out.push(Action::Arm(j.id.clone(), !r.disarm));
            }
            if ui
                .add_enabled(!r.run_disabled, Button::new("Run now"))
                .clicked()
            {
                out.push(Action::Run(j.id.clone()));
            }
            let edit = ui.button("Edit");
            if focus_edit {
                edit.request_focus();
            }
            if edit.clicked() {
                out.push(Action::Edit(j.id.clone()));
            }
            let hist = ui.add(Button::new("History").selected(hist_open));
            ui.ctx()
                .accesskit_node_builder(hist.id, |n| n.set_expanded(hist_open));
            if hist.clicked() {
                out.push(Action::History(j.id.clone()));
            }
            let del = Button::new(RichText::new("Delete").color(color(ctx, "red", Color32::RED)));
            if clicked_once(&ui.add(del)) {
                out.push(Action::Delete(j.id.clone()));
            }
        });
        if let Some((reports, running, tz)) = history {
            let zone = FixedZone(i64::from(tz));
            reports.runs(ui, ctx, &j.history, running, &zone);
        }
    });
}

/// A labelled form row: the label column, then the control.
fn field_row<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        ui.add_sized(vec2(70.0, 20.0), egui::Label::new(label));
        add(ui)
    })
    .inner
}

/// The New job / Edit job form (`jobFormHtml`).
fn form(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    sh: &mut Sheet,
    now: i64,
    tz: i32,
    zone: Option<&str>,
    out: &mut Vec<Action>,
) {
    let opts = view::form_options(&sh.targets, &sh.form, sh.editing_job());
    let editing = sh.editing.is_some();
    let models = sh.models.choices(&sh.form.model);
    let v = &mut sh.form;
    Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        // The box audit's 6 px minimum between stacked fields.
        ui.spacing_mut().item_spacing.y = 8.0;
        if editing {
            ui.label(RichText::new("Edit job").strong());
            ui.label(
                RichText::new(
                    "Changes apply from the next run; a run in progress finishes as it started.",
                )
                .weak(),
            );
        } else {
            ui.label(RichText::new("New job").strong());
        }
        let name = field_row(ui, "Name", |ui| {
            let mut r = ui.add(
                TextEdit::singleline(&mut v.name)
                    .id(field_id(ui, "Name"))
                    .hint_text("Nightly ticket triage"),
            );
            clipboard_menu(&mut r, &mut v.name);
            name_node(ui, &r, "Name");
            r
        });
        if v.name.chars().count() > 80 {
            v.name = v.name.chars().take(80).collect();
        }
        if std::mem::take(&mut sh.focus_name) {
            name.request_focus();
            name.scroll_to_me(Some(Align::Center));
        }
        field_row(ui, "Agent", |ui| {
            let current = opts
                .iter()
                .find(|(id, _)| *id == v.target_lane_id)
                .or_else(|| opts.first())
                .map(|(_, l)| l.clone())
                .unwrap_or_default();
            let r = ComboBox::from_id_salt("jobs_agent")
                .selected_text(current)
                .truncate()
                .width(ui.available_width().min(360.0))
                .show_ui(ui, |ui| {
                    for (id, label) in &opts {
                        ui.selectable_value(&mut v.target_lane_id, id.clone(), label);
                    }
                });
            name_node(ui, &r.response, "Agent");
        });
        // A select shows its first option when nothing is picked; the form submits that value.
        if !opts.iter().any(|(id, _)| *id == v.target_lane_id)
            && let Some((id, _)) = opts.first()
        {
            v.target_lane_id.clone_from(id);
        }
        model_row(ui, v, &models);
        field_row(ui, "Prompt", |ui| {
            let mut r = ui.add(
                TextEdit::multiline(&mut v.prompt)
                    .id(field_id(ui, "Prompt"))
                    .desired_rows(3)
                    .hint_text("What the agent should do when the job fires"),
            );
            clipboard_menu(&mut r, &mut v.prompt);
            name_node(ui, &r, "Prompt");
        });
        field_row(ui, "When", |ui| when(ui, v, now, tz));
        if zone.is_some() {
            ui.label(RichText::new(SCHEDULE_NOTE).weak());
        }
        options(ui, v, if editing { "Armed" } else { "Arm now" });
        ui.horizontal(|ui| {
            let save = if editing { "Save changes" } else { "Save job" };
            let ok = color(ctx, "green", Color32::GREEN);
            if ui
                .add_enabled(!sh.saving, Button::new(RichText::new(save).color(ok)))
                .clicked()
            {
                out.push(Action::Save);
            }
            if editing && ui.button("Cancel").clicked() {
                out.push(Action::Cancel);
            }
            if !sh.err.is_empty() {
                ui.add(
                    egui::Label::new(RichText::new(&sh.err).color(color(ctx, "red", Color32::RED)))
                        .truncate(),
                );
            }
        });
    });
}

/// The model the job runs with; the agent's own unless one is picked.
fn model_row(ui: &mut Ui, v: &mut view::JobFormValues, models: &[(String, String)]) {
    field_row(ui, "Model", |ui| {
        let shown = models
            .iter()
            .find(|(id, _)| *id == v.model)
            .map_or(OWN_MODEL, |(_, l)| l.as_str());
        let r = ComboBox::from_id_salt("jobs_model")
            .selected_text(shown)
            .truncate()
            .width(ui.available_width().min(360.0))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut v.model, String::new(), OWN_MODEL);
                for (id, label) in models {
                    ui.selectable_value(&mut v.model, id.clone(), label);
                }
            });
        name_node(ui, &r.response, "Model");
    });
}

/// The When picker with its live Next line (FLEET-700).
fn when(ui: &mut Ui, v: &mut view::JobFormValues, now: i64, tz: i32) {
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            let r = ComboBox::from_id_salt("jobs_when")
                .selected_text(v.kind.label())
                .show_ui(ui, |ui| {
                    for k in [CadenceKind::Daily, CadenceKind::Weekly, CadenceKind::Cron] {
                        ui.selectable_value(&mut v.kind, k, k.label());
                    }
                });
            name_node(ui, &r.response, "When");
            if v.kind == CadenceKind::Cron {
                let cron = field_id(ui, "Cron expression");
                let mut c = ui.add_sized(
                    vec2(160.0, 20.0),
                    TextEdit::singleline(&mut v.cron)
                        .id(cron)
                        .hint_text("0 2 * * 1-5"),
                );
                clipboard_menu(&mut c, &mut v.cron);
                name_node(ui, &c, "Cron expression");
            } else {
                text_field(ui, &mut v.hhmm, "Time (HH:MM)");
            }
        });
        if v.kind == CadenceKind::Weekly {
            ui.horizontal(|ui| {
                for (i, d) in DOW.iter().enumerate() {
                    let n = i64::try_from(i).unwrap_or(0);
                    let mut on = v.days.contains(&n);
                    if ui.checkbox(&mut on, *d).changed() {
                        if on {
                            v.days.push(n);
                        } else {
                            v.days.retain(|x| *x != n);
                        }
                    }
                }
            });
        }
        let next = match view::cadence_to_cron(v.kind, &v.hhmm, &v.days, &v.cron) {
            Some(c) => {
                let n = view::next_three(&c, now, tz);
                format!(
                    "Next: {}",
                    if n.is_empty() {
                        "never".into()
                    } else {
                        n.join(" · ")
                    }
                )
            }
            None => "Pick a time (and at least one day).".into(),
        };
        one_line_label(ui, &next);
    });
}

/// The options block (FLEET-701); `arm_label` is "Arm now" or, when editing, "Armed".
fn options(ui: &mut Ui, v: &mut view::JobFormValues, arm_label: &str) {
    field_row(ui, "Options", |ui| {
        ui.vertical(|ui| {
                ui.checkbox(
                    &mut v.auto_approve,
                    "Full auto-mode for the run (the gate still scans every call; without it, an ask parks the run until you answer)",
                );
                ui.checkbox(&mut v.report, REPORT_LABEL);
                ui.horizontal(|ui| {
                    let l = ui.label("Cap");
                    ui.add(DragValue::new(&mut v.max_minutes).range(1..=720)).labelled_by(l.id);
                    ui.label("min");
                });
                ui.horizontal(|ui| {
                    ui.label("If missed");
                    let label = |m: Missed| if m == Missed::Skip { "skip" } else { "run once within 2 h" };
                    let r = ComboBox::from_id_salt("jobs_missed")
                        .selected_text(label(v.missed))
                        .show_ui(ui, |ui| {
                            for m in [Missed::RunOnce, Missed::Skip] {
                                ui.selectable_value(&mut v.missed, m, label(m));
                            }
                        });
                    name_node(ui, &r.response, "If missed");
                });
                ui.checkbox(&mut v.armed, arm_label);
            });
    });
}

/// Gives a combo box or text area its accessible name (the visible row label).
fn name_node(ui: &Ui, r: &egui::Response, name: &str) {
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
}
