// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential harness: loads tests/fixtures/differential.json (written by diff/gen.ts from the TS originals)
//! and runs each module checker in tests/differential/<module>.rs.
#[path = "differential/creator_blender.rs"]
mod creator_blender;
#[path = "differential/creator_dgx.rs"]
mod creator_dgx;
#[path = "differential/creator_dgx_vision.rs"]
mod creator_dgx_vision;
#[path = "differential/creator_drift.rs"]
mod creator_drift;
#[path = "differential/creator_editor.rs"]
mod creator_editor;
#[path = "differential/creator_hyperframes.rs"]
mod creator_hyperframes;
#[path = "differential/creator_image.rs"]
mod creator_image;
#[path = "differential/creator_jobs.rs"]
mod creator_jobs;
#[path = "differential/creator_library.rs"]
mod creator_library;
#[path = "differential/creator_mixer.rs"]
mod creator_mixer;
#[path = "differential/creator_monitor.rs"]
mod creator_monitor;
#[path = "differential/creator_openfilm.rs"]
mod creator_openfilm;
#[path = "differential/creator_preamble.rs"]
mod creator_preamble;
#[path = "differential/creator_probe.rs"]
mod creator_probe;
#[path = "differential/figma_client.rs"]
mod figma_client;
#[path = "differential/mix.rs"]
mod mix;
#[path = "differential/resample.rs"]
mod resample;
#[path = "differential/timeline.rs"]
mod timeline;
#[path = "differential/tts_backend.rs"]
mod tts_backend;
#[path = "differential/voice_flags.rs"]
mod voice_flags;
#[path = "differential/whisper_binaries.rs"]
mod whisper_binaries;
#[path = "differential/whisper_capability.rs"]
mod whisper_capability;
#[path = "differential/whisper_install.rs"]
mod whisper_install;
#[path = "differential/whisper_manager.rs"]
mod whisper_manager;
#[path = "differential/whisper_runtime.rs"]
mod whisper_runtime;
#[path = "differential/whistle_assets.rs"]
mod whistle_assets;
fn load() -> serde_json::Value {
    let p = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/differential.json"
    );
    serde_json::from_str(
        &std::fs::read_to_string(p)
            .expect("fixture missing: run bun native/crates/lucid-media/diff/gen.ts"),
    )
    .expect("fixture json")
}
#[test]
fn differential_creator_jobs() {
    creator_jobs::run(&load());
}
#[test]
fn differential_creator_library() {
    creator_library::run(&load());
}
#[test]
fn differential_creator_preamble() {
    creator_preamble::run(&load());
}
#[test]
fn differential_figma_client() {
    figma_client::run(&load());
}
#[test]
fn differential_voice_flags() {
    voice_flags::run(&load());
}
#[test]
fn differential_whisper_binaries() {
    whisper_binaries::run(&load());
}
#[test]
fn differential_whisper_capability() {
    whisper_capability::run(&load());
}
#[test]
fn differential_whistle_assets() {
    whistle_assets::run(&load());
}
#[test]
fn differential_whisper_install() {
    whisper_install::run(&load());
}
#[test]
fn differential_whisper_runtime() {
    whisper_runtime::run(&load());
}
#[test]
fn differential_whisper_manager() {
    whisper_manager::run(&load());
}
#[test]
fn differential_resample() {
    resample::run(&load());
}
#[test]
fn differential_tts_backend() {
    tts_backend::run(&load());
}
#[test]
fn differential_timeline() {
    timeline::run(&load());
}
#[test]
fn differential_creator_editor() {
    creator_editor::run(&load());
}
#[test]
fn differential_creator_mixer() {
    creator_mixer::run(&load());
}
#[test]
fn differential_mix() {
    mix::run(&load());
}
#[test]
fn differential_creator_monitor() {
    creator_monitor::run(&load());
}
#[test]
fn differential_creator_blender() {
    creator_blender::run(&load());
}
#[test]
fn differential_creator_image() {
    creator_image::run(&load());
}
#[test]
fn differential_creator_hyperframes() {
    creator_hyperframes::run(&load());
}
#[test]
fn differential_creator_openfilm() {
    creator_openfilm::run(&load());
}
#[test]
fn differential_creator_drift() {
    creator_drift::run(&load());
}
#[test]
fn differential_creator_dgx() {
    creator_dgx::run(&load());
}
#[test]
fn differential_creator_dgx_vision() {
    creator_dgx_vision::run(&load());
}
#[test]
fn differential_creator_probe() {
    creator_probe::run(&load());
}
