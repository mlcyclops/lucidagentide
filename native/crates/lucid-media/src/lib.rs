// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-media`: media files, a port of engine modules under `desktop/` that do not touch omp, plus the pure
//! `harness/` files they import; `docs/parity/modules.md` lists which TS files it replaces (ADR-R001).

pub mod blender_cli;
pub mod comfy_stream;
pub mod creator_blender;
pub mod creator_dgx_avatar;
pub mod creator_dgx_cad;
pub mod creator_dgx_vision;
pub mod creator_drift;
pub mod creator_editor;
pub mod creator_hyperframes;
pub mod creator_image;
pub mod creator_jobs;
pub mod creator_library;
pub mod creator_mixer;
pub mod creator_monitor;
pub mod creator_openfilm;
pub mod creator_preamble;
pub mod creator_probe;
pub mod dgx_client;
pub mod figma_client;
pub mod imaging;
mod jsutil;
pub mod mix;
pub mod resample;
pub mod timeline;
pub mod tts_backend;
pub mod voice_flags;
pub mod whisper_binaries;
pub mod whisper_binary_stage;
pub mod whisper_capability;
pub mod whisper_install;
pub mod whisper_manager;
pub mod whisper_runtime;
pub mod whistle_assets;
pub mod whistle_stage;
