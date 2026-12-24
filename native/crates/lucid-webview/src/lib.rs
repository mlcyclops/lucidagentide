// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-webview`: the policy half of LUCID's embedded web views.
//!
//! Replaces the renderer iframes and the agent browser window (ADR-R001). This crate holds the
//! pure, toolkit-free rules a `wry` host applies: which navigations a view may make
//! ([`nav`]), what an iframe `sandbox` attribute means for a native view ([`sandbox`]),
//! the `__lucid` message envelope ([`message`]) and where a view sits over an egui panel
//! ([`geom`]).
//!
//! A panel talks to its pages through [`views`], which starts nothing by itself. [`host`] is the
//! `wry` side of that queue; on Linux it is built only with `--cfg lucid_webkitgtk`, because the CI
//! image has no `WebKitGTK` (ADR-R002, item 6). A Linux package has that build as a library of its own
//! (`library.rs`) and loads it with the first page.

pub mod geom;
pub mod host;
#[cfg(target_os = "linux")]
mod library;
pub mod message;
pub mod nav;
pub mod policy;
pub mod sandbox;
pub mod start;
pub mod views;
pub mod window;
#[cfg(any(test, target_os = "linux"))]
mod wire;
