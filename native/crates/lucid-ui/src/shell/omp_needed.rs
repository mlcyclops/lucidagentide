// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Tells the engine that somebody is in front of the window, so that omp is there when a prompt is sent
//! (`docs/parity/lean-start.md`).

use egui::Ui;

use crate::areas::{Engine, EngineCall};

/// The engine keeps omp for ten minutes after the last call, so one a minute is enough while somebody is there.
const AGAIN_MS: f64 = 60_000.0;

/// What the window last said.
#[derive(Debug, Default)]
pub(super) struct OmpNeeded {
    /// The first frame of the shell is on the screen.
    drawn: bool,
    in_front: bool,
    told_at: Option<f64>,
}

impl OmpNeeded {
    /// Called at the end of every frame of the shell.
    pub(super) fn frame(&mut self, ui: &Ui, engine: &dyn Engine) {
        if !engine.is_running() {
            return;
        }
        let (in_front, events, now_ms) = ui.input(|i| {
            let in_front = i.focused && i.viewport().minimized != Some(true);
            (in_front, i.events.len(), i.time * 1000.0)
        });
        // The answer is not needed: if omp cannot start, the prompt says so.
        if self.due(in_front, events, now_ms) {
            engine.call(EngineCall::post("/api/needed", "{}"), Box::new(|_| {}));
        }
    }

    fn due(&mut self, in_front: bool, events: usize, now_ms: f64) -> bool {
        let came = in_front && !self.in_front;
        let drawn = std::mem::replace(&mut self.drawn, true);
        if !drawn {
            return false; // the window comes first
        }
        self.in_front = in_front;
        let long_ago = self.told_at.is_none_or(|t| now_ms - t >= AGAIN_MS);
        let due = in_front && (came || events > 0) && long_ago;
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
    fn it_tells_when_the_window_comes_to_the_front_and_once_a_minute_while_it_is_used() {
        let mut n = OmpNeeded::default();
        assert!(!n.due(true, 1, 0.0), "the window is drawn first");
        assert!(n.due(true, 0, 16.0), "it is in front");
        assert!(!n.due(true, 5, 50_000.0), "told a moment ago");
        assert!(!n.due(true, 0, 900_000.0), "in front, and nobody there");
        assert!(n.due(true, 1, 900_016.0), "somebody is back");
        assert!(!n.due(false, 0, 1_000_000.0), "another window is in front");
        assert!(!n.due(false, 3, 1_000_010.0), "the pointer passes over it");
        assert!(n.due(true, 0, 1_000_020.0), "it comes back");
    }

    #[test]
    fn switching_windows_quickly_tells_once() {
        let mut n = OmpNeeded::default();
        let told = (0..100).filter(|i| n.due(i % 2 == 0, 1, f64::from(*i) * 200.0));
        assert_eq!(told.count(), 1);
    }

    #[test]
    fn a_window_that_starts_behind_others_tells_when_it_comes_forward() {
        let mut n = OmpNeeded::default();
        assert!(!(0..50).any(|i| n.due(false, 2, f64::from(i) * 16.0)));
        assert!(n.due(true, 0, 1_000.0));
    }
}
