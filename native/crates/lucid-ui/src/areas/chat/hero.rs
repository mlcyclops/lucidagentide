// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The empty conversation (`.chat-hint`): the pi block and two lines.

use egui::{Rect, Sense, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{BoxShadow, Gradient, alpha, box_shadows, fill_rect, paint_svg};
use lucid_ui_kit::type_scale::TypeStyle;
use lucid_ui_kit::widgets::icons::PI_MARK;

/// `padding-top` of `.chat` (22, less the 8 the shell leaves) and of `.chat-hint`.
const TOP: f32 = 14.0 + 64.0;
/// `.chat-hint .bs`: a 46 px box drawn at `scale(1.5)`, which moves nothing around it.
const BOX: f32 = 46.0;
const SCALE: f32 = 1.5;
/// `.chat-hint { gap }`.
const GAP: f32 = 9.0;

pub(super) fn ui(ui: &mut Ui, title: &str, detail: &str) {
    let l = look(ui.ctx());
    ui.spacing_mut().item_spacing.y = 0.0;
    ui.vertical_centered(|ui| {
        ui.add_space(TOP);
        let (slot, _) = ui.allocate_exact_size(vec2(BOX, BOX), Sense::hover());
        let block = Rect::from_center_size(slot.center(), slot.size() * SCALE);
        let radius = 14.0 * SCALE;
        let glow = BoxShadow {
            offset: vec2(0.0, 0.0),
            blur: 22.0 * SCALE,
            spread: 0.0,
            color: alpha(l.accent, 0.4),
            inset: false,
        };
        let top = BoxShadow {
            offset: vec2(0.0, SCALE),
            blur: 0.0,
            color: alpha(l.tint, 0.18),
            inset: true,
            ..glow
        };
        let p = ui.painter();
        box_shadows(p, block, radius, [glow].iter());
        fill_rect(
            p,
            block,
            radius,
            &Gradient::linear(150.0, l.accent, l.accent_deep).into(),
        );
        box_shadows(p, block, radius, [top].iter());
        let mark = Rect::from_center_size(block.center(), vec2(16.0, 16.0) * SCALE);
        paint_svg(p, mark, PI_MARK, l.on_fill);

        ui.add_space(GAP + 8.0);
        let h = TypeStyle::new(18.0).weight(600.0).spacing(-0.18);
        h.line_label(ui, title, l.txt);
        ui.add_space(GAP);
        TypeStyle::new(13.5)
            .line(1.62)
            .line_label(ui, detail, l.txt_2);
    });
}
