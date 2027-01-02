// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The app version (port of desktop/version.ts, whose only export is `APP_VERSION`). A release changes both.

/// The version the app, `--version`, the bundle and the installers show: the release version, read from
/// `desktop/version.ts` when the crate is built (`build.rs`).
pub const APP_VERSION: &str = env!("LUCID_APP_VERSION");
