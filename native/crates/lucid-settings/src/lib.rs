// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-settings`: the settings file `lucid-gui.json` with one writer, the **owner**, while two engines run side
//! by side. The protocol is `docs/parity/settings-path.md`; this crate is the Rust half of it.
//!
//! - [`role`]: which part a process has, from its environment.
//! - [`owner`]: writes the file and answers `POST /internal/settings/change`.
//! - [`sender`]: reads the file itself and sends its changes to the owner. [`sender::Reader`] only reads.
//! - [`registry`]: the two lists of settings and what the owner does after each change.
//! - [`vault_names`]: how an entry names its secret in the vault.
//!
//! Clock, transport, vault and the owner's follow-up work are passed in. Nothing calls this crate yet and no part is
//! switched on. The calls block: an async engine runs them on its blocking threads.

pub mod change;
pub mod clock;
mod file;
pub mod json;
pub mod owner;
pub mod registry;
pub mod role;
pub mod sender;
pub mod settings;
pub mod vault_names;

pub use file::{FileError, lock as lock_file};

/// Where one line for the log goes. The lines name settings, never values.
pub type Log = std::sync::Arc<dyn Fn(&str) + Send + Sync>;
