// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Placing a native child view over an egui panel.
//!
//! A child view is an OS surface above the GL surface egui paints into, so egui can never
//! draw over it. The rule ([`visible_bounds`]): the view is hidden while any egui overlay
//! (popup, menu, tooltip, modal) intersects its rect.

/// A rectangle in egui logical points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    fn intersect(self, o: Self) -> Option<Self> {
        let (x0, y0) = (self.x.max(o.x), self.y.max(o.y));
        let (x1, y1) = (
            (self.x + self.w).min(o.x + o.w),
            (self.y + self.h).min(o.y + o.h),
        );
        (x1 > x0 && y1 > y0).then_some(Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

/// Bounds in physical pixels, as `wry::Rect` takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width, at least 1.
    pub w: u32,
    /// Height, at least 1.
    pub h: u32,
}

/// Where to show the view for `panel` (its clip rect, already intersected with the scroll
/// area by egui) inside a `viewport` of the window, or `None` to hide it: the panel is
/// off-screen or empty, or an overlay covers part of it. Edges round outward to whole pixels.
pub fn visible_bounds(
    panel: Rect,
    viewport: Rect,
    overlays: &[Rect],
    pixels_per_point: f32,
) -> Option<Bounds> {
    let r = panel.intersect(viewport)?;
    if overlays.iter().any(|o| o.intersect(r).is_some()) {
        return None;
    }
    let px = |v: f32| v * pixels_per_point;
    let (x0, y0) = (px(r.x).floor(), px(r.y).floor());
    let (x1, y1) = (px(r.x + r.w).ceil(), px(r.y + r.h).ceil());
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::as_conversions,
        reason = "rounded window coordinates fit"
    )]
    let b = Bounds {
        x: x0 as i32,
        y: y0 as i32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    };
    (b.w > 0 && b.h > 0).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VP: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 800.0,
        h: 600.0,
    };

    #[test]
    fn fractional_edges_round_outward() {
        let p = Rect {
            x: 10.3,
            y: 10.7,
            w: 5.2,
            h: 5.2,
        };
        // 10.3..15.5 -> 10..16, 10.7..15.9 -> 10..16.
        assert_eq!(
            visible_bounds(p, VP, &[], 1.0),
            Some(Bounds {
                x: 10,
                y: 10,
                w: 6,
                h: 6
            })
        );
    }

    #[test]
    fn scales_and_clips() {
        let p = Rect {
            x: 700.0,
            y: -50.0,
            w: 200.0,
            h: 150.5,
        };
        assert_eq!(
            visible_bounds(p, VP, &[], 1.5),
            Some(Bounds {
                x: 1050,
                y: 0,
                w: 150,
                h: 151
            })
        );
    }

    #[test]
    fn hidden_when_offscreen_or_overlapped() {
        let p = Rect {
            x: 100.0,
            y: 100.0,
            w: 200.0,
            h: 200.0,
        };
        assert_eq!(visible_bounds(Rect { x: 900.0, ..p }, VP, &[], 1.0), None);
        assert_eq!(
            visible_bounds(
                p,
                VP,
                &[Rect {
                    x: 290.0,
                    y: 0.0,
                    w: 50.0,
                    h: 120.0
                }],
                1.0
            ),
            None
        );
        // Touching edges is not an overlap.
        assert!(
            visible_bounds(
                p,
                VP,
                &[Rect {
                    x: 300.0,
                    y: 0.0,
                    w: 50.0,
                    h: 50.0
                }],
                1.0
            )
            .is_some()
        );
    }
}
