// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid [omp args] | lucid session | lucid acp | lucid stats | lucid check | ...`: the terminal program.

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(unix)]
    lucid_base::open_files::raise();
    let argv: Vec<_> = std::env::args_os().skip(1).collect();
    let code = lucid_cli::cli::run(&argv, &mut std::io::stdout(), &mut std::io::stderr());
    // An exit code of Windows is 32 bits, `ExitCode` holds 8: `exit` takes all of omp's. Nothing is left to drop.
    if cfg!(windows) {
        std::process::exit(code);
    }
    // A code outside 0..=255 cannot be an exit code: it counts as a failure.
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
