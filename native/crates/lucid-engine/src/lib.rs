// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The front door: the program on the port the app knows, in front of the TypeScript engine
//! (`desktop/dev.ts`) on a socket file. It passes every request on except those of a group the owner table gives to
//! it.
//!
//! [`owners`] says which engine answers a request, [`proxy`] passes requests on, and [`engine`] starts the
//! TypeScript engine and starts it again when it ends. [`link`] is the way to it. [`old_engine`] keeps two engines off one data folder, and
//! [`parent`] ends this program with the one that started it. [`usage`] is the group `usage`, [`voice`] the Whisper part of the group
//! `voice`, and [`compare`] runs a group beside its owner before it changes hands.
//!
//! What it keeps to:
//! - A request goes to the engine at most once, on a connection of its own. Nothing is retried.
//! - Method, path, query, headers and both bodies stay as sent. Only the headers that describe one
//!   connection (`Connection` and its kind) are left out.
//! - It sets no limit on how long the engine may be silent. The limits it does set are in [`proxy::Limits`].
//! - A request goes only to the engine this program started and that still runs, unless it was told to attach to
//!   another one.
//! - `/internal/` is between the two engines and not answered on the port the app knows.
//! - Its log names the method and the path. Never a query, a header or a body, and nothing the engine is told at
//!   its start.

pub mod compare;
pub mod engine;
mod health;
pub mod link;
pub mod log;
pub mod old_engine;
pub mod owners;
pub mod parent;
pub mod proxy;
pub mod usage;
pub mod voice;

use log::log;
