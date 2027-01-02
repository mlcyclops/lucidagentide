// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing for About, What's new, the hint card, the rail button and the update card
//! (`styles.css` `.about-*`, `.wn-*`, `.upd-*`).

use egui::accesskit::Live;
use egui::{
    Align, Align2, Button, Color32, CornerRadius, Frame, Key, Layout, Modal, Order, Rect, Response,
    RichText, Role, ScrollArea, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use lucid_ui_kit::widgets::{button, icon_button, one_line_label, tooltip};

use super::model::{
    self, DOCS_URL, HighlightKind, ReleaseNotes, SITE_URL, UpdatePhase, UpdateState,
    WHATS_NEW_HINT_DESC, WHATS_NEW_HINT_TITLE,
};
use super::{Act, AreaCtx, UpdateCard};

fn color(ctx: &AreaCtx<'_>, token: &str, fallback: Color32) -> Color32 {
    ctx.palette().color(token).unwrap_or(fallback)
}

/// Width of the card (`.upd-card`).
const CARD_W: f32 = 320.0;

/// Shows `body` as a modal `max_w` wide; Esc or a press off the card adds [`Act::Close`].
fn modal(ui: &Ui, salt: &str, max_w: f32, body: impl FnOnce(&mut Ui, &mut Vec<Act>)) -> Vec<Act> {
    let view = ui.ctx().content_rect().size();
    let mut acts = Vec::new();
    let r = Modal::new(ui.scope_id().with(salt)).show(ui.ctx(), |ui| {
        let w = max_w.min(view.x * 0.94 - 32.0);
        ui.set_width(w);
        // Centered areas get only the room below their center; ask for the full height.
        let h = view.y * 0.92 - 40.0;
        ScrollArea::vertical()
            .max_height(h)
            .min_scrolled_height(h)
            .show(ui, |ui| body(ui, &mut acts));
    });
    let esc = r.is_top_modal && ui.input(|i| i.key_pressed(Key::Escape));
    let off_card = r.backdrop_response.clicked()
        && r.backdrop_response
            .interact_pointer_pos()
            .is_some_and(|p| !r.response.rect.contains(p));
    if esc || off_card {
        acts.push(Act::Close);
    }
    acts
}

/// The X in the top-right corner (`.about-x`, "Close").
fn close_x(ui: &mut Ui, acts: &mut Vec<Act>) {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        if icon_button(ui, "\u{00D7}", "Close").clicked() {
            acts.push(Act::Close);
        }
    });
}

fn centered(ui: &mut Ui, text: RichText) {
    ui.vertical_centered(|ui| {
        ui.add(egui::Label::new(text).truncate());
    });
}

fn link(ui: &mut Ui, text: &str, url: &str, tip: &str, acts: &mut Vec<Act>) {
    let r = tooltip(ui.link(text), tip);
    if r.clicked() {
        acts.push(Act::Link(url.to_owned()));
    }
}

/// The About panel (`aboutHtml`).
pub(super) fn about(
    ui: &Ui,
    ctx: &AreaCtx<'_>,
    version: &str,
    check: Option<Act>,
    took_focus: &mut bool,
) -> Vec<Act> {
    let accent = color(ctx, "accent", Color32::LIGHT_BLUE);
    modal(ui, "about_modal", 540.0, |ui, acts| {
        close_x(ui, acts);
        centered(
            ui,
            RichText::new("LUCID \u{03C0}")
                .size(38.0)
                .strong()
                .color(accent),
        );
        centered(ui, RichText::new("AGENT IDE").size(13.0).strong());
        centered(
            ui,
            RichText::new("Secure agentic IDE \u{00B7} provenance \u{00B7} memory").weak(),
        );
        ui.vertical_centered(|ui| {
            tooltip(
                ui.label(RichText::new(format!("v{version}")).monospace()),
                "App version",
            );
            link(
                ui,
                "lucid-agents.com",
                SITE_URL,
                "Open the LUCID Agent website",
                acts,
            );
            link(
                ui,
                "Documentation",
                DOCS_URL,
                "Open the LUCID documentation in your browser",
                acts,
            );
        });
        ui.add_space(10.0);
        ui.label(
            "LUCID Agent IDE wraps the open agent runtime in a security, provenance, and memory layer. \
             Every tool call is scanned before it runs, untrusted content is delimited and quarantined, \
             and your personalization graph stays encrypted on your own machine. Fail-closed by design.",
        );
        ui.add_space(10.0);
        Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("TECHLEAD 187 LLC").strong());
            one_line_label(ui, "\u{00A9} 2026 TECHLEAD 187 LLC \u{00B7} All rights reserved");
            ui.separator();
            for (k, v) in [
                ("LICENSE", "Business Source License 1.1"),
                ("MODEL", "Source-available \u{00B7} production use OK*"),
                ("CHANGE DATE", "2030-06-27 to MPL-2.0"),
            ] {
                ui.horizontal(|ui| {
                    ui.add_sized([88.0, 16.0], egui::Label::new(RichText::new(k).small().weak()));
                    one_line_label(ui, v);
                });
            }
            ui.label(
                RichText::new(
                    "*Except offering a hosted or embedded product competitive with TECHLEAD 187 LLC. \
                     BUSL-1.1 is source-available, not OSI open-source; each version converts to the \
                     Mozilla Public License 2.0 on its Change Date. See the bundled LICENSE for the full terms.",
                )
                .small()
                .weak(),
            );
        });
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            if button(ui, "Take the tour").clicked() {
                acts.push(Act::Tour);
            }
            if let Some(check) = check {
                let r = tooltip(
                    button(ui, "Check for updates"),
                    "Look for a newer LUCID release now",
                );
                if r.clicked() {
                    acts.push(check);
                }
            }
            if tooltip(button(ui, "What's new"), "Review the latest release notes").clicked() {
                acts.push(Act::WhatsNew);
            }
            let close = button(ui, "Close");
            if !*took_focus {
                close.request_focus();
                *took_focus = true;
            }
            if close.clicked() {
                acts.push(Act::Close);
            }
        });
    })
}

/// The What's new popup (`whatsNewHtml`): header, then the feature and world groups.
pub(super) fn whats_new(
    ui: &Ui,
    ctx: &AreaCtx<'_>,
    notes: &[&ReleaseNotes],
    took_focus: &mut bool,
) -> Vec<Act> {
    let accent = color(ctx, "accent", Color32::LIGHT_BLUE);
    let line = color(ctx, "line", Color32::GRAY);
    modal(ui, "whats_new_modal", 760.0, |ui, acts| {
        close_x(ui, acts);
        centered(ui, RichText::new("What's new in LUCID").size(22.0).strong());
        if let Some(top) = notes.first() {
            centered(
                ui,
                RichText::new(format!("v{} \u{00B7} {}", top.version, top.title)).monospace(),
            );
        }
        for (label, kind) in [
            ("New features", HighlightKind::Feature),
            ("Agent Worlds", HighlightKind::World),
        ] {
            let cards: Vec<_> = notes
                .iter()
                .flat_map(|n| {
                    n.highlights
                        .iter()
                        .filter(move |h| h.kind == kind)
                        .map(move |h| (n, h))
                })
                .collect();
            if cards.is_empty() {
                continue;
            }
            ui.add_space(10.0);
            ui.label(RichText::new(label).strong().size(15.0));
            for (n, h) in cards {
                Frame::group(ui.style())
                    .stroke(Stroke::new(1.0, line))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // The bundled picture is not drawn yet (no image loader); its alt text stands in.
                        Frame::new()
                            .fill(ui.visuals().extreme_bg_color)
                            .inner_margin(6.0)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                one_line_label(ui, &format!("Image: {}", h.alt));
                            });
                        ui.label(
                            RichText::new(format!("New in v{}", n.version))
                                .small()
                                .color(accent),
                        );
                        ui.label(RichText::new(&h.title).strong());
                        ui.label(&h.body);
                        if let Some(url) = h.learn_more.as_deref().filter(|u| model::safe_link(u)) {
                            link(ui, "Learn more", url, "Open in your browser", acts);
                        }
                    });
            }
        }
        ui.add_space(12.0);
        ui.vertical_centered(|ui| {
            let d = button(ui, "Dismiss");
            if !*took_focus {
                d.request_focus();
                *took_focus = true;
            }
            if d.clicked() {
                acts.push(Act::Close);
            }
        });
    })
}

/// The "What's new is saved in About" card, top right like a toast, with Open About and Got it.
pub(super) fn hint(ui: &Ui, ctx: &AreaCtx<'_>) -> Vec<Act> {
    let mut acts = Vec::new();
    let fill = color(ctx, "bg-2", ui.visuals().window_fill);
    let tone = color(ctx, "accent", Color32::LIGHT_BLUE);
    egui::Area::new(ui.scope_id().with("whats_new_hint"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_TOP, vec2(-12.0, 12.0))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style())
                .fill(fill)
                .stroke(Stroke::new(1.0, tone))
                .show(ui, |ui| {
                    ui.set_width(336.0);
                    ui.label(RichText::new(WHATS_NEW_HINT_TITLE).strong());
                    ui.label(WHATS_NEW_HINT_DESC);
                    ui.horizontal(|ui| {
                        if button(ui, "Open About").clicked() {
                            acts.push(Act::OpenAbout);
                        }
                        if button(ui, "Got it").clicked() {
                            acts.push(Act::HintDone);
                        }
                    });
                });
        });
    acts
}

/// The rail button: a painted open book and sparkle, a dot while an update card is held.
pub(super) fn rail_button(ui: &mut Ui, ctx: &AreaCtx<'_>, card: &UpdateCard) -> Response {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(36.0, ui.available_height().min(36.0)), Sense::click());
    let name = card.rail_label();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        // `readmeMark()`: a 24 unit drawing, in the ink of the other rail buttons.
        let fg = if resp.hovered() { "accent-2" } else { "txt-3" };
        let scale = 20.0 / 24.0;
        let s = Stroke::new(1.6 * scale, color(ctx, fg, Color32::GRAY));
        let at = |x: f32, y: f32| rect.center() + (vec2(x, y) - vec2(12.0, 12.0)) * scale;
        p.line(
            vec![at(12.0, 7.2), at(5.8, 6.1), at(5.8, 17.6), at(12.0, 18.7)],
            s,
        );
        p.line(
            vec![at(12.0, 7.2), at(18.2, 6.1), at(18.2, 17.6), at(12.0, 18.7)],
            s,
        );
        p.line_segment([at(12.0, 7.2), at(12.0, 18.7)], s);
        p.circle_filled(
            at(18.4, 4.6),
            1.6 * scale,
            color(ctx, "accent-2", Color32::LIGHT_GREEN),
        );
        if card.is_held() {
            p.circle_filled(
                pos2(rect.right() - 7.0, rect.top() + 7.0),
                4.0,
                color(ctx, "accent", Color32::LIGHT_BLUE),
            );
        }
    }
    tooltip(resp, "About LUCID Agent IDE|Version, license & credits")
}

/// The polite live region (`#updLive`): an invisible node that screen readers read out.
pub(super) fn live_region(ui: &mut Ui, text: &str) {
    let at = ui.max_rect().min;
    let r = ui.allocate_rect(Rect::from_min_size(at, Vec2::splat(1.0)), Sense::hover());
    ui.ctx().accesskit_node_builder(r.id, |n| {
        n.set_role(Role::Status);
        n.set_live(Live::Polite);
        n.set_label(text);
    });
}

/// The card's laid-out size for `s`, measured before it is placed.
pub(super) fn card_size(ui: &Ui, s: &UpdateState) -> Vec2 {
    if let Some(r) = ui
        .ctx()
        .memory(|m| m.area_rect(ui.scope_id().with("update_card")))
    {
        return r.size();
    }
    // The title, then the steps and the bar.
    let mut h = 14.0 * 2.0 + 18.0;
    if s.phase != UpdatePhase::Available {
        h += 10.0 + 22.0 + 10.0 + 6.0 + 6.0 + 16.0;
    }
    if s.detail.is_some() {
        h += 10.0 + ui.text_style_height(&egui::TextStyle::Body) * 2.0;
    }
    for i in 0..s.choices.len() {
        h += if i == 0 { 12.0 + 28.0 } else { 8.0 + 28.0 };
    }
    vec2(CARD_W, h)
}

/// The card at `rect`. Returns the choice picked; `focus` is the choice to focus once placed.
pub(super) fn card(
    ui: &Ui,
    ctx: &AreaCtx<'_>,
    s: &UpdateState,
    pct: u8,
    rect: Rect,
    focus: &mut Option<usize>,
    had_focus: &mut bool,
) -> Option<usize> {
    let tone = color(ctx, "cyan", Color32::LIGHT_BLUE);
    let tint = color(ctx, "cyan-dim", Color32::DARK_BLUE);
    let tone_h = color(ctx, "cyan-txt", tone);
    let mut picked = None;
    egui::Area::new(ui.scope_id().with("update_card"))
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .show(ui.ctx(), |ui| {
            let frame = Frame::popup(ui.style())
                .stroke(Stroke::new(1.0, tone))
                .inner_margin(14.0);
            // Fixed outer width: deriving it from the last frame's size would grow every frame.
            let inner = CARD_W - frame.total_margin().sum().x;
            frame.show(ui, |ui| {
                ui.set_width(inner);
                let title = ui.add(
                    egui::Label::new(RichText::new(s.title()).strong().color(tone_h)).truncate(),
                );
                title.widget_info(|| WidgetInfo::labeled(Role::Label, true, s.title()));
                if s.phase != UpdatePhase::Available {
                    ui.add_space(10.0);
                    ui.columns(3, |cols| {
                        for ((p, label), col) in UpdatePhase::ALL.into_iter().zip(cols) {
                            let on = p == s.phase;
                            let text = RichText::new(label).small().strong();
                            let f = if on {
                                Frame::new().fill(tint)
                            } else {
                                Frame::new()
                            };
                            f.corner_radius(CornerRadius::same(6)).show(col, |ui| {
                                ui.set_width(ui.available_width());
                                ui.vertical_centered(|ui| {
                                    let r =
                                        ui.label(if on { text.color(tone_h) } else { text.weak() });
                                    let name = if on {
                                        format!("{label}, current step")
                                    } else {
                                        label.to_owned()
                                    };
                                    r.widget_info(|| {
                                        WidgetInfo::labeled(Role::ListItem, true, &name)
                                    });
                                });
                            });
                        }
                    });
                    ui.add_space(10.0);
                    let bar = ui.add(
                        egui::ProgressBar::new(f32::from(pct) / 100.0)
                            .desired_height(6.0)
                            .fill(tone),
                    );
                    bar.widget_info(|| {
                        let mut w =
                            WidgetInfo::labeled(Role::ProgressIndicator, true, "Update progress");
                        w.value = Some(f64::from(pct));
                        w
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{pct}%")).small().weak());
                        if let Some(eta) = &s.eta {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(eta).small().weak()).truncate(),
                                );
                            });
                        }
                    });
                }
                if let Some(d) = &s.detail {
                    ui.add_space(10.0);
                    ui.label(RichText::new(d).small());
                }
                if !s.choices.is_empty() {
                    ui.add_space(12.0);
                    picked = choices(ui, &s.choices, tint, focus, had_focus);
                }
            });
        });
    picked
}

/// The choice buttons, first primary. Returns the one picked; Esc picks the last (Later).
fn choices(
    ui: &mut Ui,
    labels: &[String],
    tint: Color32,
    focus: &mut Option<usize>,
    had_focus: &mut bool,
) -> Option<usize> {
    ui.spacing_mut().item_spacing.y = 8.0;
    let mut picked = None;
    let mut focused_now = false;
    let mut btns = Vec::new();
    for (i, label) in labels.iter().enumerate() {
        let mut b = Button::new(label.as_str())
            .truncate()
            .min_size(vec2(ui.available_width(), 28.0));
        if i == 0 {
            b = b.fill(tint);
        }
        let r = tooltip(ui.add(b), label);
        focused_now |= r.has_focus();
        if r.clicked() {
            picked = Some(i);
        }
        btns.push(r);
    }
    // Never steal focus from a field the person is typing in.
    if let Some(b) = focus
        .take()
        .filter(|_| !ui.ctx().text_edit_focused() || focused_now)
        .and_then(|f| btns.get(f))
    {
        b.request_focus();
    }
    // egui drops focus on Esc before widgets run, so last frame's focus decides.
    if (focused_now || *had_focus) && ui.input(|i| i.key_pressed(Key::Escape)) {
        picked = labels.len().checked_sub(1);
    }
    *had_focus = focused_now;
    picked
}
