// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure geometry of the Agents rail (`placeModule`, `scrollTarget`, `pageTarget`,
//! `arrowState`, `slotFor`, `readView` in `desktop/renderer/agents_rail.ts`).

/// Agents one arrow click scrolls (`SCROLL_STEP`).
pub(crate) const SCROLL_STEP: f32 = 3.0;

/// Where a popout goes: left of its box, flipped right only when the left has no room, clamped
/// inside the view (`placeModule`). Returns `(x, y, max_h)`; the nub is not drawn here.
pub(crate) fn place_module(
    box_left: f32,
    box_right: f32,
    box_mid_y: f32,
    size: (f32, f32),
    view: (f32, f32),
) -> (f32, f32, f32) {
    const MARGIN: f32 = 8.0;
    const GAP: f32 = 12.0;
    let max_h = (view.1 - 2.0 * MARGIN).max(120.0);
    let (w, h) = (size.0, size.1.min(max_h));
    let mut x = box_left - GAP - w;
    if x < MARGIN {
        x = box_right + GAP;
        if x + w > view.0 - MARGIN {
            x = (box_left - GAP - w).max(MARGIN);
        }
    }
    x = x.max(MARGIN).min((view.0 - MARGIN - w).max(MARGIN));
    let y = (box_mid_y - h / 2.0)
        .max(MARGIN)
        .min((view.1 - MARGIN - h).max(MARGIN));
    (x, y, max_h)
}

fn clamp_top(t: f32, viewport: f32, content: f32) -> f32 {
    t.max(0.0).min((content - viewport).max(0.0))
}

/// One arrow click: `SCROLL_STEP` boxes that way, snapped to whole boxes (`scrollTarget`).
pub(crate) fn scroll_target(top: f32, viewport: f32, content: f32, pitch: f32, dir: f32) -> f32 {
    if pitch <= 0.0 {
        return clamp_top(top, viewport, content);
    }
    clamp_top(
        ((top / pitch).round() + dir * SCROLL_STEP) * pitch,
        viewport,
        content,
    )
}

/// A double-click: the next full page of whole boxes (`pageTarget`).
pub(crate) fn page_target(
    top: f32,
    viewport: f32,
    content: f32,
    pitch: f32,
    gap: f32,
    dir: f32,
) -> f32 {
    if pitch <= 0.0 {
        return clamp_top(top, viewport, content);
    }
    let per = ((viewport + gap) / pitch).floor().max(1.0);
    clamp_top(
        ((top / pitch).round() + dir * per) * pitch,
        viewport,
        content,
    )
}

/// Which arrows show (`arrowState`): `(up, down)`.
pub(crate) fn arrow_state(top: f32, viewport: f32, content: f32) -> (bool, bool) {
    (top > 1.0, top + viewport < content - 1.0)
}

/// The drop slot: how many other centers lie above `center` (`slotFor`).
pub(crate) fn slot_for(other_centers: &[f32], center: f32) -> usize {
    other_centers.iter().filter(|c| **c < center).count()
}

/// The stored view is Agents only when it says so (`readView`).
pub(crate) fn read_view(raw: Option<&str>) -> bool {
    raw == Some("agents")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_prefers_left_and_clamps() {
        let (x, y, _) = place_module(900.0, 960.0, 300.0, (300.0, 200.0), (1000.0, 800.0));
        assert_eq!((x, y), (588.0, 200.0));
        let (_, y, _) = place_module(900.0, 960.0, 10.0, (300.0, 200.0), (1000.0, 800.0));
        assert_eq!(y, 8.0);
        let (_, _, max_h) = place_module(900.0, 960.0, 300.0, (300.0, 2000.0), (1000.0, 800.0));
        assert_eq!(max_h, 784.0);
        let (x, _, _) = place_module(20.0, 80.0, 300.0, (300.0, 200.0), (1000.0, 800.0));
        assert_eq!(x, 92.0);
        let (x, _, _) = place_module(20.0, 80.0, 300.0, (300.0, 200.0), (320.0, 800.0));
        assert_eq!(x, 8.0);
    }

    #[test]
    fn arrow_steps() {
        let p = 56.0;
        assert_eq!(scroll_target(0.0, 500.0, 2000.0, p, 1.0), 3.0 * p);
        assert_eq!(scroll_target(170.0, 500.0, 2000.0, p, 1.0), 6.0 * p);
        assert_eq!(scroll_target(1400.0, 500.0, 2000.0, p, 1.0), 1500.0);
        assert_eq!(scroll_target(100.0, 500.0, 2000.0, p, -1.0), 0.0);
        assert_eq!(scroll_target(100.0, 500.0, 2000.0, 0.0, 1.0), 100.0);
        assert_eq!(page_target(0.0, 500.0, 2000.0, p, 7.0, 1.0), 9.0 * p);
        assert_eq!(page_target(9.0 * p, 500.0, 2000.0, p, 7.0, -1.0), 0.0);
        assert_eq!(page_target(1400.0, 500.0, 2000.0, p, 7.0, 1.0), 1500.0);
        assert_eq!(arrow_state(0.0, 500.0, 2000.0), (false, true));
        assert_eq!(arrow_state(1500.0, 500.0, 2000.0), (true, false));
        assert_eq!(arrow_state(0.0, 500.0, 400.0), (false, false));
    }

    #[test]
    fn slots_and_view() {
        assert_eq!(slot_for(&[10.0, 60.0, 110.0], 5.0), 0);
        assert_eq!(slot_for(&[10.0, 60.0, 110.0], 70.0), 2);
        assert_eq!(slot_for(&[10.0, 60.0, 110.0], 200.0), 3);
        assert!(!read_view(None));
        assert!(read_view(Some("agents")));
        assert!(!read_view(Some("junk")));
    }
}
