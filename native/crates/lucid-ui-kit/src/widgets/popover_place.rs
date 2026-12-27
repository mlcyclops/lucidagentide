// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where an anchored popover goes (`desktop/renderer/popover_place.ts`, P-VOICE.2, ADR-0247).
//!
//! Pure: rectangles in, coordinates out. The card flips above when it does not fit below, and when it
//! fits neither side it takes the roomier one and caps its height so it scrolls instead of clipping.

use egui::{Rect, Vec2};

/// The popover's base layer (styles.css `.popover`).
pub const POPOVER_Z: i32 = 95;
/// The tooltip layer (`#tip`): a lifted popover stays below it so its row tips still show.
const TIP_Z: i32 = 260;

/// The z-index a popover needs to open in front of its anchor's layer, or `None` when the base layer
/// already is. `ancestor_z` lists the z-index of every positioned ancestor; `None` is `auto`.
pub fn popover_layer(ancestor_z: &[Option<i32>]) -> Option<i32> {
    let top = ancestor_z.iter().flatten().copied().max()?;
    (top >= POPOVER_Z).then(|| top.saturating_add(1).min(TIP_Z - 1))
}

/// The side of the anchor a popover opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set: a popover opens above or below its anchor"
)]
pub enum Side {
    /// Above the anchor (a prompt bar's menu).
    Above,
    /// Below the anchor (reading order, the default).
    #[default]
    Below,
}

/// Placement knobs; `Default` is the TS defaults (gap 8, margin 10, prefer below).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PlaceOpts {
    /// Space between the anchor and the card.
    pub gap: f32,
    /// Minimum distance the card keeps from every viewport edge.
    pub margin: f32,
    /// The side tried first.
    pub prefer: Side,
}

impl Default for PlaceOpts {
    fn default() -> Self {
        Self {
            gap: 8.0,
            margin: 10.0,
            prefer: Side::Below,
        }
    }
}

impl PlaceOpts {
    /// The defaults with `prefer` set.
    pub fn prefer(side: Side) -> Self {
        Self {
            prefer: side,
            ..Self::default()
        }
    }
}

/// Where the card goes.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PopoverPlacement {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// The height cap: the natural height when it fits, smaller when the card must scroll.
    pub max_height: f32,
    /// The side it opened on.
    pub side: Side,
}

/// Place a card of NATURAL size `card` next to `anchor` (only its top, bottom and left edges count)
/// inside a viewport of `viewport` size.
pub fn place_popover(
    anchor: Rect,
    card: Vec2,
    viewport: Vec2,
    opts: PlaceOpts,
) -> PopoverPlacement {
    let PlaceOpts {
        gap,
        margin,
        prefer,
    } = opts;
    let room_below = (viewport.y - anchor.bottom() - gap - margin).max(0.0);
    let room_above = (anchor.top() - gap - margin).max(0.0);
    let fits_below = card.y <= room_below;
    let fits_above = card.y <= room_above;
    // Neither fits: prefer-above keeps above on a tie, prefer-below keeps below.
    let side = match prefer {
        Side::Above if fits_above || (!fits_below && room_above >= room_below) => Side::Above,
        Side::Below if !fits_below && (fits_above || room_above > room_below) => Side::Above,
        Side::Above | Side::Below => Side::Below,
    };
    let max_height = card.y.min(if side == Side::Above {
        room_above
    } else {
        room_below
    });
    PopoverPlacement {
        left: margin.max(anchor.left().min(viewport.x - card.x - margin)),
        top: if side == Side::Above {
            margin.max(anchor.top() - gap - max_height)
        } else {
            anchor.bottom() + gap
        },
        max_height,
        side,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    const VIEW: Vec2 = vec2(1270.0, 860.0);
    const MENU: Vec2 = vec2(236.0, 100.0);

    fn anchor(top: f32, bottom: f32, left: f32) -> Rect {
        Rect::from_min_max(pos2(left, top), pos2(left + 30.0, bottom))
    }

    // popoverLayer
    #[test]
    fn a_menu_inside_ask_lucid_is_lifted_below_the_tooltip_layer() {
        assert_eq!(popover_layer(&[None, Some(3), Some(250), None]), Some(251));
    }

    #[test]
    fn an_anchor_under_the_base_keeps_the_base_layer() {
        assert_eq!(popover_layer(&[None, Some(55), Some(5)]), None);
        assert_eq!(popover_layer(&[]), None);
    }

    #[test]
    fn a_layer_level_with_the_base_is_lifted_and_never_reaches_the_tip_layer() {
        assert_eq!(popover_layer(&[Some(POPOVER_Z)]), Some(POPOVER_Z + 1));
        assert_eq!(popover_layer(&[Some(5000)]), Some(259));
    }

    // placePopover prefer
    #[test]
    fn a_prompt_bar_menu_opens_above_when_it_fits() {
        let mid = anchor(594.0, 634.0, 456.0);
        let p = place_popover(mid, MENU, VIEW, PlaceOpts::prefer(Side::Above));
        assert_eq!(p.side, Side::Above);
        assert!(p.top + p.max_height <= mid.top());
    }

    #[test]
    fn without_a_preference_below_is_kept() {
        let mid = anchor(594.0, 634.0, 456.0);
        assert_eq!(
            place_popover(mid, MENU, VIEW, PlaceOpts::default()).side,
            Side::Below
        );
    }

    #[test]
    fn prefer_above_falls_back_below_when_only_below_fits() {
        let near_top = anchor(60.0, 96.0, 40.0);
        assert_eq!(
            place_popover(near_top, MENU, VIEW, PlaceOpts::prefer(Side::Above)).side,
            Side::Below
        );
    }

    #[test]
    fn when_neither_side_fits_prefer_above_takes_the_roomier_side_and_caps() {
        let p = place_popover(
            anchor(300.0, 340.0, 10.0),
            vec2(236.0, 900.0),
            VIEW,
            PlaceOpts::prefer(Side::Above),
        );
        assert_eq!(p.side, Side::Below);
        assert!((p.max_height - (860.0 - 340.0 - 8.0 - 10.0)).abs() < f32::EPSILON);
    }
}
