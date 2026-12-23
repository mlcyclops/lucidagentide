// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Rust port against output captured from the TypeScript in `fixtures/differential.json`
//! (regenerate with `bun native/crates/lucid-design/diff/gen.ts`).
#![expect(
    clippy::unwrap_used,
    reason = "a fixture of the wrong shape fails the test"
)]

#[path = "diff/agent_view.rs"]
mod agent_view;
#[path = "diff/anim.rs"]
mod anim;
#[path = "diff/blend.rs"]
mod blend;
#[path = "diff/color.rs"]
mod color;
#[path = "diff/doc.rs"]
mod doc;
#[path = "diff/sniff.rs"]
mod sniff;
#[path = "diff/svg_check.rs"]
mod svg_check;

use serde_json::Value;

fn fixture(module: &str) -> Value {
    let all: Value = serde_json::from_str(include_str!("fixtures/differential.json")).unwrap();
    all[module].clone()
}

#[test]
fn blend_matches_typescript() {
    blend::run(&fixture("blend"));
}

#[test]
fn color_matches_typescript() {
    color::run(&fixture("color"));
}

#[test]
fn doc_matches_typescript() {
    doc::run(&fixture("doc"));
}

#[test]
fn sniff_matches_typescript() {
    sniff::run(&fixture("sniff"));
}

#[test]
fn svg_check_matches_typescript() {
    svg_check::run(&fixture("svg_check"));
}

#[test]
fn anim_matches_typescript() {
    anim::run(&fixture("anim"));
}

#[test]
fn agent_view_matches_typescript() {
    agent_view::run(&fixture("agent_view"));
}
