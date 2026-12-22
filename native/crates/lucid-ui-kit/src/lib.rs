// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-ui-kit`: theme tokens from `styles.css`, shared widgets, markdown and math, and the box audit.
//!
//! Replaces `desktop/renderer/ui.ts`, `theme.ts`, `markdown.ts`, `dock.ts` and the shared CSS (ADR-R001).

#[cfg(feature = "kittest")]
pub mod audit;
pub mod markdown;
pub mod theme;
pub mod widgets;
