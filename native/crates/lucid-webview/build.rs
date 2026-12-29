// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Sets `web_host` where this build can show web content: Windows, macOS, and Linux when it is built
//! with `RUSTFLAGS="--cfg lucid_webkitgtk"`, which needs the `WebKitGTK` 4.1 development files
//! (ADR-R002, item 6: the CI image has none).

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(web_host)");
    println!("cargo::rustc-check-cfg=cfg(lucid_webkitgtk)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let webkitgtk = os == "linux" && std::env::var_os("CARGO_CFG_LUCID_WEBKITGTK").is_some();
    if webkitgtk || os == "windows" || os == "macos" {
        println!("cargo::rustc-cfg=web_host");
    }
}
