// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! How the Memory panel draws its figures: the ledger card (`.ledger-card`), a gauge
//! (`.gauge-row`), the sparkline (`.spark`) and the rows of AI-authored code (`.ailoc-tbl`).

use egui::epaint::Mesh;
use egui::{
    Align, Label, Layout, RichText, Role, Sense, Shape, Stroke, Ui, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{alpha, paint_icon};
use lucid_ui_kit::parts::form::{Span, rich};
use lucid_ui_kit::parts::{Tone, badge, empty_state, fact, fact_toned, surface};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::type_scale::{LABEL, MICRO};
use lucid_ui_kit::widgets::format::{fmt_num, good_color, load_color, pct};
use lucid_ui_kit::widgets::tooltip;
use serde_json::Value;

use super::Read;
use super::figures::{
    UNKNOWN, added, counted, ledger_foot, num, percent, plain, removed, saved_share, short,
    spark_points, usd,
};
use crate::areas::settings::fetch::{arr, b, s};
use crate::shell::paint::color;
use crate::shell::security::{Cell, Col, Width, bar, cut, rule, table};

/// The gap between the parts of a gauge.
const GAUGE_GAP: f32 = 10.0;

/// Which end of a gauge is the good one.
#[derive(Debug, Clone, Copy)]
pub(super) enum Ramp {
    /// High is bad: context fill, a rate limit.
    Load,
    /// High is good: the cache.
    Good,
}

/// One `.gauge-row`.
#[derive(Debug)]
pub(super) struct Gauge<'a> {
    pub(super) label: &'a str,
    /// `None` when unknown.
    pub(super) share: Option<f64>,
    /// What stands after the percentage.
    pub(super) value: &'a str,
    pub(super) ramp: Ramp,
}

/// The name, the bar and the figures, with the bars of several gauges in line.
pub(super) fn gauge(ui: &mut Ui, p: &Palette, g: &Gauge<'_>) {
    let ink = match (g.share, g.ramp) {
        (None, _) => "txt-3",
        (Some(share), Ramp::Load) => load_color(share),
        (Some(share), Ramp::Good) => good_color(share),
    };
    let ink = color(p, ink);
    let (label_w, value_w) = if g.value.is_empty() {
        (84.0, 40.0)
    } else {
        (52.0, 140.0)
    };
    let left = Layout::left_to_right(Align::Center);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAUGE_GAP;
        ui.allocate_ui_with_layout(vec2(label_w, 18.0), left, |ui| {
            ui.set_width(label_w);
            let name = RichText::new(g.label).size(11.5).color(color(p, "txt-3"));
            cut(ui, name);
        });
        let bar_w = (ui.available_width() - value_w - GAUGE_GAP).max(16.0);
        ui.allocate_ui_with_layout(vec2(bar_w, 18.0), left, |ui| {
            ui.set_width(bar_w);
            bar(ui, p, g.share.map_or(0, pct), ink);
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mono = |text: String| RichText::new(text).monospace().size(11.5);
            if !g.value.is_empty() {
                cut(ui, mono(g.value.to_owned()).color(color(p, "txt-2")));
            }
            cut(ui, mono(percent(g.share)).strong().color(ink));
        });
    });
}

/// The area line of `vals`, oldest first.
pub(super) fn spark(ui: &mut Ui, p: &Palette, vals: &[f64]) {
    if vals.is_empty() {
        empty_state(ui, "no turns yet");
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    let most = vals.iter().copied().fold(0.0, f64::max);
    resp.widget_info(|| {
        let turns = counted(&vals.len().to_string(), "turn");
        let text = format!("Sparkline over {turns}, at most {}", fmt_num(most));
        WidgetInfo::labeled(Role::Label, true, text)
    });
    let cyan = color(p, "cyan");
    let points: Vec<_> = spark_points(vals, rect.size())
        .into_iter()
        .map(|at| rect.min + at.to_vec2())
        .collect();
    let base = rect.bottom();
    let top = points.iter().map(|at| at.y).fold(base, f32::min);
    let mut area = Mesh::default();
    let mut next = 0_u32;
    for at in std::iter::once(rect.left_bottom()).chain(points.iter().copied()) {
        let shade = 0.28 * (base - at.y) / (base - top).max(1.0);
        area.colored_vertex(at, alpha(cyan, shade));
        area.colored_vertex(pos2(at.x, base), alpha(cyan, 0.0));
        if let Some(before) = next.checked_sub(2) {
            area.add_triangle(before, before + 1, next);
            area.add_triangle(before + 1, next + 1, next);
        }
        next += 2;
    }
    ui.painter().add(Shape::mesh(area));
    if points.len() > 1 {
        ui.painter()
            .add(Shape::line(points, Stroke::new(2.0, cyan)));
    }
}

/// `.lc-row`: a name at the left, its figures at the right (added right to left).
fn row(ui: &mut Ui, p: &Palette, name: &str, figures: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            figures(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let name = RichText::new(name).size(12.0).color(color(p, "txt-3"));
                cut(ui, name);
            });
        });
    });
}

fn figure(ui: &mut Ui, p: &Palette, text: &str, token: &str) {
    let text = RichText::new(text).monospace().size(13.0).strong();
    ui.label(text.color(color(p, token)));
}

/// `.ledger-card`: what all sessions cost and what the cache saved.
pub(super) fn ledger_card(ui: &mut Ui, p: &Palette, ledger: &Value, activity: &Read<'_>) {
    let part = &look(ui.ctx()).chip;
    surface(ui, part, &part.rest, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 6.0;
        let totals = &ledger["totals"];
        row(ui, p, "spend \u{b7} all models", |ui| {
            figure(ui, p, &usd(num(totals, "cost")), "txt");
        });
        row(ui, p, "est. cache savings", |ui| {
            if let Some(share) = saved_share(totals) {
                let off = format!("{}% off full price", pct(share));
                badge(ui, &off, Tone::Green);
            }
            figure(ui, p, &usd(num(totals, "savings")), "green");
        });
        row(ui, p, "cache hit-rate", |ui| {
            let hit = num(totals, "cacheHitRate");
            figure(ui, p, &percent(hit), hit.map_or("txt-3", good_color));
        });
        code_activity(ui, p, activity);
        rule(ui, color(p, "line-soft"));
        let (text, local) = ledger_foot(ledger, arr(ledger, "models").len());
        let mut foot = MICRO.job(ui.ctx(), &text, color(p, "txt-3"), ui.available_width());
        if let Some(local) = local {
            foot.append(&local, 0.0, MICRO.format(ui.ctx(), color(p, "cyan")));
        }
        ui.add(Label::new(foot).wrap());
        if b(ledger, "truncated") {
            let files = short(num(ledger, "files"));
            ui.horizontal(|ui| {
                let amber = color(p, "amber");
                let (at, _) = ui.allocate_exact_size(vec2(11.0, 11.0), Sense::hover());
                paint_icon(ui.painter(), at, "info", amber);
                let text = format!("showing the {files} most recent sessions");
                cut(ui, RichText::new(text).size(10.5).color(amber));
            });
        }
    });
}

/// `codeActivityRow`: what git counted this month. It is the activity of the repository, not
/// what the AI wrote. Nothing without git data.
fn code_activity(ui: &mut Ui, p: &Palette, activity: &Read<'_>) {
    let unread = |ui: &mut Ui| {
        row(ui, p, "workspace activity", |ui| {
            figure(ui, p, "unknown", "txt-3");
        });
    };
    let data = match activity {
        Read::Waiting | Read::Ready(Value::Null) => return,
        Read::Failed(_) => return unread(ui),
        Read::Ready(data) => data,
    };
    let totals = &data["totals"];
    let Some(files) = num(totals, "files") else {
        return unread(ui);
    };
    if files <= 0.0 {
        return;
    }
    let name = format!("workspace activity \u{b7} {}", s(data, "month"));
    row(ui, p, &name, |ui| {
        badge(ui, &counted(&fmt_num(files), "file"), Tone::Green);
        figure(ui, p, &format!("-{}", short(num(totals, "deleted"))), "red");
        figure(ui, p, "/", "txt");
        figure(ui, p, &added(totals, "added"), "green");
    });
}

/// The models of the ledger, as [`super::figures::ledger_row`] words them.
pub(super) fn ledger_table(ui: &mut Ui, p: &Palette, rows: &[Value]) {
    let mono = |key, share| Col::new(key, key, Width::Share(share)).cell(Cell::Mono);
    let cols = [
        Col::new("model", "model", Width::Share(2.0)),
        mono("turns", 0.85),
        mono("tokens", 1.0),
        mono("cost", 1.15),
        mono("saved", 1.0),
        mono("cache", 0.85),
    ];
    table(ui, p, &cols, &rows.iter().collect::<Vec<_>>(), "no rows");
}

/// `aiLocBody` over `models` and `repos`, the rows of its two tables.
pub(super) fn ai_loc_body(
    ui: &mut Ui,
    p: &Palette,
    loc: &Value,
    (models, repos): (&[Value], &[Value]),
) {
    let totals = &loc["totals"];
    let chips = vec2(7.0, 7.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = chips;
        tooltip(
            fact_toned(ui, "added", &added(totals, "added"), Tone::Green),
            "Lines the AI authored (across all recorded edits)",
        );
        tooltip(
            fact_toned(ui, "removed", &removed(totals, "removed"), Tone::Red),
            "Lines the AI removed",
        );
        fact(ui, "edits", &short(num(totals, "edits")));
        let of = |key: &str, word: &str| counted(&plain(num(totals, key)), word);
        let spread = format!("{} \u{b7} {}", of("models", "model"), of("repos", "repo"));
        fact(ui, &spread, "");
    });
    let who = arr(loc, "identities");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (at, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
        paint_icon(ui.painter(), at, "user", color(p, "txt-4"));
        let ink = color(p, "txt-3");
        let line = match who {
            [one] => rich(
                ui,
                &[
                    Span::T("attributed to "),
                    Span::B(one.as_str().unwrap_or(UNKNOWN)),
                ],
                LABEL,
                ink,
            ),
            many => {
                let text = format!("{} contributors", many.len());
                rich(ui, &[Span::T(&text)], LABEL, ink)
            }
        };
        tooltip(
            line,
            "The attribution identity (corporate email, or the workstation-name fallback). ADR-0030/0031.",
        );
    });
    let cols = [
        Col::new("model", "model", Width::Share(2.0)),
        Col::new("added", "added", Width::Flex).cell(Cell::Figure("green")),
        Col::new("removed", "removed", Width::Share(1.2)).cell(Cell::Figure("red")),
        Col::new("edits", "edits", Width::Flex).cell(Cell::Figure("txt-2")),
    ];
    table(ui, p, &cols, &models.iter().collect::<Vec<_>>(), "no rows");
    if repos.is_empty() {
        return;
    }
    let head = RichText::new("by repo \u{b7} identity").size(11.5);
    cut(ui, head.color(color(p, "txt-2")));
    let cols = [
        Col::new("repo", "repo", Width::Flex).tip("path"),
        Col::new("model", "model", Width::Share(1.2)),
        Col::new("who", "who", Width::Share(1.2))
            .cell(Cell::Mono)
            .tip("source"),
        Col::new("lines", "+/\u{2212}", Width::Share(1.4)).cell(Cell::Diff),
    ];
    table(ui, p, &cols, &repos.iter().collect::<Vec<_>>(), "no rows");
}
