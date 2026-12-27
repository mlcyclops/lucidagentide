// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `.reports-grid`: the generator at the left, the saved reports at the right.

use egui::{
    Align, ComboBox, CursorIcon, Frame, Key, Label, Layout, Margin, Rect, RichText, ScrollArea,
    Sense, Ui, UiBuilder, pos2, vec2,
};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput};

use super::{Export, Loaded, NOTEBOOK, ROLES, ReportsArea, SORT_PREF, warn};
use crate::areas::AreaCtx;
use crate::areas::reports::wire::Repo;

const INTRO: &str = "Generate a role-tailored engineering brief of the repos you tick: their commits, pull requests and DECISIONS + PROGRESS logs over the period you pick. Every past loop After-Action Report and saved brief is listed on the right.";
const PERIODS: [(u32, &str); 3] = [
    (7, "the last 7 days"),
    (14, "the last 14 days"),
    (30, "the last 30 days"),
];
/// Below this width the columns stack (`max-width:720px`, less the dialog's padding).
const STACK: f32 = 640.0;
const GAP: f32 = 14.0;

fn label(l: &Look, text: &str) -> RichText {
    RichText::new(text).size(13.5).strong().color(l.txt)
}

/// A labelled `select`.
fn choose<T: PartialEq + Copy>(
    ui: &mut Ui,
    l: &Look,
    name: &str,
    label_width: f32,
    value: &mut T,
    options: &[(T, &str)],
) -> bool {
    ui.horizontal(|ui| {
        let caption = ui
            .allocate_ui_with_layout(
                vec2(label_width, 24.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_min_width(label_width);
                    ui.label(label(l, name))
                },
            )
            .inner;
        let before = *value;
        let shown = options.iter().find(|o| o.0 == *value).map_or("", |o| o.1);
        ComboBox::from_id_salt(name)
            .selected_text(shown)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (v, text) in options {
                    ui.selectable_value(value, *v, *text);
                }
            })
            .response
            .labelled_by(caption.id);
        *value != before
    })
    .inner
}

impl ReportsArea {
    pub(super) fn panel(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.add(Label::new(RichText::new(INTRO).size(14.5).color(l.txt)).wrap());
        ui.add_space(2.0);
        let all = ui.available_rect_before_wrap();
        if all.width() < STACK {
            ScrollArea::vertical().id_salt("rp-both").show(ui, |ui| {
                self.generator(ui, ctx, l);
                ui.separator();
                self.saved_list(ui, ctx, l, false);
            });
            return;
        }
        let half = ((all.width() - GAP) / 2.0).floor();
        let left = Rect::from_min_size(all.min, vec2(half, all.height()));
        let right = Rect::from_min_max(pos2(left.right() + GAP, all.top()), all.max);
        ui.scope_builder(UiBuilder::new().max_rect(left), |ui| {
            ui.set_clip_rect(left.intersect(ui.clip_rect()));
            ScrollArea::vertical()
                .id_salt("rp-gen")
                .auto_shrink(false)
                .show(ui, |ui| self.generator(ui, ctx, l));
        });
        ui.painter().vline(
            left.right() + GAP / 2.0,
            all.y_range(),
            egui::Stroke::new(1.0, l.line),
        );
        let right = right.with_min_x(right.left() + GAP / 2.0);
        ui.scope_builder(UiBuilder::new().max_rect(right), |ui| {
            ui.set_clip_rect(right.intersect(ui.clip_rect()));
            self.saved_list(ui, ctx, l, true);
        });
        ui.allocate_rect(all, Sense::hover());
    }

    fn generator(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, l: &Look) {
        ui.set_max_width(ui.available_width() - 6.0);
        let roles: [(usize, &str); 4] = std::array::from_fn(|i| (i, ROLES[i].1));
        if choose(ui, l, "Report for", 136.0, &mut self.role, &roles) {
            self.role_chosen = true;
        }
        self.repositories(ui, ctx, l);
        let tip = Frame::new()
            .fill(l.accent_2.gamma_multiply(0.08))
            .stroke((1.0, l.accent_2.gamma_multiply(0.2)))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(10, 7));
        tip.show(ui, |ui| ui.horizontal(|ui| {
            paint_tip_icon(ui, l);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.vertical(|ui| {
                ui.add(
                    Label::new(
                        RichText::new("Want a free, natural-sounding two-host podcast? Generate the report, then paste it into NotebookLM for an Audio Overview.")
                            .size(13.0)
                            .color(l.txt_2),
                    )
                    .wrap(),
                );
                if ui.add(Button::new("open NotebookLM").kind(ButtonKind::Link)).clicked()
                    && ctx.open_external(NOTEBOOK).is_err()
                {
                    ctx.toast(warn("Link not opened", "Only web links open here."));
                }
            });
        }));
        let busy = self.generating.map(|n| match n {
            0 => "Generating\u{2026}".to_owned(),
            1 => "Fetching 1 repo\u{2026}".to_owned(),
            n => format!("Fetching {n} repos\u{2026}"),
        });
        let width = ui.available_width();
        let text = busy.as_deref().unwrap_or("Generate report");
        let generate = Button::new(text)
            .kind(ButtonKind::Hero)
            .icon("bolt")
            .icon_size(15.0)
            .width(width);
        if ui.add_enabled(busy.is_none(), generate).clicked() {
            self.generate(ctx);
        }
        let text = if self.rolling {
            "Building rollup\u{2026}"
        } else {
            "Model-Evaluation rollup"
        };
        let rollup = Button::new(text)
            .icon("report")
            .icon_size(14.0)
            .width(width)
            .tip("Model-Evaluation rollup|Build a cross-run report from the metrics captured by each 'Generate engineering report' (per-model efficiency/quality means, honest null-not-zero) plus the per-model API-latency p50/p95. Reads the on-device ledger only.");
        if ui.add_enabled(!self.rolling, rollup).clicked() {
            self.rollup(ctx);
        }
        if ROLES.get(self.role).is_some_and(|r| r.0 == "security") {
            self.exports(ui, ctx, width);
        }
        if let Some(preview) = &self.preview {
            Frame::new()
                .fill(l.bg_2)
                .stroke((1.0, l.line_soft))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let counts: Vec<String> = preview
                        .counts
                        .iter()
                        .map(|(k, v)| format!("{v} {k}"))
                        .collect();
                    ui.add(
                        Label::new(
                            RichText::new(counts.join(" \u{b7} "))
                                .size(12.0)
                                .color(l.txt_2),
                        )
                        .wrap(),
                    );
                    preview.body.ui(ui, ctx);
                });
        }
    }

    fn exports(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, width: f32) {
        let half = ((width - 6.0) / 2.0).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (what, idle, busy, tip) in [
                (
                    Export::Poam,
                    "POA&M (CSV)",
                    "Building POA&M\u{2026}",
                    "Export a Plan of Actions & Milestones (eMASS-aligned CSV) from the security control crosswalk. Draft - validate mappings against your baseline.",
                ),
                (
                    Export::Ckl,
                    "STIG (.ckl)",
                    "Building .ckl\u{2026}",
                    "Export a STIG Viewer checklist (.ckl) of the control crosswalk. Draft - synthetic Vuln IDs keyed by CCI, for analyst validation.",
                ),
            ] {
                let on = self.exporting[usize::from(what == Export::Ckl)];
                let button = Button::new(if on { busy } else { idle })
                    .icon("download")
                    .width(half)
                    .tip(tip);
                if ui.add_enabled(!on, button).clicked() {
                    self.export(what, ctx);
                }
            }
        });
    }

    fn repositories(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, l: &Look) {
        Frame::new()
            .fill(l.bg_2)
            .stroke((1.0, l.line))
            .corner_radius(10)
            .inner_margin(Margin::same(9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 7.0;
                self.repos_head(ui, ctx, l);
                if self.collapsed {
                    return;
                }
                self.repo_rows(ui, ctx, l);
                ui.horizontal(|ui| {
                    let add = if self.adding { "Adding\u{2026}" } else { "Add" };
                    let input = TextInput::new(&mut self.add, "Add a repo")
                        .hint("Add a repo: local path or https:// clone URL")
                        .width((ui.available_width() - 90.0).max(80.0));
                    let field = ui.add(input);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let press = ui
                        .add_enabled(!self.adding, Button::new(add).icon("plus"))
                        .clicked();
                    if enter || press {
                        self.add_repo(ctx);
                    }
                });
                let mut fetch = !self.no_fetch;
                if ui
                    .checkbox(&mut fetch, "Fetch latest from remotes first")
                    .changed()
                {
                    self.no_fetch = !fetch;
                }
                ui.label(
                    RichText::new("(read-only \u{b7} never modifies your working tree)")
                        .size(12.5)
                        .color(l.txt_2),
                );
                let mut since = if self.since == 0 { 7 } else { self.since };
                if choose(ui, l, "Recent work from", 126.0, &mut since, &PERIODS) {
                    self.since = since;
                }
            });
    }

    fn repos_head(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, l: &Look) {
        ui.horizontal(|ui| {
            let n = self.checked.len();
            let (at, _) = ui.allocate_exact_size(vec2(13.0, 24.0), Sense::hover());
            let chev = if self.collapsed {
                "chevron"
            } else {
                "chevronDown"
            };
            paint_icon(
                ui.painter(),
                Rect::from_center_size(at.center(), vec2(13.0, 13.0)),
                chev,
                l.txt_3,
            );
            let head = ui.add(
                egui::Button::new(label(l, "Repositories"))
                    .frame(false)
                    .min_size(vec2(0.0, 24.0)),
            );
            if head.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                self.collapsed = !self.collapsed;
            }
            if self.collapsed {
                let s = if n == 1 { "" } else { "s" };
                ui.label(
                    RichText::new(format!("{n} repo{s} selected"))
                        .size(11.0)
                        .color(l.txt_3),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let was = self.by_name;
                ComboBox::from_id_salt("rp-sort")
                    .selected_text(if was { "Name" } else { "Recent" })
                    .width(80.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.by_name, false, "Recent");
                        ui.selectable_value(&mut self.by_name, true, "Name");
                    })
                    .response
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Sort order")
                    });
                if was != self.by_name {
                    let value = if self.by_name { "name" } else { "recent" };
                    // A preference that is not kept costs the order on the next start only.
                    drop(ctx.prefs().set(SORT_PREF, value));
                }
                if !self.collapsed {
                    ui.add(
                        Label::new(
                            RichText::new(
                                "tick repos to fold their remote commits & PRs into the report",
                            )
                            .size(13.0)
                            .color(l.txt_2),
                        )
                        .truncate(),
                    );
                }
            });
        });
    }

    fn repo_rows(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, l: &Look) {
        // Taken out while the rows change the ticks.
        let list = std::mem::take(&mut self.repos);
        let reload = self.draw_repos(ui, l, &list);
        self.repos = list;
        if reload {
            self.load_repos(ctx);
        }
    }

    /// The rows; true when "Retry" was pressed.
    fn draw_repos(&mut self, ui: &mut Ui, l: &Look, list: &Loaded<(Vec<Repo>, bool)>) -> bool {
        let (repos, gh) = match list {
            Loaded::Loading => {
                ui.label(RichText::new("loading repos\u{2026}").color(l.txt_4));
                return false;
            }
            Loaded::Failed => {
                ui.label(RichText::new("Could not load the repositories.").color(l.red));
                return ui.add(Button::new("Retry")).clicked();
            }
            Loaded::Ready((repos, gh)) => (repos, *gh),
        };
        if repos.is_empty() {
            ui.label(RichText::new("No git repositories found. Add one below.").color(l.txt_4));
            return false;
        }
        let gh_signed_in = &if gh {
            GhCli::SignedIn
        } else {
            GhCli::SignedOut
        };
        let mut order: Vec<&Repo> = repos.iter().collect();
        if self.by_name {
            order.sort_by_cached_key(|r| r.name.to_lowercase());
        } else {
            order.sort_by(|a, b| {
                b.last_active
                    .cmp(&a.last_active)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
        let height = (ui.ctx().content_rect().height() * 0.34).max(90.0);
        ScrollArea::vertical()
            .id_salt("rp-repos")
            .max_height(height)
            .show(ui, |ui| {
                for r in order {
                    self.repo_row(ui, l, r, gh_signed_in);
                }
            });
        false
    }

    /// `.rp-repo`.
    fn repo_row(&mut self, ui: &mut Ui, l: &Look, r: &Repo, gh: &GhCli) {
        let on = self.checked.contains(&r.path);
        Frame::new()
            .fill(l.bg_0)
            .stroke((1.0, if on { l.accent_2 } else { l.line }))
            .corner_radius(8)
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let mut tick = on;
                    let boxed = ui.checkbox(&mut tick, "");
                    boxed.widget_info(|| {
                        egui::WidgetInfo::selected(egui::Role::CheckBox, true, tick, &r.name)
                    });
                    if boxed.changed() {
                        toggle(&mut self.checked, &r.path, tick);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.prs_box(ui, r, gh);
                        ui.with_layout(Layout::top_down(Align::Min), |ui| {
                            names(ui, l, r);
                        });
                    });
                });
            });
    }

    fn prs_box(&mut self, ui: &mut Ui, r: &Repo, gh: &GhCli) {
        let signed_in = *gh == GhCli::SignedIn;
        let why = if !r.is_git {
            "not a git repo"
        } else if r.remote.is_empty() {
            "no remote configured"
        } else if !r.is_github {
            "not a GitHub remote"
        } else if !signed_in {
            "run `gh auth login` to enable PRs"
        } else {
            "include open + recently-merged pull requests"
        };
        let can = r.is_github && signed_in;
        let mut prs = can && self.prs.contains(&r.path);
        let check = ui.add_enabled(can, egui::Checkbox::new(&mut prs, "PRs"));
        check.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, can, prs, format!("PRs of {}", r.name))
        });
        if check.changed() {
            toggle(&mut self.prs, &r.path, prs);
        }
        check.on_hover_text(why).on_disabled_hover_text(why);
    }
}

fn names(ui: &mut Ui, l: &Look, r: &Repo) {
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.add(Label::new(RichText::new(&r.name).size(13.5).strong().color(l.txt)).truncate());
    let remote = if r.remote.is_empty() {
        "local only (no remote)"
    } else {
        &r.remote
    };
    let remote = RichText::new(remote).size(12.5).monospace().color(l.txt_2);
    ui.add(Label::new(remote).truncate());
}

#[derive(PartialEq, Eq)]
enum GhCli {
    SignedIn,
    SignedOut,
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that the caller has as a bool"
)]
fn toggle(set: &mut std::collections::HashSet<String>, key: &str, on: bool) {
    if on {
        set.insert(key.to_owned());
    } else {
        set.remove(key);
    }
}

fn paint_tip_icon(ui: &mut Ui, l: &Look) {
    let (at, _) = ui.allocate_exact_size(vec2(13.0, 16.0), Sense::hover());
    paint_icon(
        ui.painter(),
        at.with_max_y(at.top() + 13.0),
        "info",
        l.accent_2,
    );
}
