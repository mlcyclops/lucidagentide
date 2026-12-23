// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drag-to-resize for the side panels of this unit (`initResize`, app.ts): the Meetings panel and
//! the Remote agents view. The area draws the handle on its left edge; the shell reads the width.

use egui::{Context, CursorIcon, Id, Rect, Role, Sense, Ui, WidgetInfo, vec2};
use lucid_ui_kit::look::look;

use crate::areas::{AreaId, UiPrefs};

/// The least room a dragged panel leaves beside it.
const KEEP: f32 = 200.0;

/// The `localStorage` key and the drag limits of a resizable panel.
fn spec(id: AreaId, _window: f32) -> Option<(&'static str, f32, f32)> {
    match id {
        AreaId::Meetings => Some(("lucid.meetings-w", 300.0, 720.0)),
        _ => None,
    }
}

fn live_key(id: AreaId) -> Id {
    Id::unique(("lucid-panel-width", id.module()))
}

/// The width the user dragged panel `id` to, within what `room` allows; `None` for the default.
pub(crate) fn chosen_width(
    ctx: &Context,
    prefs: &dyn UiPrefs,
    id: AreaId,
    room: f32,
) -> Option<f32> {
    let (key, min, max) = spec(id, ctx.content_rect().width())?;
    let live = ctx.data(|d| d.get_temp::<f32>(live_key(id)));
    let w = match live {
        Some(w) => w,
        None => prefs.get(key)?.parse::<f32>().ok()?,
    };
    w.is_finite()
        .then(|| w.clamp(min, max).min((room - KEEP).max(min)))
}

/// The handle on the left edge of `panel`.
pub(crate) fn handle(ui: &mut Ui, prefs: &dyn UiPrefs, id: AreaId, panel: Rect) {
    let Some((key, min, max)) = spec(id, ui.ctx().content_rect().width()) else {
        return;
    };
    let at = Rect::from_min_size(panel.min, vec2(6.0, panel.height()));
    let name = format!("Resize {}", id.title());
    let r = ui.interact(at, ui.scope_id().with("resize"), Sense::drag());
    r.widget_info(|| WidgetInfo::labeled(Role::Splitter, true, &name));
    if r.hovered() || r.dragged() {
        let accent = look(ui.ctx()).accent.gamma_multiply(0.45);
        ui.painter().rect_filled(at, 0, accent);
    }
    if r.dragged()
        && let Some(pointer) = r.interact_pointer_pos()
    {
        let w = (panel.right() - pointer.x).clamp(min, max).round();
        ui.data_mut(|d| d.insert_temp(live_key(id), w));
        ui.ctx().request_repaint();
    }
    if r.drag_stopped()
        && let Some(w) = ui.data_mut(|d| {
            let w = d.get_temp::<f32>(live_key(id));
            d.remove::<f32>(live_key(id));
            w
        })
    {
        // A width that cannot be kept is the default again next time; nothing is lost.
        let _unkept = prefs.set(key, &format!("{w:.0}"));
    }
    r.on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
}
