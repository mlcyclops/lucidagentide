// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What moves the status bar's context ring while a turn runs. The window it measures against is
//! `providers::model_info::model_ctx`.

use super::chat::events::ChatEvent;
use super::{AreaCtx, ShellEvent};

/// The context sample of a turn stream's `usage` event, raised by the chat for the status bar.
/// Kept as bits, since a shell event is `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LiveUsage {
    used: u64,
    size: u64,
}

impl LiveUsage {
    pub(crate) fn new(used: f64, size: f64) -> Self {
        Self {
            used: used.to_bits(),
            size: size.to_bits(),
        }
    }

    /// Tokens in the context.
    pub(crate) fn used(self) -> f64 {
        f64::from_bits(self.used)
    }

    /// The window the provider reports, when it reports one.
    pub(crate) fn size(self) -> Option<f64> {
        Some(f64::from_bits(self.size)).filter(|s| *s > 0.0)
    }
}

/// The gate withheld something in the running turn: the counts of the Security panel are read now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GateBlocked;

/// Hands a turn's `usage` sample to the status bar.
pub(crate) fn share_usage(event: &ChatEvent, ctx: &AreaCtx<'_>) {
    if let ChatEvent::Block { quarantined, .. } = event
        && *quarantined != Some(false)
    {
        ctx.raise(ShellEvent::of(GateBlocked));
    }
    if let ChatEvent::Usage { used, size, .. } = event {
        ctx.raise(ShellEvent::of(LiveUsage::new(*used, *size)));
    }
}
