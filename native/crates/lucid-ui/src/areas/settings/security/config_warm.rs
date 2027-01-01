// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/config_warm.ts`: the model picker's cold-start warm poll. The retry
//! budget is per warm cycle: a deliberate load re-arms it, only the re-poll continuation spends it.

/// Empty-config polls per warm cycle before giving up.
pub const CONFIG_WARM_MAX_TRIES: u32 = 6;
/// Delay between re-polls within a cycle (ms).
pub const CONFIG_WARM_POLL_MS: u32 = 1500;

/// What one config load does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WarmAction {
    /// Live models present: adopt them, budget back to 0.
    Adopt,
    /// Still warming: poll again.
    Repoll,
    /// Budget spent: stop the spinner.
    GiveUp,
    /// No provider connected: settle on the empty state now (issue #789).
    Empty,
}

impl WarmAction {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Adopt => "adopt",
            Self::Repoll => "repoll",
            Self::GiveUp => "giveup",
            Self::Empty => "empty",
        }
    }
}

/// Whether a load is deliberate (re-arms the budget) or a re-poll continuation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WarmLoad {
    /// Boot, OAuth connect, key change, picker opened while warming, manual refresh.
    NewCycle,
    /// The internal re-poll.
    Continue,
}

/// What the config reply showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WarmSeen {
    /// The `model` option has choices.
    LiveModels,
    /// Still empty; a provider is connected (or unknown).
    Warming,
    /// Empty and no provider is connected.
    NoProvider,
}

/// Decides one pass: the action and the tries to carry forward.
pub fn warm_step(tries: u32, seen: WarmSeen, load: WarmLoad, max_tries: u32) -> (WarmAction, u32) {
    let spent = if load == WarmLoad::NewCycle { 0 } else { tries };
    match seen {
        WarmSeen::LiveModels => (WarmAction::Adopt, 0),
        WarmSeen::NoProvider => (WarmAction::Empty, 0),
        WarmSeen::Warming if spent < max_tries => (WarmAction::Repoll, spent + 1),
        WarmSeen::Warming => (WarmAction::GiveUp, spent),
    }
}
