// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! IDE panel editor spike (ADR-R003 candidate).
//!
//! Ports the editing core of `desktop/renderer/ide_panel.ts`, which uses Monaco: a
//! syntax-highlighted code view that opens read-only, toggles into edit mode, tracks a dirty
//! flag against the opened text and reports `Ln, Col`. Highlighting is `syntect` with the
//! `two-face` syntax set (the plain syntect defaults have no TypeScript grammar).
//!
//! Not ported here: Save through the gate, banners, Send to chat, pop-out, resize. Those are
//! chrome around the editor and do not decide the Monaco question.

mod editor;
mod highlight;
mod lang;
mod theme;

#[cfg(test)]
mod tests;

pub use editor::{CodeEditor, Status};
pub use highlight::Highlighter;
pub use lang::{guess_language, suggested_filename};
pub use theme::EditorTheme;
