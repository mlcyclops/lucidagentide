// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `cargo xtask needed [base]`: which of the slower checks a pull request has to run. Without a base all of them.
//!
//! A changed file leaves a check out only if it lies in a folder listed in `KNOWN` and no line of the check names
//! it. Everything else (a file at the root, a workflow, the workspace's own files, a new folder) needs every check.

use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::ExitCode;

use crate::affected::{self, Crate, Selection};

const KNOWN: &[&str] = &[
    "desktop/",
    "docs/",
    "harness/",
    "mockups/",
    // Only the checks that build workspace crates read it: the relay and the scanner have lock files of their own.
    "native/Cargo.lock",
    "native/crates/",
    "native/lucid-holder/",
    "native/lucid-relay/",
    "native/lucid-scanner/",
    "native/packaging/",
    "scanner-sidecar/",
    "tools/",
];

/// Holds the Bun version that the checks running Bun install (`.github/actions/setup-bundled-bun`).
const BUN_PIN: &str = "native/packaging/scripts/fetch-runtimes.ts";

struct Check {
    name: &'static str,
    /// Starts of the paths its result depends on.
    paths: &'static [&'static str],
    /// Workspace crates it builds: a change of one, or of a crate it depends on, needs it.
    crates: &'static [&'static str],
}

/// The names are the ones the workflows ask for in `.github/actions/needed`.
const CHECKS: &[Check] = &[
    Check {
        name: "relay",
        paths: &["native/lucid-relay/"],
        crates: &[],
    },
    Check {
        name: "scanner",
        paths: &[
            "desktop/",
            "harness/",
            "native/lucid-scanner/",
            "scanner-sidecar/",
            "tools/",
        ],
        crates: &[],
    },
    Check {
        name: "settings",
        paths: &[
            "native/Cargo.lock",
            BUN_PIN,
            "desktop/",
            // The engine compiles the list of owners in; the Bun tests and a Rust test read the other two.
            "docs/parity/engine-owners.json",
            "docs/parity/settings-path",
            "harness/",
            "scanner-sidecar/",
            "tools/",
        ],
        crates: &["lucid-settings", "lucid-engine"],
    },
    Check {
        name: "owners",
        paths: &[
            BUN_PIN,
            "desktop/",
            "docs/parity/engine-owners.json",
            "harness/",
            // The engine it starts runs the scanner and scripts of tools/.
            "scanner-sidecar/",
            "tools/",
        ],
        crates: &[],
    },
    // The helper that is compiled, what it imports, the script, and where the bundled Bun version stands.
    Check {
        name: "smoke",
        paths: &[
            "desktop/exe_path.ts",
            "harness/scripts/appcontainer_smoke.ps1",
            BUN_PIN,
            "tools/appcontainer/",
        ],
        crates: &[],
    },
    // The probe starts the real scanner.
    Check {
        name: "gate",
        paths: &[
            BUN_PIN,
            "desktop/",
            "harness/",
            "scanner-sidecar/",
            "tools/",
        ],
        crates: &[],
    },
    Check {
        name: "omp_start",
        paths: &[
            "native/Cargo.lock",
            BUN_PIN,
            "desktop/",
            "harness/",
            "scanner-sidecar/",
            "tools/",
        ],
        crates: &["lucid-models"],
    },
];

/// The first changed file that needs `check`.
fn why<'a>(changed: &[&'a str], crates: &[Crate], check: &Check) -> Option<&'a str> {
    changed.iter().copied().find(|&path| {
        if affected::is_document(path) {
            return false;
        }
        if check.paths.iter().any(|p| path.starts_with(p))
            || !KNOWN.iter().any(|k| path.starts_with(k))
        {
            return true;
        }
        let of_crates =
            path.starts_with("native/crates/") || path.starts_with("docs/parity/evidence/");
        of_crates
            && !check.crates.is_empty()
            && match affected::choose(&[path], crates).0 {
                Selection::All => true,
                Selection::Nothing => false,
                Selection::Some(names) => check.crates.iter().any(|c| names.contains(*c)),
            }
    })
}

#[expect(clippy::print_stdout, reason = "a CLI reports on the terminal")]
fn report(base: Option<&str>) -> Result<(), String> {
    let diffed = base.map(affected::changes).transpose()?;
    let mut text = String::new();
    for check in CHECKS {
        let reason = match &diffed {
            None => Some("no base given"),
            Some((_, changed)) if changed.is_empty() => Some("no changed file found"),
            Some((crates, changed)) => {
                let changed: Vec<&str> = changed.iter().map(String::as_str).collect();
                why(&changed, crates, check)
            }
        };
        match reason {
            Some(r) => println!("{}: needed ({})", check.name, r.escape_debug()),
            None => println!("{}: not needed", check.name),
        }
        writeln!(text, "{}={}", check.name, reason.is_some()).map_err(|e| e.to_string())?;
    }
    if let Some(path) = std::env::var_os("GITHUB_OUTPUT") {
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| format!("GITHUB_OUTPUT: {e}"))?;
    }
    Ok(())
}

/// `cargo xtask needed [base]`.
#[expect(clippy::print_stderr, reason = "a CLI reports on the terminal")]
pub(crate) fn needed(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let base = args.next();
    let base = match base.as_deref().map(OsStr::to_str) {
        Some(None) => {
            eprintln!("usage: cargo xtask needed [base commit or branch]");
            return ExitCode::from(2);
        }
        base => base.flatten(),
    };
    match report(base) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checks(changed: &[&str]) -> Vec<&'static str> {
        let c =
            |name: &str, deps: &[&str]| Crate::new(name, &format!("native/crates/{name}"), deps);
        let crates = [
            c("lucid-base", &[]),
            c("lucid-settings", &["lucid-base"]),
            c("lucid-models", &["lucid-settings"]),
            c("lucid-engine", &["lucid-models"]),
            c("lucid-ui", &["lucid-base"]),
        ];
        CHECKS
            .iter()
            .filter(|k| why(changed, &crates, k).is_some())
            .map(|k| k.name)
            .collect()
    }

    const ALL: &[&str] = &[
        "relay",
        "scanner",
        "settings",
        "owners",
        "smoke",
        "gate",
        "omp_start",
    ];

    #[test]
    fn a_change_needs_what_it_can_break() {
        assert_eq!(checks(&["docs/a.md", "README.md"]), [""; 0]);
        assert_eq!(checks(&["native/crates/lucid-ui/src/lib.rs"]), [""; 0]);
        assert_eq!(checks(&["native/lucid-relay/src/main.rs"]), ["relay"]);
        assert_eq!(checks(&["native/Cargo.lock"]), ["settings", "omp_start"]);
        assert_eq!(
            checks(&["native/crates/lucid-engine/src/lib.rs"]),
            ["settings"]
        );
        assert_eq!(
            checks(&["native/crates/lucid-settings/src/lib.rs"]),
            ["settings", "omp_start"]
        );
        assert_eq!(
            checks(&[BUN_PIN]),
            ["settings", "owners", "smoke", "gate", "omp_start"]
        );
        assert_eq!(
            checks(&["scanner-sidecar/server.py"]),
            ["scanner", "settings", "owners", "gate", "omp_start"]
        );
        assert_eq!(
            checks(&["docs/parity/engine-owners.json"]),
            ["settings", "owners"]
        );
        for path in [
            "docs/parity/settings-path.md",
            "docs/parity/settings-path-examples.json",
        ] {
            assert_eq!(checks(&[path]), ["settings"], "{path}");
        }
        assert_eq!(
            checks(&["desktop/exe_path.ts"]),
            [
                "scanner",
                "settings",
                "owners",
                "smoke",
                "gate",
                "omp_start"
            ]
        );
        assert_eq!(
            checks(&["tools/appcontainer/lucid_appcontainer.ts"]),
            [
                "scanner",
                "settings",
                "owners",
                "smoke",
                "gate",
                "omp_start"
            ]
        );
    }

    #[test]
    fn a_file_outside_the_known_folders_needs_every_check() {
        for path in [
            "package.json",
            "bun.lock",
            ".github/workflows/scanner.yml",
            "native/Cargo.toml",
            "native/xtask/src/needed.rs",
            "patches/omp.patch",
            "new-folder/x",
        ] {
            assert_eq!(checks(&["docs/a.md", path]), ALL, "{path}");
        }
    }
}
