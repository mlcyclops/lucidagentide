// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of desktop/update_schedule.ts (clock injected, as in TS).
#![allow(unused_variables)]

pub const CHECK_INTERVAL_MS: i64 = 4 * 3_600_000;
pub const SNOOZE_MS: i64 = 24 * 3_600_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckTrigger {
    Launch,
    Timer,
    Resume,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptChoice {
    Later,
    Install,
    Dismiss,
}

/// Semver-ish order: -1, 0 or 1. Mirrors the TS parsing quirks (see PORTING.md).
pub fn compare_versions(a: &str, b: &str) -> i32 {
    unimplemented!()
}

pub struct UpdateSchedule {
    // Impl owns the fields (boxed clock + state).
}

impl UpdateSchedule {
    pub fn new(now: impl Fn() -> i64 + 'static) -> Self {
        unimplemented!()
    }
    pub fn should_check(&self, trigger: CheckTrigger) -> bool {
        unimplemented!()
    }
    pub fn note_checked(&mut self) {
        unimplemented!()
    }
    pub fn next_check_in_ms(&self) -> i64 {
        unimplemented!()
    }
    pub fn offer_pending(&mut self, version: &str) -> bool {
        unimplemented!()
    }
    pub fn pending(&self) -> Option<&str> {
        unimplemented!()
    }
    pub fn can_prompt(&self, manual: bool) -> bool {
        unimplemented!()
    }
    pub fn prompt_opened(&mut self) {
        unimplemented!()
    }
    pub fn prompt_closed(&mut self, choice: PromptChoice) {
        unimplemented!()
    }
    pub fn download_started(&mut self) {
        unimplemented!()
    }
    pub fn download_ended(&mut self) {
        unimplemented!()
    }
}
