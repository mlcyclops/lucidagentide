// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rust ports of desktop TS modules. See PORTING.md.

/// Changing the folder a right-rail Agent lives in (port of `desktop/agent_folder.ts`).
pub mod agent_folder;
/// Which host a clone token goes to (the rules of `desktop/workspace.ts`, ADR-0846).
pub mod clone_token;
/// File import graph of a workspace (port of `desktop/code_graph.ts`).
pub mod code_graph;
/// `DESIGN.md` detection and prompt block (port of `desktop/design_doc.ts`).
pub mod design_doc;
/// The Fleet window's boards (port of `desktop/fleet_boards.ts`).
pub mod fleet_boards;
/// Sustained-pressure lane admission (port of `desktop/fleet_resources.ts`).
pub mod fleet_resources;
/// Bounded file reads.
pub mod fsread;
/// Git broker port.
pub mod git_broker;
/// Sweeping git commands in a shared checkout (port of `desktop/git_sweep.ts`).
pub mod git_sweep;
/// LUCID's own git on a repository an agent can write (port of `desktop/host_git.ts`).
pub mod host_git;
/// JavaScript semantics helpers shared by the ports.
pub(crate) mod js;
pub use js::decode_uri_component;
/// The runtime copy held lanes run from (port of `desktop/lane_runtime.ts`).
pub mod lane_runtime;
/// Which platform's path rules apply.
pub mod path_rules;
/// The cross-repo activity annex (port of `harness/brief/repo_activity.ts`).
pub mod repo_activity;
/// The multi-repo collector of the report (port of `desktop/repo_collect.ts`).
pub mod repo_collect;
/// A repo's identity read from its files (port of `desktop/repo_fs.ts`).
pub mod repo_fs;
/// Which repo a session works on and where its commits go (port of `desktop/repo_identity.ts`).
pub mod repo_identity;
pub mod repo_tracker;
/// The report's own copy of a repository's remote (port of `desktop/report_copy.ts`).
pub mod report_copy;
/// Symbol-level code graph (pure part of `desktop/symbol_graph.ts`).
pub mod symbol_graph;
/// Update progress port.
pub mod update_progress;
/// Update schedule port.
pub mod update_schedule;
/// Workspace setup port.
pub mod workspace_setup;
/// The files that tie a git worktree to its repository.
mod worktree_links;
/// File-scoped write waits (port of `desktop/write_claims.ts`).
pub mod write_claims;
