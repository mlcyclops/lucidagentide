// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Keeps omp while prompts wait to be sent (`docs/parity/lean-start.md`). The window starts it (`shell/omp_needed.rs`).

use crate::areas::{AreaCtx, EngineCall};

/// Well inside the engine's ten minutes.
const AGAIN_MS: f64 = 60_000.0;

/// When the engine was last told.
#[derive(Debug, Default)]
pub(super) struct KeepOmp {
    told_at: Option<f64>,
}

impl KeepOmp {
    /// Called once a frame with the number of prompts that wait.
    pub(super) fn frame(&mut self, ctx: &AreaCtx<'_>, staged: usize, now_ms: f64) {
        if self.due(staged, now_ms) && ctx.engine().is_running() {
            ctx.engine().call(
                EngineCall::post("/api/needed", r#"{"keep":true}"#),
                Box::new(|_| {}),
            );
        }
    }

    fn due(&mut self, staged: usize, now_ms: f64) -> bool {
        let due = staged > 0 && self.told_at.is_none_or(|t| now_ms - t >= AGAIN_MS);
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
    fn it_tells_once_a_minute_while_prompts_wait() {
        let mut k = KeepOmp::default();
        assert!(!k.due(0, 0.0));
        assert!(k.due(1, 10.0));
        assert!(!k.due(2, 59_000.0));
        assert!(k.due(2, 60_010.0));
        assert!(!k.due(0, 200_000.0));
    }
}
