// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the text and enablement cases of `desktop/renderer/creator_images.test.ts`.

use lucid_ui::creator_images::{
    Builder, builder_enabled, fmt_bytes, kind_label, model_option_label, selection_label,
    sidecar_label, size_label, status_line,
};

#[test]
fn sizes_read_naturally() {
    let kb = 1024;
    let mb = 1024 * 1024;
    assert_eq!(fmt_bytes(0), "0 KB");
    assert_eq!(fmt_bytes(1), "1 KB");
    assert_eq!(fmt_bytes(2048), "2 KB");
    assert_eq!(fmt_bytes(899 * kb), "899 KB");
    assert_eq!(fmt_bytes(900 * kb), "0.9 MB");
    assert_eq!(fmt_bytes(3 * mb / 2), "1.5 MB");
    assert_eq!(fmt_bytes(5 * mb), "5 MB");
    assert_eq!(fmt_bytes(48 * mb), "48 MB");
}

#[test]
fn kinds() {
    assert_eq!(
        ["image", "sheet", "gif", "meme", "markup", "other"].map(kind_label),
        [
            "generated",
            "sprite sheet",
            "gif",
            "meme",
            "markup",
            "other"
        ]
    );
}

#[test]
fn size_prefers_pixels() {
    assert_eq!(size_label(1024, 768, 9), "1024x768");
    assert_eq!(size_label(0, 768, 2048), "2 KB");
}

#[test]
fn sidecars() {
    assert_eq!(sidecar_label(0), None);
    assert_eq!(sidecar_label(1).as_deref(), Some("1 sidecar"));
    assert_eq!(sidecar_label(2).as_deref(), Some("2 sidecars"));
}

#[test]
fn model_options() {
    assert_eq!(model_option_label("sdxl", "checkpoint"), "sdxl");
    assert_eq!(model_option_label("wan", "diffusion"), "wan (diffusion)");
}

#[test]
fn status_lines() {
    assert_eq!(
        status_line("http://x", 2, "Could not reach"),
        "Could not reach"
    );
    assert_eq!(status_line("http://x", 0, ""), "Connected to http://x.");
    assert_eq!(
        status_line("http://x", 1, ""),
        "Connected to http://x - 1 model discovered."
    );
    assert_eq!(
        status_line("http://x", 2, ""),
        "Connected to http://x - 2 models discovered."
    );
    assert_eq!(
        status_line("", 0, ""),
        "No image provider is connected. The sprite sheet, GIF, and meme builders below still work."
    );
}

#[test]
fn builders_need_a_selection() {
    let enabled = |n| {
        [Builder::Sheet, Builder::Gif, Builder::Meme, Builder::Clear].map(|b| builder_enabled(b, n))
    };
    assert_eq!(enabled(0), [false, false, false, false]);
    assert_eq!(enabled(1), [false, false, true, true]);
    assert_eq!(enabled(2), [true, true, true, true]);
}

#[test]
fn selection_line() {
    assert_eq!(selection_label(0), "select artifacts below");
    assert_eq!(selection_label(2), "2 selected");
}
