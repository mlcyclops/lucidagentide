// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-ui-kit`: theme tokens from `styles.css`, shared widgets, markdown and math, and the box audit.
//!
//! Replaces `desktop/renderer/ui.ts`, `theme.ts`, `markdown.ts` and the shared CSS (ADR-R001).
//! `dock.ts` is listed for this crate in ADR-R001 and is not ported yet.

#[cfg(feature = "kittest")]
pub mod audit;
pub mod clip;
pub mod fonts;
pub mod look;
pub mod markdown;
pub mod paint;
pub mod parts;
pub mod theme;
pub mod type_scale;
pub mod widgets;
