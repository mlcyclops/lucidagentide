// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The front door: the program on the port the app knows, in front of the TypeScript engine
//! (`desktop/dev.ts`) on a socket file. It passes every request on except those of a group the owner table gives to
//! it. The built-in table gives it `bundled`, `usage`, `incidents`, `skills`, `voice` and `reports`.
//!
//! [`owners`] says which engine answers a request and [`owner_switch`] moves a group from one to the other, [`proxy`]
//! passes requests on, over connections it keeps, and [`engine`] starts the TypeScript engine and starts it again when
//! it ends. [`link`] is the way to it, [`proof`] how it proves itself, [`internal`] what this program asks it to do, and
//! [`start_line`] what each program is told at its start. [`old_engine`] keeps two engines off one data folder and
//! port, and [`parent`] ends this program with the one that started it. [`usage`] is the group `usage`, [`voice`] the
//! Whisper part of the group `voice`, [`incidents`] the group `incidents`, [`skills`] the group `skills`, [`reports`]
//! the group `reports`, [`settings`] the groups `settings` and `sign-in`, and [`compare`] runs a group beside its owner before it
//! changes hands. A group whose answers need nothing the front door holds is a [`local::Local`]: [`boards`] is the group
//! `fleet-boards`, [`folders`] the group `folders`, [`goals`] the group `goal-reads`, [`codegraph`] the group `code-graph` and
//! [`system`] the group `system`, [`market`] the group `market`, [`git_ai`] the group `git-ai`, [`attachments`] the
//! group `attachments`, [`agents`] the group `agent-builder`. [`design_doc`] is the group `design-doc`, [`kgw_reads`] the
//! group `kgw-reads`, [`creator_reads`] the group `creator-reads` and [`meetings`] the group `meetings`. [`personal`] is
//! the group `personal`: the personal knowledge graph, whose keys never leave this program. [`browser_relay`] is the
//! group `browser-relay`.
//!
//! What it keeps to:
//! - A request goes to the engine at most once, on a connection that no other request uses meanwhile. Nothing is retried
//!   of which a byte may have gone out.
//! - Method, path, query, headers and both bodies stay as sent. Only the headers that describe one
//!   connection (`Connection` and its kind) are left out.
//! - It sets no limit on how long the engine may be silent. The limits it does set are in [`proxy::Limits`].
//! - A request goes only to the engine this program started, that still runs and that has proven itself once on this very
//!   connection, unless it was told to attach to another one.
//! - `/internal/` is between the two engines. On the port the app knows, only the TypeScript engine's own two ways in
//!   open, each with its proof: a change of the settings, and the door of the group `personal`.
//! - Its log names the method and the path. Never a query, a header or a body, and nothing the engine is told at
//!   its start.

pub mod agent_sender;
pub mod agents;
pub mod app_facts;
pub mod attachments;
pub mod boards;
pub mod browser;
pub mod browser_relay;
pub mod bundled;
pub mod chat;
pub mod chat_files;
pub mod codegraph;
pub mod compare;
pub mod controller;
pub mod creator_reads;
pub mod design_doc;
pub mod editor;
pub mod engine;
#[cfg(all(test, unix))]
#[path = "../../lucid-base/tests/support/exec_file.rs"]
mod exec_file;
pub mod file_body;
pub mod fleet;
pub mod folders;
pub mod git_ai;
pub mod goals;
mod health;
pub mod history;
pub mod image_edit;
pub mod incidents;
pub mod internal;
pub mod jobs;
pub mod kgw_reads;
pub mod left_out;
mod line;
pub mod link;
pub mod local;
pub mod log;
pub mod market;
pub mod meetings;
pub mod netstat;
pub mod network_rules;
pub mod old_engine;
pub mod owner_switch;
pub mod owners;
pub mod parent;
pub mod personal;
pub mod plugins;
pub mod preview_files;
pub mod preview_relay;
pub mod proof;
pub mod proxy;
pub mod reports;
pub mod security_review;
pub mod settings;
pub mod settings_link;
pub mod share;
pub mod side;
pub mod skills;
pub mod start_line;
pub mod system;
pub mod usage;
pub mod voice;
pub mod workspace;
pub mod workspaces;

/// As long as `desktop/dev.ts` gives its scanner for one text.
pub(crate) const SCAN_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

use log::log;
