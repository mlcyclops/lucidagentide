// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the status bar's context ring measures against: the live usage of the running session and
//! the window of the selected model (`MODEL_CTX` in app.ts).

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

/// Hands a turn's `usage` sample to the status bar.
pub(crate) fn share_usage(event: &ChatEvent, ctx: &AreaCtx<'_>) {
    if let ChatEvent::Usage { used, size, .. } = event {
        ctx.raise(ShellEvent::of(LiveUsage::new(*used, *size)));
    }
}

/// The window of a short model id. Keep in step with `MODEL_CTX` (app.ts).
fn listed(id: &str) -> Option<f64> {
    Some(match id {
        "claude-haiku-4-5"
        | "gpt-o3"
        | "gpt-o3-mini"
        | "gpt-o4-mini"
        | "google-claude-45-opus"
        | "google-claude-45-sonnet"
        | "google-claude-45-haiku"
        | "google-claude-sonnet-5"
        | "google-claude-fable-5"
        | "google-claude-48-opus"
        | "google-claude-47-opus"
        | "google-claude-46-opus"
        | "google-claude-46-sonnet"
        | "aws-bedrock-claude-45-sonnet-gov"
        | "claude-opus-4"
        | "claude-sonnet-4" => 200_000.0,
        "gpt-5.6-luna" | "gpt-5.6-sol" | "gpt-5.6-terra" | "gpt-5.2" | "gpt-5.5" | "gpt-5.4"
        | "gpt-5.1" | "gpt-5" | "gpt-5-mini" | "rag" => 256_000.0,
        "openai/gpt-6.3-astra" => 272_000.0,
        "grok-4.7" | "grok-4.6" => 500_000.0,
        "openai-codex/gpt-6.3-astra" => 922_000.0,
        "claude-fable-5-2"
        | "claude-mythos-5-2"
        | "claude-fable-5-1"
        | "claude-mythos-5-1"
        | "claude-fable-5"
        | "claude-mythos-5"
        | "claude-opus-5-5"
        | "claude-opus-5"
        | "claude-opus-4-8"
        | "claude-opus-4-7"
        | "claude-opus-4-6"
        | "claude-sonnet-4-6"
        | "claude-sonnet-4-5"
        | "claude-sonnet-5-5"
        | "claude-haiku-5-5"
        | "gpt-6-astra"
        | "gpt-6-sol"
        | "gpt-6-luna"
        | "gpt-4.1"
        | "google-gemini-3.1-pro-com"
        | "google-gemini-3.5-flash-gov"
        | "google-gemini-2.5-pro"
        | "google-gemini-2.5-flash"
        | "gemini-4-argon"
        | "gemini-3.8-flash" => 1_000_000.0,
        "gemini-4-neon" | "gemini-4-hydrogen" | "gemini-4-carbon" | "amazon/ergo-1.0" => {
            1_048_576.0
        }
        _ => return None,
    })
}

/// `modelCtx`: the window of `model`, which may carry a provider prefix. The provider's own report
/// is wrong for some gateways, so a listed window wins over it.
pub(crate) fn window_of(model: &str) -> Option<f64> {
    let short = model.strip_prefix("anthropic/").unwrap_or(model);
    let short = short
        .split_once('/')
        .filter(|(head, _)| {
            head.strip_prefix("asksage-")
                .is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_lowercase()))
        })
        .map_or(short, |(_, rest)| rest);
    listed(short).or_else(|| listed(model.split_once('/').map_or(model, |(_, rest)| rest)))
}

#[cfg(test)]
mod tests {
    use super::window_of;

    #[test]
    fn the_route_and_the_prefix_pick_the_window() {
        assert_eq!(window_of("openai-codex/gpt-6.3-astra"), Some(922_000.0));
        assert_eq!(window_of("openai/gpt-6.3-astra"), Some(272_000.0));
        assert_eq!(window_of("anthropic/claude-haiku-4-5"), Some(200_000.0));
        assert_eq!(
            window_of("asksage-gov/google-claude-45-opus"),
            Some(200_000.0)
        );
        assert_eq!(window_of("xai-oauth/grok-4.7"), Some(500_000.0));
        assert_eq!(window_of("amazon/ergo-1.0"), Some(1_048_576.0));
        assert_eq!(window_of("local/unknown"), None);
    }
}
