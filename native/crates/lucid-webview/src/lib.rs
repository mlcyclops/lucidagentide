// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-webview`: the policy half of LUCID's embedded web views.
//!
//! Replaces the renderer iframes and the agent browser window (ADR-R001). This crate holds the
//! pure, toolkit-free rules a `wry` host applies: which navigations a view may make
//! ([`nav`]), what an iframe `sandbox` attribute means for a native view ([`sandbox`]),
//! the `__lucid` message envelope ([`message`]) and where a view sits over an egui panel
//! ([`geom`]). The `wry` host itself lives in `examples/host`, a standalone Cargo project,
//! because the CI image has no `WebKitGTK` (see the spike ADR in the PR).

pub mod geom;
pub mod message;
pub mod nav;
pub mod sandbox;
