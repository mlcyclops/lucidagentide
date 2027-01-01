// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The main chat, on its way from `desktop/acp_backend.ts` into this program. The owner table still gives it to the
//! TypeScript engine, which then has the only agent of it.
//!
//! [`launch`] makes a start of the agent, [`host`] is what a turn needs of the app around it, `config` keeps what omp
//! offers and what is chosen of it, `approve` says what the agent may do, [`routes`] and [`stream`] are the way to the window, `idle` ends omp when nobody needs it,
//! `recovery` is about the session. The turn itself is
//! `lucid_session::turn_life`.

mod approve;
mod beside;
mod config;
mod grants;
pub mod host;
mod idle;
pub mod lanes;
pub mod launch;
mod link;
mod ownership;
mod recovery;
pub mod routes;
mod secrets;
pub mod stream;

pub(crate) use beside::session_file;
