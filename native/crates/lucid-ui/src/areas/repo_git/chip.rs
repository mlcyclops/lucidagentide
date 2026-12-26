// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The title bar repo chip and its details card (`desktop/renderer/repo_chip.ts`). The texts come
//! from [`crate::repo_chip`].

use egui::{
    Align, CornerRadius, FontId, Frame, Label, Layout, Margin, RichText, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use lucid_api::workspace::RepoContext;
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{Popover, ToastOpts, ToastTone, button};

use super::glyph::{self, Glyph};
use super::view::color;
use crate::areas::AreaCtx;
use crate::repo_chip::{
    ChipParts, ChipVariant, RepoDetails, chip_parts, hosted_repo, repo_details, repo_tooltip,
};

/// `.tb-chip.repo-chip`: `max-width: min(460px, 34vw)`.
const MAX_W: f32 = 460.0;
const MAX_SHARE: f32 = 0.34;
/// `min-width: 7rem`.
const MIN_W: f32 = 112.0;
/// Room the shell's right end of the title bar (the theme picker) takes.
const BAR_END_W: f32 = 260.0;
const CHIP_H: f32 = 24.0;
const PAD_X: f32 = 10.0;
const GAP: f32 = 6.0;
const ICON: f32 = 12.0;
const ARROW: f32 = 11.0;
/// Padding inside the branch box.
const BOX_PAD: f32 = 5.0;
const CARD_W: f32 = 380.0;
/// `.rc-pop-row` label column.
const LABEL_W: f32 = 86.0;

/// Natural widths of the chip's pieces; zero for a piece it does not have.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Widths {
    name: f32,
    branch: f32,
    push: f32,
    /// About six characters: a cut piece narrower than this hides whole (`trimRepoChip`, #786).
    stub: f32,
}

/// The chip's width for these pieces.
fn width_of(w: Widths) -> f32 {
    let mut total = 2.0 * PAD_X + ICON;
    if w.name > 0.0 {
        total += GAP + w.name;
    }
    if w.branch > 0.0 {
        total += GAP + w.branch + 2.0 * BOX_PAD;
    }
    if w.push > 0.0 {
        total += GAP + ARROW + GAP + w.push;
    }
    total
}

/// Cuts the pieces to fit `cap`: the push target shrinks first and leaves whole (arrow and all)
/// once it would be a stub, then the name shrinks, then the branch leaves.
fn fit(natural: Widths, cap: f32) -> Widths {
    let mut w = natural;
    if w.push > 0.0 && width_of(w) > cap {
        let room = w.push - (width_of(w) - cap);
        w.push = if room >= w.push.min(w.stub) {
            room
        } else {
            0.0
        };
    }
    if width_of(w) > cap {
        w.name = (w.name - (width_of(w) - cap)).max(w.name.min(w.stub));
    }
    if width_of(w) > cap {
        w.branch = 0.0;
    }
    w
}

/// The title bar chip and whether its details card is open.
#[derive(Debug, Default)]
pub(super) struct Chip {
    open: bool,
}

impl Chip {
    /// Draws the chip, its tooltip and, while open, the details card. Nothing is drawn (and the
    /// card closes) unless the repo pushes to a hosted remote.
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, context: Option<&RepoContext>) {
        draw(ui, ctx, context, &mut self.open);
    }
}

fn draw(ui: &mut Ui, ctx: &AreaCtx<'_>, context: Option<&RepoContext>, open: &mut bool) {
    let (Some(view), Some(context)) = (hosted_repo(context), context) else {
        *open = false;
        return;
    };
    // A bar without room for the smallest chip shows none, instead of one over its neighbour.
    if ui.available_width() < MIN_W {
        *open = false;
        return;
    }
    let palette = ctx.palette();
    let parts = chip_parts(view, ChipVariant::Full);
    let response = chip(ui, palette, &parts);
    if response.clicked() {
        *open = !*open;
    }
    let anchor = response.rect;
    if !*open {
        let tip = repo_tooltip(view, context);
        response.on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            ui.label(RichText::new(tip.title).strong());
            ui.label(tip.body);
        });
        return;
    }
    // Main is the only session the composer drives until lane attach is ported.
    let details = repo_details(view, context, "Main");
    let action = Popover::new("lucid-repo-details")
        .show(ui.ctx(), anchor, open, |ui| card(ui, palette, &details))
        .flatten();
    match action {
        Some(Action::Open(url)) => {
            if let Err(refused) = ctx.open_external(&url) {
                ctx.toast(
                    ToastOpts::new("Link not opened", refused.to_string()).tone(ToastTone::Warn),
                );
            }
            *open = false;
        }
        Some(Action::Copy(folder)) => {
            ui.ctx().copy_text(folder);
            *open = false;
        }
        None => {}
    }
}

fn chip(ui: &mut Ui, palette: &Palette, parts: &ChipParts) -> egui::Response {
    let name_font = FontId::proportional(12.0);
    let mono = FontId::monospace(11.0);
    let txt = color(palette, "txt", ui);
    let txt_2 = color(palette, "txt-2", ui);
    let green = color(palette, "green", ui);
    let measure = |ui: &Ui, text: Option<&str>, font: &FontId| {
        text.map_or(0.0, |t| {
            glyph::one_line(ui, t, font.clone(), txt, f32::INFINITY)
                .size()
                .x
                .ceil()
        })
    };
    let natural = Widths {
        name: measure(ui, parts.name.as_deref(), &name_font),
        // `.rc-branch { max-width: 16ch }`.
        branch: measure(ui, parts.branch.as_deref(), &mono).min(measure(
            ui,
            Some("0000000000000000"),
            &mono,
        )),
        push: measure(ui, parts.push.as_deref(), &name_font),
        stub: measure(ui, Some("000000"), &name_font),
    };
    let room = ui.available_width() - BAR_END_W;
    let cap = (ui.ctx().content_rect().width() * MAX_SHARE)
        .min(MAX_W)
        .min(room)
        .max(MIN_W);
    let w = fit(natural, cap);

    let (rect, response) = ui.allocate_exact_size(vec2(width_of(w), CHIP_H), Sense::click());
    let shown = [
        parts.name.as_deref().filter(|_| w.name > 0.0),
        parts.branch.as_deref().filter(|_| w.branch > 0.0),
        parts.push.as_deref().filter(|_| w.push > 0.0),
    ];
    let label = format!(
        "Repository and push target: {}",
        shown.into_iter().flatten().collect::<Vec<_>>().join(", ")
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));

    let line = if response.hovered() || response.has_focus() {
        "line-strong"
    } else {
        "line"
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(12),
        color(palette, "bg-2", ui),
        Stroke::new(1.0, color(palette, line, ui)),
        StrokeKind::Inside,
    );
    let mid = rect.center().y;
    let icon =
        |x: f32, size: f32| egui::Rect::from_min_size(pos2(x, mid - size / 2.0), vec2(size, size));
    let mut x = rect.left() + PAD_X;
    glyph::paint(
        painter,
        icon(x, ICON),
        Glyph::Git,
        color(palette, "accent-2", ui),
    );
    x += ICON;
    let put = |x: f32, piece: &str, font: &FontId, color, width: f32| {
        let galley = glyph::one_line(ui, piece, font.clone(), color, width);
        painter.galley(pos2(x, mid - galley.size().y / 2.0), galley, color);
    };
    if let Some(name) = shown[0] {
        x += GAP;
        put(x, name, &name_font, txt, w.name);
        x += w.name;
    }
    if let Some(branch) = shown[1] {
        x += GAP;
        let boxed =
            egui::Rect::from_min_size(pos2(x, mid - 8.0), vec2(w.branch + 2.0 * BOX_PAD, 16.0));
        painter.rect(
            boxed,
            CornerRadius::same(5),
            color(palette, "bg-1", ui),
            Stroke::new(1.0, color(palette, "line-soft", ui)),
            StrokeKind::Inside,
        );
        put(x + BOX_PAD, branch, &mono, txt_2, w.branch);
        x += boxed.width();
    }
    if let Some(push) = shown[2] {
        x += GAP;
        glyph::paint(painter, icon(x, ARROW), Glyph::ArrowRight, green);
        x += ARROW + GAP;
        put(x, push, &name_font, green, w.push);
    }
    response
}

/// What a press in the card asks for.
enum Action {
    Open(String),
    Copy(String),
}

fn tag(ui: &mut Ui, palette: &Palette, text: &str) {
    let line = color(palette, "line", ui);
    let dim = color(palette, "txt-3", ui);
    Frame::new()
        .stroke(Stroke::new(1.0, line))
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.add(Label::new(RichText::new(text).small().color(dim)).extend());
        });
}

fn row(ui: &mut Ui, palette: &Palette, label: &str, value: RichText) {
    let dim = color(palette, "txt-3", ui);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            vec2(LABEL_W, 16.0),
            Layout::left_to_right(Align::Min),
            |ui| {
                ui.set_min_width(LABEL_W);
                ui.add(Label::new(RichText::new(label).color(dim)).extend());
            },
        );
        ui.vertical(|ui| {
            ui.add(Label::new(value).wrap());
        });
    });
}

fn card(ui: &mut Ui, palette: &Palette, details: &RepoDetails) -> Option<Action> {
    ui.set_width(CARD_W);
    ui.spacing_mut().item_spacing = vec2(8.0, 7.0);
    let txt = color(palette, "txt", ui);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        glyph::paint(
            ui.painter(),
            rect,
            Glyph::Git,
            color(palette, "accent-2", ui),
        );
        ui.label(RichText::new(&details.name).strong().color(txt));
        if details.worktree {
            tag(ui, palette, "worktree");
        }
        tag(ui, palette, &details.subject);
    });
    let code = |s: &str| RichText::new(s).monospace().color(txt);
    row(ui, palette, "Folder", code(&details.folder));
    row(ui, palette, "Branch", code(&details.branch));
    let green = color(palette, "green", ui);
    row(
        ui,
        palette,
        "Pushes to",
        RichText::new(&details.pushes_to).strong().color(green),
    );
    if let Some(remote) = &details.remote {
        row(ui, palette, "Remote", code(remote));
    }
    let dim = color(palette, "txt-3", ui);
    ui.add(Label::new(RichText::new(&details.note).small().color(dim)).wrap());
    if let Some(also) = &details.also_changed {
        row(ui, palette, "Also changed", RichText::new(also).color(txt));
    }
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        if let Some(open) = &details.open
            && button(ui, &open.label).clicked()
        {
            action = Some(Action::Open(open.url.clone()));
        }
        if button(ui, "Copy folder path").clicked() {
            action = Some(Action::Copy(details.folder.clone()));
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    const NATURAL: Widths = Widths {
        name: 90.0,
        branch: 40.0,
        push: 150.0,
        stub: 40.0,
    };

    #[test]
    fn the_push_target_shrinks_then_leaves_whole_before_anything_else_is_cut() {
        let full = width_of(NATURAL);
        assert_eq!(fit(NATURAL, full), NATURAL);
        let cut = fit(NATURAL, full - 50.0);
        assert_eq!((cut.name, cut.branch, cut.push), (90.0, 40.0, 100.0));
        // 120 points over leaves 30 for the push, under the 40 point stub.
        let dropped = fit(NATURAL, full - 120.0);
        assert_eq!(
            (dropped.name, dropped.branch, dropped.push),
            (90.0, 40.0, 0.0)
        );
    }

    #[test]
    fn then_the_name_shrinks_and_last_the_branch_leaves() {
        let no_push = Widths {
            push: 0.0,
            ..NATURAL
        };
        let w = fit(NATURAL, width_of(no_push) - 30.0);
        assert_eq!((w.name, w.branch, w.push), (60.0, 40.0, 0.0));
        let w = fit(NATURAL, MIN_W);
        assert_eq!((w.name, w.branch, w.push), (40.0, 0.0, 0.0));
        assert!(width_of(w) <= MIN_W);
    }
}
