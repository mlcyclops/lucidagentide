// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! P-STOP-GUARD.1 (ADR-0518): a click on the composer button stops a turn only when the user aimed it at
//! Stop. The button changes face from Send to Stop the instant a turn starts; a press that began on Send
//! (a double click, or a click landing as a held prompt released) must never cancel the new turn. Pure:
//! time arrives as arguments. Port of `desktop/renderer/stop_guard.ts`.

/// How long Stop must have been on screen before a press on it counts as a Stop, in ms.
pub const STOP_ARM_MS: f64 = 600.0;

/// One click on the composer button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StopClick {
    /// A turn is running now (the button shows Stop).
    pub streaming: bool,
    /// When the button last changed from Send to Stop, epoch ms (0 = never).
    pub stop_shown_at: f64,
    /// When the pointer went down on the button, epoch ms; `None` for a keyboard press.
    pub pressed_at: Option<f64>,
    /// The click time, epoch ms.
    pub now: f64,
}

/// What a click on the composer button means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum StopIntent {
    /// Stop the running turn.
    Stop,
    /// Send (mid-turn: the hold-or-push choice; nothing with an empty composer).
    Send,
}

/// A Stop needs the Stop face to have been showing for [`STOP_ARM_MS`] when the press began, so a press
/// that began on Send never stops anything. A non-finite clock never authorizes a Stop.
#[must_use]
pub fn stop_click_intent(c: StopClick) -> StopIntent {
    if !c.streaming {
        return StopIntent::Send;
    }
    let pressed = c.pressed_at.unwrap_or(c.now);
    if !pressed.is_finite() || !c.stop_shown_at.is_finite() {
        return StopIntent::Send;
    }
    if pressed - c.stop_shown_at >= STOP_ARM_MS {
        StopIntent::Stop
    } else {
        StopIntent::Send
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: f64 = 1_000_000.0;

    fn click(shown: f64, pressed: Option<f64>, now: f64) -> StopIntent {
        stop_click_intent(StopClick {
            streaming: true,
            stop_shown_at: shown,
            pressed_at: pressed,
            now,
        })
    }

    #[test]
    fn second_click_of_double_click_does_not_stop() {
        assert_eq!(
            click(SHOWN, Some(SHOWN + 180.0), SHOWN + 260.0),
            StopIntent::Send
        );
    }

    #[test]
    fn press_that_began_on_send_is_not_stop() {
        assert_eq!(
            click(SHOWN, Some(SHOWN - 40.0), SHOWN + 5_000.0),
            StopIntent::Send
        );
    }

    #[test]
    fn deliberate_stop_after_arm_time_stops() {
        assert_eq!(
            click(SHOWN, Some(SHOWN + STOP_ARM_MS), SHOWN + STOP_ARM_MS + 90.0),
            StopIntent::Stop
        );
        assert_eq!(
            click(
                SHOWN,
                Some(SHOWN + STOP_ARM_MS - 1.0),
                SHOWN + STOP_ARM_MS + 90.0
            ),
            StopIntent::Send
        );
    }

    #[test]
    fn keyboard_press_judged_at_click() {
        assert_eq!(click(SHOWN, None, SHOWN + 100.0), StopIntent::Send);
        assert_eq!(click(SHOWN, None, SHOWN + 2_000.0), StopIntent::Stop);
    }

    #[test]
    fn no_turn_running_is_send() {
        let c = StopClick {
            streaming: false,
            stop_shown_at: SHOWN,
            pressed_at: Some(SHOWN + 5_000.0),
            now: SHOWN + 5_100.0,
        };
        assert_eq!(stop_click_intent(c), StopIntent::Send);
    }

    #[test]
    fn unreadable_clock_never_stops() {
        assert_eq!(click(f64::NAN, Some(SHOWN), SHOWN), StopIntent::Send);
    }
}
