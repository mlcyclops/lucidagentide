// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The anchored popover (`desktop/renderer/ui.ts` `popover`, P-VOICE.2, P-ASKPLUS.1): a floating
//! card next to an anchor, placed by [`place_popover`] every frame (so a card whose content grows
//! is refit), height-capped so a tall card scrolls, closed by Escape or a press outside it.

use super::toast::keep_clear;
use std::fmt::Debug;
use std::hash::Hash;

use egui::{
    Area, Context, Frame, Id, Key, LayerId, Margin, Modifiers, Order, Popup, Rect, ScrollArea,
    Shape, Ui, Vec2, pos2,
};

use crate::look::{enabled, look};

use super::popover_place::{PlaceOpts, Side, place_popover};

/// The pass a [`Popover`] was last open in.
fn open_id() -> Id {
    Id::unique("lucid-popover-open")
}

/// Puts the panel on `layer` in front; a panel that stays in front asks every frame. Not while a menu
/// is open: the panel would go over the menu it opened.
pub fn raise_panel(ctx: &Context, layer: LayerId) {
    let pass = ctx.cumulative_pass_nr();
    let popover = ctx
        .data(|d| d.get_temp::<u64>(open_id()))
        .is_some_and(|at| at + 1 >= pass);
    if !popover && !Popup::is_any_open(ctx) {
        ctx.move_to_top(layer);
    }
}

/// An anchored popover; build it each frame and call [`Popover::show`].
#[derive(Clone, Copy, Debug)]
pub struct Popover {
    id: Id,
    prefer: Side,
    width: Option<f32>,
    pad: i8,
}

impl Popover {
    /// A popover identified by `id_salt`, preferring below its anchor.
    pub fn new(id_salt: impl Hash + Debug) -> Self {
        Self {
            id: Id::unique(id_salt),
            prefer: Side::Below,
            width: None,
            pad: 12,
        }
    }

    /// The side tried first (a prompt bar's menu prefers [`Side::Above`]).
    #[must_use]
    pub fn prefer(mut self, side: Side) -> Self {
        self.prefer = side;
        self
    }

    /// The card's width, border and padding included (`.popover` is 366px). Unset, it is as wide as its
    /// content, so content that fills or ellipsizes to the room it gets needs this.
    #[must_use]
    pub fn width(mut self, px: f32) -> Self {
        self.width = Some(px);
        self
    }

    /// The room around its content; 12px unless set. A menu whose rows bring their own needs less.
    #[must_use]
    pub fn padding(mut self, px: i8) -> Self {
        self.pad = px;
        self
    }

    /// Show the card next to `anchor` while `*open`; Escape or a press outside the card and the
    /// anchor sets `*open = false`. Returns what `add` returned when shown.
    pub fn show<R>(
        self,
        ctx: &Context,
        anchor: Rect,
        open: &mut bool,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<R> {
        if !*open {
            return None;
        }
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(open_id(), pass));
        // The card's NATURAL size, measured last frame with no cap (zero before the first frame).
        let natural: Vec2 = ctx.data(|d| d.get_temp(self.id)).unwrap_or_default();
        let place = place_popover(
            anchor,
            natural,
            ctx.content_rect().size(),
            PlaceOpts::prefer(self.prefer),
        );
        let kit = enabled(ctx).then(|| &look(ctx).popover);
        // `.popover` itself has no padding; 12px stands in for the `.cfg-sec` its content sat in.
        let frame = kit.map_or_else(
            || Frame::popup(&ctx.global_style()),
            |part| Frame::new().inner_margin(part.margin() + Margin::same(self.pad)),
        );
        let chrome = frame.total_margin().sum();
        let shown = Area::new(self.id)
            .order(Order::Foreground)
            .fixed_pos(pos2(place.left, place.top))
            .show(ctx, |ui| {
                let slot = ui.painter().add(Shape::Noop);
                let out = frame.show(ui, |ui| {
                    if let Some(px) = self.width {
                        ui.set_width((px - chrome.x).max(0.0));
                    }
                    // Both bounds: egui's default minimum (64) would otherwise cut a short card.
                    let cap = (place.max_height - chrome.y).max(0.0);
                    let out = ScrollArea::vertical()
                        .min_scrolled_height(cap)
                        .max_height(cap)
                        .show(ui, add);
                    (out.inner, out.content_size)
                });
                if let Some(part) = kit {
                    let shape = part.rest.shape(ui.painter(), out.response.rect, 1.0);
                    ui.painter().set(slot, shape);
                }
                out.inner
            });
        let (inner, content) = shown.inner;
        let measured = content + chrome;
        if measured != natural {
            ctx.data_mut(|d| d.insert_temp(self.id, measured));
            ctx.request_repaint();
        }
        let card = shown.response.rect;
        // A toast must not lie over an open menu's rows.
        keep_clear(ctx, card);
        let pressed_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !card.contains(p) && !anchor.contains(p))
        });
        if pressed_outside || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            *open = false;
        }
        Some(inner)
    }
}
