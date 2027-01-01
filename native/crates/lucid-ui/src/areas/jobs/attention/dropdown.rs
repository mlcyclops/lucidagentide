// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The layer of the "Needs you" dropdown (`ATTN_POP_Z`, SECURITY-177): above toasts, under
//! tooltips. The kit [`Popover`](lucid_ui_kit::widgets::Popover) sits on `Order::Foreground`, below
//! every toast, so the dropdown places itself the same way on the toasts' order instead.

use egui::{
    Area, Context, Frame, Id, Key, LayerId, Modifiers, Order, Rect, Response, ScrollArea, Tooltip,
    Ui, Vec2, pos2,
};
use lucid_ui_kit::widgets::popover_place::{PlaceOpts, Side, place_popover};

fn layer() -> LayerId {
    LayerId::new(Order::Tooltip, Id::unique("attn-pop"))
}

/// Shows the card below `anchor`, height-capped so a long list scrolls. Escape, or a press outside
/// the card and the anchor, sets `open` to false.
pub(super) fn show<R>(
    ctx: &Context,
    anchor: Rect,
    open: &mut bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let id = layer().id;
    // The card's natural size, measured last frame with no cap (zero before the first).
    let natural: Vec2 = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let place = place_popover(
        anchor,
        natural,
        ctx.content_rect().size(),
        PlaceOpts::prefer(Side::Below),
    );
    let frame = Frame::popup(&ctx.global_style());
    let chrome = frame.total_margin().sum();
    let shown = Area::new(id)
        .order(Order::Tooltip)
        .fixed_pos(pos2(place.left, place.top))
        .show(ctx, |ui| {
            frame
                .show(ui, |ui| {
                    let cap = (place.max_height - chrome.y).max(0.0);
                    let out = ScrollArea::vertical()
                        .min_scrolled_height(cap)
                        .max_height(cap)
                        .show(ui, add);
                    (out.inner, out.content_size)
                })
                .inner
        });
    // Toasts share the order and are drawn later in the frame: ask for the top every frame.
    ctx.move_to_top(layer());
    let (inner, content) = shown.inner;
    let measured = content + chrome;
    if measured != natural {
        ctx.data_mut(|d| d.insert_temp(id, measured));
        ctx.request_repaint();
    }
    let card = shown.response.rect;
    let pressed_outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !card.contains(p) && !anchor.contains(p))
    });
    if pressed_outside || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        *open = false;
    }
    inner
}

/// Keeps `owner`'s tooltip above the open dropdown (`#tip` sits over every layer). Call it only
/// while the dropdown is open.
pub(super) fn keep_tip_above(owner: &Response) {
    owner.ctx.set_sublayer(
        layer(),
        LayerId::new(Order::Tooltip, Tooltip::tooltip_id(owner.id, 0)),
    );
}
