// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-session`: sessions, a port of engine modules under `desktop/` that do not touch omp; `docs/parity/modules.md` lists which top-level `desktop/*.ts` files it replaces (ADR-R001).

pub mod agent_turn;
pub mod ailoc_log;
pub mod ailoc_read;
pub mod chat_bg;
pub mod chat_gate;
pub mod chat_stream;
pub mod interject_store;
pub mod preamble;
pub mod session_owner;
pub mod session_steps;
pub mod subagent_activity;
pub mod tool_code;
pub mod tool_failure;
pub mod tool_input;
pub mod turn_life;
pub mod turn_pending;
pub mod turn_recovery;
pub mod util;
