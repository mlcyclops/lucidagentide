// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The scroll math behind the catch-up buttons, follow mode and the reading anchor
//! (`desktop/renderer/scroll_jump.ts`, P-SCROLL.1, ADR-0405).
//!
//! Every entry point tolerates what a live scroller produces mid-layout (zero heights, NaN line
//! heights): none may yield a NaN scroll target.

/// Content below the fold (px) before a catch-up button is worth showing.
pub const JUMP_SHOW_PX: f32 = 140.0;
/// The smaller threshold of a fleet lane transcript.
pub const LANE_JUMP_SHOW_PX: f32 = 28.0;
/// Within this many px of the bottom the reader counts as on the newest message.
pub const STICK_PX: f32 = 72.0;

fn num(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

/// A scroller's metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ScrollMetrics {
    /// Full content height.
    pub scroll_height: f32,
    /// Current offset.
    pub scroll_top: f32,
    /// Visible height.
    pub client_height: f32,
}

impl ScrollMetrics {
    /// Metrics from content height, offset and visible height.
    pub fn new(scroll_height: f32, scroll_top: f32, client_height: f32) -> Self {
        Self {
            scroll_height,
            scroll_top,
            client_height,
        }
    }
}

/// Content below the fold; never negative.
pub fn below_fold(m: ScrollMetrics) -> f32 {
    (num(m.scroll_height, 0.0) - num(m.scroll_top, 0.0) - num(m.client_height, 0.0)).max(0.0)
}

/// Should the catch-up buttons show? `threshold` is usually [`JUMP_SHOW_PX`]; NaN falls back to it.
pub fn should_show_jump(m: ScrollMetrics, threshold: f32) -> bool {
    below_fold(m) > num(threshold, JUMP_SHOW_PX).max(0.0)
}

/// One page down minus a line of overlap, floored at `min_step` (usually 80).
pub fn page_step(client_height: f32, line_height: f32, min_step: f32) -> f32 {
    let view = num(client_height, 0.0).max(0.0);
    let line = num(line_height, 0.0).max(0.0);
    (view - line - 8.0).max(num(min_step, 80.0).max(1.0))
}

/// Where a page-down lands, clamped to the bottom.
pub fn page_down_target(m: ScrollMetrics, line_height: f32, min_step: f32) -> f32 {
    let h = num(m.scroll_height, 0.0);
    let top = num(m.scroll_top, 0.0);
    (top + page_step(num(m.client_height, 0.0), line_height, min_step)).min(h.max(0.0))
}

/// Is the chat following new output after this scroll? Only a scroll up the reader drove
/// releases it; reaching the bottom by any means re-engages it. `stick_px` is usually [`STICK_PX`].
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "scroll_jump.ts nextFollow's signature, golden-tested against it"
)]
pub fn next_follow(
    following: bool,
    prev_top: f32,
    m: ScrollMetrics,
    user_driven: bool,
    stick_px: f32,
) -> bool {
    let top = num(m.scroll_top, 0.0);
    if user_driven && top < num(prev_top, top) - 1.0 {
        return false;
    }
    if below_fold(m) < num(stick_px, STICK_PX).max(0.0) {
        return true;
    }
    following
}

/// A scrollable element between an input's target and the chat.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollBox<'a> {
    /// Its offset.
    pub scroll_top: f32,
    /// Its content height.
    pub scroll_height: f32,
    /// Its visible height.
    pub client_height: f32,
    /// Its computed `overflow-y`.
    pub overflow_y: &'a str,
}

impl<'a> ScrollBox<'a> {
    /// A nested scroller.
    pub fn new(
        scroll_top: f32,
        scroll_height: f32,
        client_height: f32,
        overflow_y: &'a str,
    ) -> Self {
        Self {
            scroll_top,
            scroll_height,
            client_height,
            overflow_y,
        }
    }
}

/// Does an upward wheel or key starting inside `chain` (innermost first) move the chat? Not at its
/// top, and not when a nested scroller can still scroll up and absorbs it.
pub fn chat_takes_up_scroll(chat_top: f32, chain: &[ScrollBox<'_>]) -> bool {
    if num(chat_top, 0.0) <= 0.0 {
        return false;
    }
    !chain.iter().any(|n| {
        num(n.scroll_top, 0.0) > 0.0
            && num(n.scroll_height, 0.0) > num(n.client_height, 0.0) + 1.0
            && (n.overflow_y.contains("auto") || n.overflow_y.contains("scroll"))
    })
}

/// One rendered message in the scroller's content coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MsgBox<'a> {
    /// Identity across re-renders (role plus markdown).
    pub key: &'a str,
    /// Top edge.
    pub top: f32,
    /// Height.
    pub height: f32,
}

impl<'a> MsgBox<'a> {
    /// A message box.
    pub fn new(key: &'a str, top: f32, height: f32) -> Self {
        Self { key, top, height }
    }
}

/// Where the reader was: the message at the viewport top and how far into it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollAnchor {
    /// The message key.
    pub key: String,
    /// Its index when taken.
    pub index: usize,
    /// Viewport top minus the message top (negative in the gap above it).
    pub offset: f32,
}

impl ScrollAnchor {
    /// An anchor.
    pub fn new(key: impl Into<String>, index: usize, offset: f32) -> Self {
        Self {
            key: key.into(),
            index,
            offset,
        }
    }
}

/// The reading anchor for `scroll_top`: the first message whose bottom edge is below the viewport
/// top. `None` for an empty thread.
pub fn reading_anchor(boxes: &[MsgBox<'_>], scroll_top: f32) -> Option<ScrollAnchor> {
    let top = num(scroll_top, 0.0);
    boxes.iter().enumerate().find_map(|(i, b)| {
        (num(b.top, 0.0) + num(b.height, 0.0) > top)
            .then(|| ScrollAnchor::new(b.key, i, top - num(b.top, 0.0)))
    })
}

/// The scroll offset that puts the reader back on `a`, or `None` when that message is gone. Among
/// equal keys the one nearest the old index wins (the earlier on a tie).
pub fn anchor_top(boxes: &[MsgBox<'_>], a: &ScrollAnchor) -> Option<f32> {
    let mut best: Option<usize> = None;
    for (i, b) in boxes.iter().enumerate() {
        if b.key == a.key && best.is_none_or(|j| i.abs_diff(a.index) < j.abs_diff(a.index)) {
            best = Some(i);
        }
    }
    best.map(|i| (num(boxes[i].top, 0.0) + num(a.offset, 0.0)).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(h: f32, t: f32, c: f32) -> ScrollMetrics {
        ScrollMetrics::new(h, t, c)
    }

    fn eq(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn below_fold_measures_the_content_under_the_fold() {
        assert!(eq(below_fold(m(1000.0, 0.0, 400.0)), 600.0));
        assert!(eq(below_fold(m(1000.0, 600.0, 400.0)), 0.0));
    }

    #[test]
    fn below_fold_is_never_negative() {
        assert!(eq(below_fold(m(1000.0, 900.0, 400.0)), 0.0));
        assert!(eq(below_fold(m(0.0, 0.0, 0.0)), 0.0));
    }

    #[test]
    fn unusable_metrics_collapse_to_zero() {
        assert!(eq(below_fold(m(f32::NAN, 0.0, 400.0)), 0.0));
        assert!(eq(below_fold(m(1000.0, f32::NAN, 400.0)), 600.0));
    }

    #[test]
    fn hides_until_more_than_a_threshold_is_below() {
        assert!(!should_show_jump(m(1000.0, 0.0, 900.0), JUMP_SHOW_PX));
        assert!(should_show_jump(m(1000.0, 0.0, 800.0), JUMP_SHOW_PX));
        assert!(!should_show_jump(
            m(1000.0, 0.0, 1000.0 - JUMP_SHOW_PX),
            JUMP_SHOW_PX
        ));
    }

    #[test]
    fn a_lane_uses_its_own_smaller_threshold() {
        assert!(!should_show_jump(m(280.0, 0.0, 180.0), JUMP_SHOW_PX));
        assert!(should_show_jump(m(280.0, 0.0, 180.0), LANE_JUMP_SHOW_PX));
    }

    #[test]
    fn a_garbage_threshold_falls_back() {
        assert!(should_show_jump(m(1000.0, 0.0, 800.0), f32::NAN));
        assert!(!should_show_jump(m(1000.0, 0.0, 900.0), f32::NAN));
        assert!(should_show_jump(m(1000.0, 0.0, 800.0), -50.0));
    }

    #[test]
    fn page_step_is_a_viewport_minus_a_line() {
        assert!(eq(page_step(400.0, 28.0, 80.0), 364.0));
    }

    #[test]
    fn page_step_floors_in_a_short_scroller() {
        assert!(eq(page_step(180.0, 18.0, 80.0), 154.0));
        assert!(eq(page_step(60.0, 18.0, 80.0), 80.0));
    }

    #[test]
    fn page_step_never_nan() {
        assert!(eq(page_step(400.0, f32::NAN, 80.0), 392.0));
        assert!(eq(page_step(f32::NAN, f32::NAN, 80.0), 80.0));
    }

    #[test]
    fn page_down_advances_and_clamps() {
        assert!(eq(
            page_down_target(m(2000.0, 0.0, 400.0), 28.0, 80.0),
            364.0
        ));
        assert!(eq(
            page_down_target(m(500.0, 400.0, 400.0), 28.0, 80.0),
            500.0
        ));
    }

    #[test]
    fn page_down_never_nan() {
        assert!(!page_down_target(m(f32::NAN, f32::NAN, f32::NAN), f32::NAN, 80.0).is_nan());
        assert!(!page_down_target(m(0.0, 0.0, 0.0), 0.0, 80.0).is_nan());
    }

    #[test]
    fn a_burst_does_not_release_the_follow() {
        assert!(next_follow(
            true,
            600.0,
            m(1900.0, 600.0, 400.0),
            false,
            STICK_PX
        ));
    }

    #[test]
    fn the_readers_own_scroll_up_releases_it() {
        assert!(!next_follow(
            true,
            600.0,
            m(1000.0, 560.0, 400.0),
            true,
            STICK_PX
        ));
    }

    #[test]
    fn a_programmatic_move_up_keeps_following() {
        assert!(next_follow(
            true,
            600.0,
            m(900.0, 300.0, 400.0),
            false,
            STICK_PX
        ));
    }

    #[test]
    fn reaching_the_bottom_re_engages() {
        assert!(next_follow(
            false,
            300.0,
            m(1000.0, 580.0, 400.0),
            true,
            STICK_PX
        ));
        assert!(next_follow(
            false,
            300.0,
            m(1000.0, 600.0, 400.0),
            false,
            STICK_PX
        ));
    }

    #[test]
    fn scrolling_down_short_of_the_bottom_stays_released() {
        assert!(!next_follow(
            false,
            100.0,
            m(2000.0, 400.0, 400.0),
            true,
            STICK_PX
        ));
    }

    #[test]
    fn a_nested_scroller_absorbs_the_wheel() {
        assert!(!chat_takes_up_scroll(
            5000.0,
            &[ScrollBox::new(200.0, 600.0, 120.0, "auto")]
        ));
    }

    #[test]
    fn with_no_absorbing_scroller_the_chat_moves() {
        assert!(chat_takes_up_scroll(5000.0, &[]));
        assert!(chat_takes_up_scroll(
            5000.0,
            &[ScrollBox::new(200.0, 600.0, 120.0, "visible")]
        ));
        assert!(chat_takes_up_scroll(
            5000.0,
            &[ScrollBox::new(10.0, 120.0, 120.0, "auto")]
        ));
    }

    #[test]
    fn a_chat_at_its_top_cannot_move_up() {
        assert!(!chat_takes_up_scroll(0.0, &[]));
    }

    fn boxes() -> Vec<MsgBox<'static>> {
        vec![
            MsgBox::new("u:hi", 0.0, 100.0),
            MsgBox::new("a:hello", 100.0, 300.0),
            MsgBox::new("u:ok", 400.0, 50.0),
            MsgBox::new("a:done", 450.0, 200.0),
            MsgBox::new("u:ok", 650.0, 50.0),
        ]
    }

    #[test]
    fn the_anchor_is_the_message_at_the_viewport_top() {
        assert_eq!(
            reading_anchor(&boxes(), 250.0),
            Some(ScrollAnchor::new("a:hello", 1, 150.0))
        );
        assert_eq!(reading_anchor(&[], 0.0), None);
    }

    #[test]
    fn a_rerender_that_dropped_older_messages_finds_the_anchor() {
        let a = reading_anchor(&boxes(), 250.0).expect("anchor");
        let shifted: Vec<_> = boxes()[1..]
            .iter()
            .map(|b| MsgBox {
                top: b.top - 100.0,
                ..*b
            })
            .collect();
        assert_eq!(anchor_top(&shifted, &a), Some(150.0));
    }

    #[test]
    fn among_equal_keys_the_nearest_wins() {
        let a = reading_anchor(&boxes(), 660.0).expect("anchor");
        assert_eq!(a.index, 4);
        assert_eq!(anchor_top(&boxes(), &a), Some(660.0));
    }

    #[test]
    fn a_message_that_fell_off_yields_none() {
        assert_eq!(
            anchor_top(&boxes()[2..], &ScrollAnchor::new("a:hello", 1, 10.0)),
            None
        );
    }
}
