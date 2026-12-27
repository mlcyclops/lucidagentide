// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Safe snapshot test settings on Windows, for CI and for a developer's machine. Shared by every crate that draws
//! `egui_kittest` snapshots (`lucid-ui-kit`, `lucid-ui`, `lucid-app`). Cargo passes a build script's `rustc-env` on to
//! the tests it runs.
//!
//! - `WGPU_BACKEND`: no OpenGL. AMD's OpenGL driver corrupts the heap (0xc0000374) when several tests open it at once.
//! - `RUST_TEST_THREADS`: one. WARP, the software renderer, crashes (0xc0000005) when several devices draw at once:
//!   <https://github.com/emilk/egui/issues/8772>. Remove once `egui_kittest` locks WARP itself (egui#8786).
//!
//! A value already set in the environment wins.

fn main() {
    let windows = std::env::var_os("CARGO_CFG_WINDOWS").is_some();
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    // The app may load another OpenGL first (lucid-app/src/software_gl.rs).
    if is("CARGO_PKG_NAME", "lucid-app") && is("CARGO_CFG_TARGET_ENV", "msvc") {
        println!("cargo::rustc-link-arg-bins=/DELAYLOAD:opengl32.dll");
        println!("cargo::rustc-link-arg-bins=delayimp.lib");
    }
    for (name, value) in [("WGPU_BACKEND", "dx12,vulkan"), ("RUST_TEST_THREADS", "1")] {
        println!("cargo::rerun-if-env-changed={name}");
        if windows && std::env::var_os(name).is_none() {
            println!("cargo::rustc-env={name}={value}");
        }
    }
}
