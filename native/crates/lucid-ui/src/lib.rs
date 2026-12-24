// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-ui`: one module tree per feature area of the UI.
//!
//! Replaces the rest of `desktop/renderer/` (ADR-R001). [`shell`] is the window chrome;
//! [`areas`] holds one module per feature area and the contract they code against.

pub mod areas;
pub mod creator_images;
pub mod creator_video;
pub mod dictation;
pub mod engine;
pub mod guides;
pub mod kg;
pub mod kg_picker;
pub mod meetings;
pub mod old_window;
pub mod preview_chip;
pub mod preview_curtain;
pub mod preview_tabs;
pub mod preview_zoom;
pub mod repo_chip;
pub mod session_switch;
pub mod shell;
