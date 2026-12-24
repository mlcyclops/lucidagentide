// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Lucid Mind Share v0 (internal, owner only): keeps the LUCID personal knowledge graph in sync between the
//! owner's machines through a write-once folder (`OneDrive`), merges two diverged minds, and lists the machines.
//!
//! - The store is read and written byte-compatibly with `harness/personal/store.ts`, unlocked through the
//!   password protector of `harness/personal/protectors.ts`. The CUI store is never touched, and no `cui` fact
//!   is ever exported or imported.
//! - A 32-byte recovery code is the root of trust: HKDF gives the root signing key (device certificates,
//!   revocations) and the mind key (segment encryption). Each device signs its own segments.
//! - The folder is untrusted: readers verify name hash, signature and chain before they decrypt, hold a device
//!   at a gap or fork, and apply all verified records at once with last-writer-wins per content `sync_id`.
//!
//! The binary `lucid-mindshare` drives [`run`]; see the crate README for the commands and the v0 limits.

mod cert;
mod cli;
mod code;
mod commands;
mod crypto;
mod devices;
mod error;
mod guard;
mod journal;
mod keys;
mod local;
mod records;
mod store;
mod util;

#[cfg(test)]
mod flow_tests;

pub use cli::{Context, run};
pub use error::Error;
