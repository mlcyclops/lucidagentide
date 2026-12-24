// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure rules behind the toast stack (`desktop/renderer/toast_stack.ts`, P-TOAST.2).
//!
//! Layout: newest toast on top. Collapsed, older toasts tuck behind the newest and peek out
//! [`PEEK`] px each, smaller and dimmer, [`MAX_PEEK`] at most; expanded, every toast sits in a
//! column [`GAP`] apart at its own measured height. Life: a toast counts down, fades for
//! [`FADE_MS`], then goes; hover pauses the countdown; a fading toast the pointer reaches is
//! rescued and stays until dismissed. Heights and elapsed milliseconds in, positions and phases out.

/// At most this many toasts are alive; the oldest is dropped when another arrives.
pub const MAX_ALIVE: usize = 5;
/// Collapsed, this many older toasts show behind the newest.
pub const MAX_PEEK: usize = 3;
/// Space between toasts in the expanded column.
pub const GAP: f32 = 10.0;
/// Collapsed, each older toast's bottom edge shows this far below the one in front of it.
pub const PEEK: f32 = 9.0;
/// Each step back is this much smaller.
pub const SCALE_STEP: f32 = 0.05;
/// Each step back is this much dimmer.
pub const DIM_STEP: f32 = 0.2;
/// Room around a toast that its clip leaves for the glow and shadow.
pub const GLOW_PAD: f32 = 28.0;
/// An expired toast fades this long before it goes.
pub const FADE_MS: f64 = 700.0;
/// A dismissed toast fades this long.
pub const CLOSE_MS: f64 = 220.0;
/// The countdown's clock.
pub const TICK_MS: f64 = 100.0;

/// Where one toast sits: `y` is its top edge below the stack's top, `scale` is about its top
/// center, `clip` is the bottom inset (positive cuts the toast, `-GLOW_PAD` leaves its glow).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Slot {
    /// Top edge below the stack's top.
    pub y: f32,
    /// Scale about the top center.
    pub scale: f32,
    /// Opacity.
    pub opacity: f32,
    /// Bottom clip inset in px.
    pub clip: f32,
    /// Waiting invisible behind the last peeking toast.
    pub hidden: bool,
}

const fn open(y: f32) -> Slot {
    Slot {
        y,
        scale: 1.0,
        opacity: 1.0,
        clip: -GLOW_PAD,
        hidden: false,
    }
}

/// `heights[0]` is the newest toast; older ones sit behind it, each showing [`PEEK`] px more than
/// the one before. A toast taller than the newest is cut to the newest's height.
pub fn collapsed_slots(heights: &[f32]) -> Vec<Slot> {
    let front = heights.first().copied().unwrap_or(0.0);
    let mut depth = 0.0_f32;
    heights
        .iter()
        .enumerate()
        .map(|(i, &h)| {
            if i == 0 {
                return open(0.0);
            }
            if i <= MAX_PEEK {
                depth += 1.0;
            }
            let scale = 1.0 - SCALE_STEP * depth;
            let hidden = i > MAX_PEEK;
            Slot {
                y: front + PEEK * depth - h.min(front) * scale,
                scale,
                opacity: if hidden { 0.0 } else { 1.0 - DIM_STEP * depth },
                clip: (h - front).max(0.0),
                hidden,
            }
        })
        .collect()
}

/// Every toast in one column, [`GAP`] apart. Toasts past `avail` px tuck behind the last one that
/// fits, like the collapsed stack. The first toast always shows. Pass `f32::INFINITY` for no limit.
pub fn expanded_slots(heights: &[f32], avail: f32) -> Vec<Slot> {
    let mut slots: Vec<Slot> = Vec::with_capacity(heights.len());
    let mut bottom = 0.0;
    for &h in heights {
        let top = if slots.is_empty() { 0.0 } else { bottom + GAP };
        if !slots.is_empty() && top + h > avail {
            break;
        }
        slots.push(open(top));
        bottom = top + h;
    }
    if let Some(last) = slots.len().checked_sub(1)
        && slots.len() < heights.len()
    {
        let base = slots[last].y;
        let tucked = collapsed_slots(&heights[last..]);
        slots.extend(
            tucked
                .into_iter()
                .skip(1)
                .map(|s| Slot { y: base + s.y, ..s }),
        );
    }
    slots
}

/// How many of the oldest toasts to drop so `alive` fits [`MAX_ALIVE`].
pub fn overflow(alive: usize) -> usize {
    alive.saturating_sub(MAX_ALIVE)
}

/// A toast's phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of toast_stack.ts Phase"
)]
pub enum Phase {
    /// Counting down (or waiting forever).
    Live,
    /// Its time is spent and it fades out.
    Fading,
    /// Rescued mid-fade: stays until dismissed.
    Sticky,
    /// Dismissed, fading out for [`CLOSE_MS`].
    Closing,
    /// Gone; remove it.
    Gone,
}

/// One toast's life. `total` is infinite for a toast without a timeout; `left` counts the timeout
/// down and `fade` counts the fade down once `left` is spent. Milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Life {
    /// The phase.
    pub phase: Phase,
    /// The timeout, `f64::INFINITY` for none.
    pub total: f64,
    /// Countdown left.
    pub left: f64,
    /// Fade left.
    pub fade: f64,
}

impl Life {
    /// A new life; a missing, zero or negative timeout never expires.
    pub fn start(timeout: Option<f64>) -> Self {
        let total = timeout.filter(|&t| t > 0.0).unwrap_or(f64::INFINITY);
        Self {
            phase: Phase::Live,
            total,
            left: total,
            fade: FADE_MS,
        }
    }

    /// `dt` ms went by. While `held` (the stack is hovered or focused) a live countdown stands still;
    /// a fading toast keeps fading (only [`Life::touch`] saves it); sticky and closing do not age.
    #[must_use]
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "toast_stack.ts advance(life, dt, held), golden-tested against it"
    )]
    pub fn advance(self, dt: f64, held: bool) -> Self {
        match self.phase {
            Phase::Live => {
                if held || self.total == f64::INFINITY {
                    return self;
                }
                let left = self.left - dt;
                if left > 0.0 {
                    return Self { left, ..self };
                }
                let fade = self.fade + left; // the overshoot already counts as fade
                if fade > 0.0 {
                    Self {
                        phase: Phase::Fading,
                        left: 0.0,
                        fade,
                        ..self
                    }
                } else {
                    Self {
                        phase: Phase::Gone,
                        left: 0.0,
                        fade: 0.0,
                        ..self
                    }
                }
            }
            Phase::Fading => {
                let fade = self.fade - dt;
                if fade > 0.0 {
                    Self { fade, ..self }
                } else {
                    Self {
                        phase: Phase::Gone,
                        fade: 0.0,
                        ..self
                    }
                }
            }
            Phase::Sticky | Phase::Closing | Phase::Gone => self,
        }
    }

    /// The pointer or keyboard focus reached it: a fading toast is rescued and stays.
    #[must_use]
    pub fn touch(self) -> Self {
        if self.phase == Phase::Fading {
            Self {
                phase: Phase::Sticky,
                fade: FADE_MS,
                ..self
            }
        } else {
            self
        }
    }

    /// The user (or the cap) dismissed it. A gone toast stays gone.
    #[must_use]
    pub fn close(self) -> Self {
        match self.phase {
            Phase::Gone | Phase::Closing => self,
            Phase::Live | Phase::Fading | Phase::Sticky => Self {
                phase: Phase::Closing,
                ..self
            },
        }
    }

    /// Time left as 0..=1 for the progress hairline; a toast without a timeout reads full.
    pub fn fraction(&self) -> f64 {
        if self.phase != Phase::Live {
            return 0.0;
        }
        if self.total == f64::INFINITY {
            1.0
        } else {
            (self.left / self.total).clamp(0.0, 1.0)
        }
    }

    /// Whether it needs the clock: a countdown that can run out, or a fade that can finish.
    pub fn ticking(&self) -> bool {
        (self.phase == Phase::Live && self.total != f64::INFINITY) || self.phase == Phase::Fading
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bottom_of(s: &Slot, h: f32, cut: f32) -> f32 {
        s.y + (h - cut) * s.scale
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    // collapsedSlots
    #[test]
    fn the_newest_toast_sits_at_the_top_full_size() {
        assert_eq!(collapsed_slots(&[80.0]), vec![open(0.0)]);
        assert_eq!(collapsed_slots(&[]), vec![]);
    }

    #[test]
    fn each_older_toast_peeks_below_the_one_in_front() {
        let heights = [80.0, 120.0, 50.0, 60.0];
        let slots = collapsed_slots(&heights);
        let mut peek = 0.0;
        for i in 1..slots.len() {
            peek += PEEK;
            let s = &slots[i];
            assert!(close(
                bottom_of(s, heights[i], (heights[i] - 80.0).max(0.0)),
                80.0 + peek
            ));
            assert!(s.scale < slots[i - 1].scale);
            assert!(s.opacity < slots[i - 1].opacity);
            assert!(!s.hidden);
        }
    }

    #[test]
    fn a_toast_taller_than_the_newest_is_cut() {
        let s = collapsed_slots(&[80.0, 120.0]);
        assert!(close(s[0].clip, -GLOW_PAD));
        assert!(close(s[1].clip, 40.0));
        assert!(s[1].y >= 0.0);
        assert!(close(s[1].y, 80.0 + PEEK - 80.0 * 0.95));
    }

    #[test]
    fn a_shorter_toast_sits_lower_with_no_cut() {
        let s = collapsed_slots(&[80.0, 50.0]);
        assert!(close(s[1].clip, 0.0));
        assert!(close(s[1].y, 80.0 + PEEK - 50.0 * 0.95));
    }

    #[test]
    fn only_max_peek_older_toasts_show() {
        let slots = collapsed_slots(&[70.0; 5]);
        assert!(
            slots[..=MAX_PEEK]
                .iter()
                .all(|s| !s.hidden && s.opacity > 0.0)
        );
        let (last, extra) = (slots[MAX_PEEK], slots[MAX_PEEK + 1]);
        assert!(extra.hidden);
        assert!(close(extra.opacity, 0.0));
        assert!(close(extra.y, last.y));
        assert!(close(extra.scale, last.scale));
    }

    // expandedSlots
    #[test]
    fn a_column_from_each_toast_height_with_gap_between() {
        let slots = expanded_slots(&[80.0, 120.0, 50.0, 64.0], f32::INFINITY);
        let ys: Vec<f32> = slots.iter().map(|s| s.y).collect();
        assert_eq!(ys, vec![0.0, 90.0, 220.0, 280.0]);
        assert!(slots.iter().all(|s| *s == open(s.y)));
    }

    #[test]
    fn the_rest_tuck_behind_the_last_toast_that_fits() {
        let heights = [80.0, 120.0, 50.0, 60.0, 70.0];
        let slots = expanded_slots(&heights, 260.0);
        assert!(close(slots[0].y, 0.0) && close(slots[1].y, 90.0));
        assert!(slots[2].scale < 1.0);
        assert!(slots[3].scale < slots[2].scale);
        let bottom = |i: usize| bottom_of(&slots[i], heights[i], slots[i].clip.max(0.0));
        assert!(close(bottom(2), 210.0 + PEEK));
        assert!(close(bottom(3), 210.0 + 2.0 * PEEK));
    }

    #[test]
    fn the_first_toast_always_shows() {
        let tucked: Vec<bool> = expanded_slots(&[400.0, 50.0], 100.0)
            .iter()
            .map(|s| s.scale < 1.0)
            .collect();
        assert_eq!(tucked, vec![false, true]);
        assert_eq!(expanded_slots(&[], 100.0), vec![]);
    }

    // overflow
    #[test]
    fn more_than_max_alive_drops_the_oldest() {
        assert_eq!(MAX_ALIVE, 5);
        assert_eq!(overflow(5), 0);
        assert_eq!(overflow(6), 1);
        assert_eq!(overflow(8), 3);
        assert_eq!(overflow(0), 0);
    }

    // a toast's life
    #[test]
    fn counts_down_then_fades_then_goes() {
        let mut l = Life::start(Some(1000.0));
        assert_eq!((l.phase, l.left, l.total), (Phase::Live, 1000.0, 1000.0));
        l = l.advance(400.0, false);
        assert_eq!((l.phase, l.left), (Phase::Live, 600.0));
        l = l.advance(600.0, false);
        assert_eq!(l.phase, Phase::Fading);
        l = l.advance(FADE_MS - 1.0, false);
        assert_eq!(l.phase, Phase::Fading);
        assert_eq!(l.advance(1.0, false).phase, Phase::Gone);
    }

    #[test]
    fn an_overshoot_counts_as_fade_and_a_huge_one_skips_it() {
        let l = Life::start(Some(1000.0)).advance(1100.0, false);
        assert_eq!((l.phase, l.fade), (Phase::Fading, FADE_MS - 100.0));
        assert_eq!(
            Life::start(Some(1000.0))
                .advance(1000.0 + FADE_MS + 50.0, false)
                .phase,
            Phase::Gone
        );
    }

    #[test]
    fn a_held_stack_pauses_the_countdown() {
        let l = Life::start(Some(1000.0))
            .advance(300.0, false)
            .advance(5000.0, true)
            .advance(5000.0, true);
        assert_eq!((l.phase, l.left), (Phase::Live, 700.0));
        assert!((l.fraction() - 0.7).abs() < 1e-9);
        let l = l.advance(650.0, false);
        assert_eq!((l.phase, l.left), (Phase::Live, 50.0));
        assert_eq!(l.advance(50.0, false).phase, Phase::Fading);
    }

    #[test]
    fn a_toast_without_a_timeout_never_ages() {
        for t in [None, Some(0.0), Some(-5.0)] {
            let l = Life::start(t);
            assert_eq!(l.advance(1e9, false), l);
            assert!((l.fraction() - 1.0).abs() < f64::EPSILON);
            assert!(!l.ticking());
        }
    }

    #[test]
    fn touching_a_fading_toast_rescues_it() {
        let l = Life::start(Some(500.0)).advance(600.0, false);
        assert_eq!(l.phase, Phase::Fading);
        let l = l.touch();
        assert_eq!(l.phase, Phase::Sticky);
        assert_eq!(l.advance(1e9, false), l);
        assert_eq!(l.advance(1e9, true), l);
        assert!(l.fraction().abs() < f64::EPSILON);
        assert!(!l.ticking());
    }

    #[test]
    fn touching_a_live_toast_changes_nothing() {
        let l = Life::start(Some(500.0));
        assert_eq!(l.touch(), l);
    }

    #[test]
    fn a_fading_toast_keeps_fading_while_held() {
        let l = Life::start(Some(500.0)).advance(500.0, false);
        assert_eq!(l.advance(FADE_MS, true).phase, Phase::Gone);
    }

    #[test]
    fn a_dismissed_toast_does_not_come_back() {
        let closing = Life::start(Some(500.0)).close();
        assert_eq!(closing.phase, Phase::Closing);
        assert_eq!(closing.touch(), closing);
        assert_eq!(closing.advance(1e9, false), closing);
        let gone = Life::start(Some(10.0))
            .advance(10.0, false)
            .advance(FADE_MS, false);
        assert_eq!(gone.phase, Phase::Gone);
        assert_eq!(gone.close(), gone);
    }

    #[test]
    fn only_a_countdown_or_a_fade_needs_the_clock() {
        assert!(Life::start(Some(2000.0)).ticking());
        assert!(Life::start(Some(10.0)).advance(10.0, false).ticking());
        assert!(!Life::start(Some(2000.0)).close().ticking());
    }
}
