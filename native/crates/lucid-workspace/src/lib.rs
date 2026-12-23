// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Rust ports of desktop TS modules. See PORTING.md.

/// File import graph of a workspace (port of `desktop/code_graph.ts`).
pub mod code_graph;
/// `DESIGN.md` detection and prompt block (port of `desktop/design_doc.ts`).
pub mod design_doc;
/// Git broker port.
pub mod git_broker;
/// JavaScript semantics helpers shared by the ports.
pub(crate) mod js;
/// Which repo a session works on and where its commits go (port of `desktop/repo_identity.ts`).
pub mod repo_identity;
/// Symbol-level code graph (pure part of `desktop/symbol_graph.ts`).
pub mod symbol_graph;
/// Update progress port.
pub mod update_progress;
/// Update schedule port.
pub mod update_schedule;
/// Workspace setup port.
pub mod workspace_setup;
