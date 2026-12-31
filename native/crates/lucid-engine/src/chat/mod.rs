// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The main chat, on its way from `desktop/acp_backend.ts` into this program. No route leads here yet: the owner table
//! still gives the chat to the TypeScript engine, which has the only agent of it.
//!
//! [`launch`] makes a start of the agent, [`host`] is what a turn needs of the app around it. The turn itself is
//! `lucid_session::turn_life`.

pub mod host;
pub mod launch;
