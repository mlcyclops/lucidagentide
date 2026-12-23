// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tells the engine that the message box is about to be used, so that omp is there when the prompt is sent
//! (`docs/parity/lean-start.md`).

use egui::{Event, Id, Ui};

use crate::areas::{AreaCtx, EngineCall};

/// The engine keeps omp for ten minutes after the last call; one a minute is enough while the box is in use.
const AGAIN_MS: f64 = 60_000.0;

/// What the message box last said.
#[derive(Debug, Default)]
pub(super) struct OmpNeeded {
    in_use: bool,
    told_at: Option<f64>,
}

/// The message box in this frame.
#[derive(Debug, Clone, Copy)]
struct Seen {
    focused: bool,
    /// Somebody types, or prompts wait.
    used: bool,
}

impl OmpNeeded {
    /// Called once a frame. `field` is the message box, `staged` the number of prompts that wait to be sent.
    pub(super) fn frame(
        &mut self,
        ui: &Ui,
        ctx: &AreaCtx<'_>,
        field: Id,
        staged: usize,
        now_ms: f64,
    ) {
        // The box keeps its focus while another window is in front.
        let focused = ui.memory(|m| m.has_focus(field)) && ui.input(|i| i.focused);
        let typed = focused
            && ui.input(|i| {
                let typing =
                    |e: &Event| matches!(e, Event::Text(_) | Event::Paste(_) | Event::Key { .. });
                i.events.iter().any(typing)
            });
        let now = Seen {
            focused,
            used: typed || staged > 0,
        };
        if self.due(now, now_ms) && ctx.engine().is_running() {
            // If omp cannot start, the prompt will say so.
            ctx.engine()
                .call(EngineCall::post("/api/needed", "{}"), Box::new(|_| {}));
        }
    }

    fn due(&mut self, now: Seen, now_ms: f64) -> bool {
        let entered = now.focused && !self.in_use;
        self.in_use = now.focused;
        let long_ago = self.told_at.is_none_or(|t| now_ms - t >= AGAIN_MS);
        let due = entered || now.used && long_ago;
        if due {
            self.told_at = Some(now_ms);
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_tells_when_the_box_is_entered_and_once_a_minute_while_it_is_used() {
        let mut box_ = OmpNeeded::default();
        let mut n = |focused, used, now_ms| box_.due(Seen { focused, used }, now_ms);
        assert!(!n(false, false, 0.0), "a box nobody uses");
        assert!(n(true, false, 10.0), "entered");
        assert!(!n(true, true, 20.0), "just told");
        assert!(!n(true, false, 90_000.0), "only focused");
        assert!(n(true, true, 90_000.0), "typed after a pause");
        assert!(!n(false, false, 90_010.0), "left");
        assert!(n(true, false, 90_020.0), "entered again");
        assert!(n(false, true, 200_000.0), "staged prompts wait");
        assert!(!n(false, true, 200_100.0), "just told");
    }
}
