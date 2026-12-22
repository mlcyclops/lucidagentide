// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `cargo xtask`: workspace tasks for the Rust desktop app (ADR-R001).
//!
//! `cargo xtask parity [path]` reads the parity inventory (format in `docs/parity/README.md`),
//! prints the row counts per status and per OS, and exits 0 only when the merge gate is met.
//! A missing inventory prints "inventory not written yet" and exits 1: no inventory means the
//! gate is unmet.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

const COLUMNS: [&str; 8] = [
    "id",
    "function",
    "electron location",
    "rust equivalent",
    "status",
    "windows",
    "macos",
    "linux",
];
const OSES: [&str; 3] = ["Windows", "macOS", "Linux"];

#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    rows: usize,
    /// Table rows without exactly eight cells; any one keeps the gate unmet.
    malformed: usize,
    status: BTreeMap<String, usize>,
    os: [BTreeMap<String, usize>; 3],
    gate_met: bool,
}

fn cells(line: &str) -> Option<Vec<String>> {
    let inner = line.trim().strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    Some(
        inner
            .split('|')
            .map(|c| c.trim().trim_matches('`').to_lowercase())
            .collect(),
    )
}

/// First word of a cell: `partial (no drag)` counts as `partial`.
fn word(cell: &str) -> String {
    cell.split_whitespace()
        .next()
        .map_or("", |w| w.trim_matches('`'))
        .to_owned()
}

fn parse(text: &str) -> Counts {
    let mut c = Counts::default();
    let mut all_done = true;
    let mut in_table = false;
    for line in text.lines() {
        let Some(row) = cells(line) else {
            in_table = false;
            continue;
        };
        if row == COLUMNS {
            in_table = true;
            continue;
        }
        if !in_table
            || row
                .iter()
                .all(|x| x.chars().all(|ch| matches!(ch, '-' | ':')))
        {
            continue;
        }
        let [_, _, _, _, status, w, m, l] = row.as_slice() else {
            c.malformed += 1;
            all_done = false;
            continue;
        };
        let status = word(status);
        let oses = [word(w), word(m), word(l)];
        let done = match status.as_str() {
            "retired" | "deferred" => true,
            "parity" => oses.iter().all(|o| o == "yes" || o == "n/a"),
            _ => false,
        };
        all_done &= done;
        c.rows += 1;
        *c.status.entry(status).or_default() += 1;
        for (map, o) in c.os.iter_mut().zip(oses) {
            *map.entry(o).or_default() += 1;
        }
    }
    c.gate_met = c.rows > 0 && all_done;
    c
}

fn report(c: &Counts) -> String {
    let join = |m: &BTreeMap<String, usize>| {
        m.iter()
            .map(|(k, v)| format!("{k} {v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut out = format!("rows: {}\nstatus: {}\n", c.rows, join(&c.status));
    if c.malformed > 0 {
        writeln!(out, "malformed rows (not eight cells): {}", c.malformed)
            .expect("writing to a String cannot fail");
    }
    for (name, m) in OSES.iter().zip(&c.os) {
        writeln!(out, "{name}: {}", join(m)).expect("writing to a String cannot fail");
    }
    out.push_str(if c.gate_met {
        "gate: met\n"
    } else {
        "gate: not met\n"
    });
    out
}

#[expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a CLI reports on the terminal"
)]
fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("parity") {
        eprintln!("usage: cargo xtask parity [path to inventory.md]");
        return ExitCode::from(2);
    }
    let path = args.next().map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/parity/inventory.md"),
        PathBuf::from,
    );
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "{}: inventory not written yet\ngate: not met",
                path.display()
            );
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    let counts = parse(&text);
    print!("{}", report(&counts));
    if counts.gate_met {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "| ID | Function | Electron location | Rust equivalent | Status | Windows | macOS | Linux |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n";

    #[test]
    fn all_parity_or_retired_meets_the_gate() {
        let t = format!(
            "# Shell\n\n{HEAD}| SHELL-001 | a | m.ts:1 | x | parity | yes | n/a | yes |\n| SHELL-002 | b | m.ts:2 | | `retired` (ADR-R009) | no | no | no |\n"
        );
        let c = parse(&t);
        assert_eq!(c.rows, 2);
        assert_eq!(c.status["parity"], 1);
        assert_eq!(c.status["retired"], 1);
        assert_eq!(c.os[1]["n/a"], 1);
        assert!(c.gate_met);
    }

    #[test]
    fn deferred_rows_stay_out_of_the_gate() {
        let t = format!(
            "{HEAD}| A-1 | a | m:1 | x | parity | yes | yes | yes |\n| WORLDS-001 | b | m:2 | | deferred (owner 2026-12-22) | no | no | no |\n"
        );
        let c = parse(&t);
        assert_eq!(c.status["deferred"], 1);
        assert!(c.gate_met);
    }

    #[test]
    fn untested_os_or_partial_row_fails_the_gate() {
        let untested = format!("{HEAD}| A-1 | a | m:1 | x | parity | yes | untested | yes |\n");
        assert!(!parse(&untested).gate_met);
        let partial =
            format!("{HEAD}| A-1 | a | m:1 | x | partial (no drag) | yes | yes | yes |\n");
        let c = parse(&partial);
        assert_eq!(c.status["partial"], 1);
        assert!(!c.gate_met);
    }

    #[test]
    fn rows_from_every_table_count_and_other_tables_do_not() {
        let t = format!(
            "{HEAD}| A-1 | a | m:1 | | missing | no | no | no |\n\n| Column | Content |\n| --- | --- |\n| ID | x |\n\n## Fleet\n\n{HEAD}| F-1 | a | m:1 | | missing | no | no | no |\n"
        );
        let c = parse(&t);
        assert_eq!(c.rows, 2);
        assert_eq!(c.status["missing"], 2);
        assert_eq!(c.os[2]["no"], 2);
    }

    #[test]
    fn malformed_row_fails_the_gate() {
        let t = format!(
            "{HEAD}| A-1 | a | m:1 | x | parity | yes | yes | yes |\n| A-2 | a \\| b | m:1 | | missing | no | no | no |\n"
        );
        let c = parse(&t);
        assert_eq!(c.rows, 1);
        assert_eq!(c.malformed, 1);
        assert!(!c.gate_met);
        assert!(report(&c).contains("malformed rows (not eight cells): 1"));
    }

    #[test]
    fn empty_inventory_does_not_meet_the_gate() {
        assert!(!parse(HEAD).gate_met);
        assert!(!parse("").gate_met);
    }

    #[test]
    fn report_lists_counts_and_gate() {
        let c = parse(&format!(
            "{HEAD}| A-1 | a | m:1 | | missing | no | no | no |\n"
        ));
        assert_eq!(
            report(&c),
            "rows: 1\nstatus: missing 1\nWindows: no 1\nmacOS: no 1\nLinux: no 1\ngate: not met\n"
        );
    }
}
