// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The front door: the program on the port the app knows, in front of the TypeScript engine
//! (`desktop/dev.ts`) on a private port. It owns no route yet and passes every request on.
//!
//! [`owners`] says which engine answers a path, [`proxy`] passes requests on, and [`engine`] starts the
//! TypeScript engine and starts it again when it ends.
//!
//! What it keeps to:
//! - A request goes to the engine at most once, on a connection of its own. Nothing is retried.
//! - Method, path, query, headers and both bodies stay as sent. Only the headers that describe one
//!   connection (`Connection` and its kind) are left out.
//! - It sets no limit on how long the engine may be silent. The limits it does set are in [`proxy::Limits`].
//! - Its log names the method and the path. Never a query, a header or a body.

pub mod engine;
pub mod owners;
pub mod proxy;

/// One line on stderr, which the program that started the front door collects.
fn log(line: std::fmt::Arguments<'_>) {
    use std::io::Write as _;
    // A closed stderr must not end the front door.
    let _ = writeln!(std::io::stderr().lock(), "[front-door] {line}");
}
