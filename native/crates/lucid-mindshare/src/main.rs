// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid-mindshare`: syncs the LUCID personal knowledge graph between the owner's machines through a folder.
//! Prints the command's output on stdout; on any error prints one line on stderr and exits non-zero.

use std::io::Write as _;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = lucid_mindshare::Context::from_env().and_then(|ctx| {
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        lucid_mindshare::run(&args, &ctx, &mut out)
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "lucid-mindshare: {e}");
            ExitCode::FAILURE
        }
    }
}
