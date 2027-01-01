// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Shared widgets and the pure logic behind them, ported from `desktop/renderer`.
//!
//! Pure modules (no egui state): [`popover_place`], [`tip_text`], [`toast_stack`], [`ctxmenu`],
//! [`icons`], [`format`](mod@format), [`scroll_jump`], [`palette_rank`], [`linediff`]. The egui widgets on top
//! of them: [`button`], [`icon_button`], [`one_line_label`], [`tooltip`], [`text_field`],
//! [`text_field_hint`], [`secret_field`], [`secret_field_hint`], [`Popover`], [`ToastStack`] and [`CommandPalette`].

pub mod ctxmenu;
pub mod format;
pub mod icons;
mod icons_table;
pub mod linediff;
pub mod palette_rank;
pub mod popover_place;
pub mod scroll_jump;
pub mod tip_text;
pub mod toast_stack;

mod controls;
mod palette;
mod popover;
pub(crate) mod text_field;
mod toast;

pub use controls::{button, icon_button, one_line_label, tooltip};
pub use palette::CommandPalette;
pub use popover::{Popover, raise_panel};
pub use text_field::{
    clipboard_menu, field_id, field_inset, menu_at, secret_clipboard_menu, secret_field,
    secret_field_hint, text_field, text_field_hint,
};
pub use toast::{ToastAction, ToastOpts, ToastStack, ToastTone, hold as hold_toasts, keep_clear};

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod kittest_tests;
