// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rust port of the LUCID desktop engine's pure helper modules (`desktop/*.ts`), one module per TS file.

pub mod addon_seam;
pub mod atomic_file;
pub mod build_capabilities;
pub mod build_flavor;
pub mod child;
pub mod common_lock;
pub mod crash_dumps;
pub mod exe_path;
pub mod git_url;
pub mod health_watch;
pub mod image_data_url;
mod jsnode;
pub mod json;
pub mod leftover_reaper;
mod limited;
pub mod mcp_catalog;
pub mod model_families;
pub mod native_dialog;
pub mod net_status;
pub mod node_path;
pub mod number;
pub mod omp_helper;
pub mod open_files;
pub mod origin_guard;
pub mod owned_child;
pub mod parent_watch;
pub mod path_guard;
pub mod port_guard;
pub mod process_view;
pub mod processes;
pub mod repo_root;
pub mod run_ledger;
pub mod scanner_sidecar;
pub mod short_folder;
pub mod step_text;
pub mod synced_path;
pub mod system_profile;
pub mod ui_pref_keys;
pub mod untrusted;
pub mod unzip;
pub mod url_policy;
pub mod util_conn;
pub mod version;
#[cfg(windows)]
pub mod windows_processes;
