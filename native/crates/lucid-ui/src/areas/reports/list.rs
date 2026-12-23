// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `.rp-past`: the Active and Archived reports with their row actions.

use egui::{Align, Frame, Label, Layout, Margin, RichText, ScrollArea, Sense, Ui, vec2};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::parts::{Button, IconButton, IconButtonKind, segmented};

use super::{Loaded, Move, ReportsArea, Target, Want};
use crate::areas::AreaCtx;
use crate::areas::reports::wire::{Entry, Kind};

enum Action {
    Read(Want),
    Push,
    Move(Move),
}

impl ReportsArea {
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    pub(super) fn saved_list(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, l: &Look, scroll: bool) {
        let mut tab = usize::from(self.archived);
        ui.horizontal(|ui| {
            if segmented(ui, "Reports shown", &mut tab, &["Active", "Archived"]).changed() {
                self.archived = tab == 1;
                self.pick = None;
                self.load_list(ctx);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let count = match &self.list {
                    Loaded::Loading => "\u{2026}".to_owned(),
                    Loaded::Failed => String::new(),
                    Loaded::Ready(rows) => {
                        let kind = if self.archived { "archived" } else { "saved" };
                        format!("{} {kind}", rows.len())
                    }
                };
                ui.label(RichText::new(count).size(12.0).color(l.txt_2));
            });
        });
        self.graph_choice(ui, ctx, false);
        let rows = match &self.list {
            // `.rp-skels`, still: a shimmer would repaint every frame.
            Loaded::Loading => {
                for alpha in [0.8, 0.62, 0.46, 0.32, 0.2] {
                    let size = vec2(ui.available_width(), 32.0);
                    let (at, _) = ui.allocate_exact_size(size, Sense::hover());
                    ui.painter()
                        .rect_filled(at, 8, l.bg_3.gamma_multiply(alpha));
                }
                return;
            }
            Loaded::Failed => {
                ui.label(RichText::new("Could not load the reports.").color(l.red));
                if ui.add(Button::new("Reload reports")).clicked() {
                    self.load_list(ctx);
                }
                return;
            }
            Loaded::Ready(rows) => rows,
        };
        if rows.is_empty() {
            let empty = if self.archived {
                "The archive is empty."
            } else {
                "No reports yet - generate one, or run a /goal loop to produce an After-Action Report."
            };
            ui.add(Label::new(RichText::new(empty).color(l.txt_4)).wrap());
            return;
        }
        let archived = self.archived;
        let mut pressed = None;
        let mut draw = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for (i, r) in rows.iter().enumerate() {
                ui.push_id(i, |ui| {
                    if let Some(action) = row(ui, l, r, archived) {
                        pressed = Some((
                            Target {
                                kind: r.kind,
                                rel: r.rel.clone(),
                                title: r.title.clone(),
                                archived,
                            },
                            action,
                        ));
                    }
                });
            }
        };
        if scroll {
            ScrollArea::vertical()
                .id_salt("rp-list")
                .auto_shrink(false)
                .show(ui, draw);
        } else {
            draw(ui);
        }
        match pressed {
            Some((target, Action::Read(want))) => self.read(target, want, ctx),
            Some((target, Action::Push)) => self.push_to_graph(target, ctx),
            Some((target, Action::Move(what))) => self.move_report(what, &target, ctx),
            None => {}
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    /// "Push to which graph?", where it was asked from.
    pub(super) fn graph_choice(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, in_viewer: bool) {
        let Some(pick) = &self.pick else { return };
        let viewing = self
            .viewer
            .as_ref()
            .is_some_and(|v| v.target == pick.target);
        if viewing != in_viewer {
            return;
        }
        let l = look(ui.ctx());
        let mut chosen = None;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Push to which graph?").color(l.txt));
            for &(scope, label) in &pick.graphs {
                if ui.add(Button::new(label).icon("graph")).clicked() {
                    chosen = Some((scope, label));
                }
            }
            cancel = ui.add(Button::new("Cancel")).clicked();
        });
        if let Some((scope, label)) = chosen {
            self.push(&pick.target, scope, label, ctx);
            self.pick = None;
        } else if cancel {
            self.pick = None;
        }
    }
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain on/off that the caller has as a bool"
)]
/// `.rp-row`.
fn row(ui: &mut Ui, l: &Look, r: &Entry, archived: bool) -> Option<Action> {
    let mut out = None;
    Frame::new()
        .fill(l.bg_1)
        .stroke((1.0, l.line))
        .corner_radius(8)
        .inner_margin(Margin {
            left: 9,
            right: 6,
            top: 4,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // `.rp-acts` sets them 2px apart; the kit keeps targets 6px apart.
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut act = |ui: &mut Ui, icon, tip, kind, action| {
                        let button = IconButton::new(icon, tip).kind(kind).glyph_size(13.0);
                        if ui.add(button).clicked() {
                            out = Some(action);
                        }
                    };
                    let plain = IconButtonKind::default();
                    // Right to left.
                    if archived {
                        act(
                            ui,
                            "trash",
                            "Delete permanently",
                            plain,
                            Action::Move(Move::Delete),
                        );
                        act(
                            ui,
                            "restore",
                            "Restore to active",
                            plain,
                            Action::Move(Move::Restore),
                        );
                    } else {
                        act(
                            ui,
                            "archive",
                            "Archive (soft-delete)",
                            plain,
                            Action::Move(Move::Archive),
                        );
                    }
                    act(
                        ui,
                        "graph",
                        "Push to the knowledge graph",
                        plain,
                        Action::Push,
                    );
                    act(
                        ui,
                        "download",
                        "Download .md",
                        plain,
                        Action::Read(Want::Download),
                    );
                    act(ui, "copy", "Copy markdown", plain, Action::Read(Want::Copy));
                    ui.spacing_mut().item_spacing.x = 9.0;
                    ui.add_space(4.0);
                    // The time gives way before the title does.
                    if ui.available_width() > 300.0 {
                        ui.label(RichText::new(&r.when).size(11.5).color(l.txt_3));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        badge(ui, l, r);
                        let title =
                            egui::Button::new(RichText::new(&r.title).size(13.0).color(l.txt))
                                .frame(false)
                                .truncate();
                        let title = ui.add(title).on_hover_text(&r.when);
                        if title
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                        {
                            out = Some(Action::Read(Want::View));
                        }
                    });
                });
            });
        });
    out
}

fn badge(ui: &mut Ui, l: &Look, r: &Entry) {
    let (text, color) = match r.kind {
        Kind::Aar => ("AAR".to_owned(), l.green),
        Kind::Brief if r.role.is_empty() => ("Brief".to_owned(), l.accent_2),
        Kind::Brief => (format!("Brief \u{b7} {}", r.role), l.accent_2),
    };
    Frame::new()
        .fill(color.gamma_multiply(0.18))
        .corner_radius(5)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(color));
        });
}
