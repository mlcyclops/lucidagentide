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
    /// Structural problems (altered header, duplicate id, row count off, unproven row);
    /// any one keeps the gate unmet.
    errors: Vec<String>,
    gate_met: bool,
}

/// Splits a table row into cells. `\|` is text inside a cell, not a separator, the same
/// rule as `tools/parity_inventory_check.ts`.
fn cells(line: &str) -> Option<Vec<String>> {
    let inner = line.trim().strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if chars.peek() == Some(&'|') => {
                cur.push('|');
                chars.next();
            }
            '|' => out.push(std::mem::take(&mut cur)),
            _ => cur.push(ch),
        }
    }
    out.push(cur);
    Some(
        out.iter()
            .map(|c| c.trim().trim_matches('`').to_lowercase())
            .collect(),
    )
}

/// `## SHELL (402 rows)` gives `("SHELL", 402)`.
fn area_heading(line: &str) -> Option<(&str, usize)> {
    let (area, rest) = line.strip_prefix("## ")?.split_once(" (")?;
    let n = rest.strip_suffix(" rows)")?.parse().ok()?;
    Some((area, n))
}

/// True when a `## ` line looks like an area heading (the name is ALL-CAPS, e.g. `SHELL`,
/// `APPA`), even if its `(<N> rows)` part is damaged. Prose headings like `## Notes` are not.
fn is_area_shape(line: &str) -> bool {
    let rest = line.strip_prefix("## ").unwrap_or_default();
    let name = rest.split_whitespace().next().unwrap_or_default();
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
}

/// The five numbers a totals line must carry, in order.
struct Totals {
    rows: usize,
    parity: usize,
    partial: usize,
    missing: usize,
    retired: usize,
}

/// `Rows: 10188. Parity: 0. Partial: 27. Missing: 10161. Retired: 0.` gives the five counts.
fn totals(line: &str) -> Option<Totals> {
    let mut parts = line.strip_prefix("Rows: ")?.split('.').map(str::trim);
    let rows = parts.next()?.parse().ok()?;
    let parity = parts.next()?.strip_prefix("Parity:")?.trim().parse().ok()?;
    let partial = parts
        .next()?
        .strip_prefix("Partial:")?
        .trim()
        .parse()
        .ok()?;
    let missing = parts
        .next()?
        .strip_prefix("Missing:")?
        .trim()
        .parse()
        .ok()?;
    let retired = parts
        .next()?
        .strip_prefix("Retired:")?
        .trim()
        .parse()
        .ok()?;
    Some(Totals {
        rows,
        parity,
        partial,
        missing,
        retired,
    })
}

/// True when the cell names an ADR-R with a number after the prefix, e.g. `adr-r009`.
/// `adr-r pending` (no number) does not count.
fn has_adr_number(cell: &str) -> bool {
    let Some(at) = cell.find("adr-r") else {
        return false;
    };
    cell[at + "adr-r".len()..]
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit())
}

/// Closes an area section: its table must have been found and hold the rows its heading says.
fn close_area(c: &mut Counts, area: Option<(String, usize, usize, bool)>) {
    if let Some((name, want, got, header)) = area {
        if !header {
            c.errors
                .push(format!("{name}: header row missing or altered"));
        } else if want != got {
            c.errors
                .push(format!("{name}: heading says {want} rows, table has {got}"));
        }
    }
}

/// First word of a cell: `partial (no drag)` counts as `partial`.
fn word(cell: &str) -> String {
    cell.split_whitespace()
        .next()
        .map_or("", |w| w.trim_matches(|ch| ch == '`' || ch == ':'))
        .to_owned()
}

fn parse(text: &str) -> Counts {
    let mut c = Counts::default();
    let mut all_done = true;
    let mut in_table = false;
    let mut want_total = None;
    let mut seen = std::collections::HashSet::new();
    // (area, rows the heading says, rows counted, header found)
    let mut area: Option<(String, usize, usize, bool)> = None;
    let mut any_area = false;
    // An area heading (`## <NAME> ...`) that does not match `## <NAME> (<N> rows)`: the area
    // heading check is off, so a parity table under it is an error.
    let mut damaged_heading = false;
    for line in text.lines() {
        let Some(row) = cells(line) else {
            in_table = false;
            if line.starts_with("## ") {
                close_area(&mut c, area.take());
                area = area_heading(line).map(|(a, n)| (a.to_owned(), n, 0, false));
                any_area |= area.is_some();
                damaged_heading = area.is_none() && is_area_shape(line);
            } else if want_total.is_none() {
                want_total = totals(line);
            }
            continue;
        };
        if row == COLUMNS {
            in_table = true;
            if damaged_heading {
                c.errors.push(
                    "area heading must read \"## <AREA> (<N> rows)\"; the table below it is unchecked"
                        .to_owned(),
                );
                damaged_heading = false;
            }
            if let Some(a) = area.as_mut() {
                a.3 = true;
            }
            continue;
        }
        if !in_table
            || row
                .iter()
                .all(|x| x.chars().all(|ch| matches!(ch, '-' | ':')))
        {
            continue;
        }
        let [id, _, _, rust, status_cell, w, m, l] = row.as_slice() else {
            c.malformed += 1;
            all_done = false;
            continue;
        };
        if !seen.insert(id.clone()) {
            c.errors
                .push(format!("{}: duplicate id", id.to_uppercase()));
        }
        if let Some(a) = area.as_mut() {
            a.2 += 1;
        }
        let status = word(status_cell);
        if matches!(status.as_str(), "retired" | "deferred") && !has_adr_number(status_cell) {
            c.errors.push(format!(
                "{}: {status} needs a numbered ADR-R reference",
                id.to_uppercase()
            ));
        }
        if status == "parity" && rust.is_empty() {
            c.errors.push(format!(
                "{}: parity needs a Rust equivalent",
                id.to_uppercase()
            ));
        }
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
    close_area(&mut c, area);
    match want_total {
        Some(want) => check_totals(&mut c, &want),
        // An area was seen but no totals line parsed: the totals line is missing.
        None if any_area => c
            .errors
            .push("totals line \"Rows: <N>. Parity: ...\" missing".to_owned()),
        None => {}
    }
    c.gate_met = c.rows > 0 && all_done && c.errors.is_empty();
    c
}

/// Checks the parsed totals line against the counted rows and per-status counts.
fn check_totals(c: &mut Counts, want: &Totals) {
    let status = |name: &str| *c.status.get(name).unwrap_or(&0);
    for (what, want, got) in [
        ("rows", want.rows, c.rows),
        ("parity", want.parity, status("parity")),
        ("partial", want.partial, status("partial")),
        ("missing", want.missing, status("missing")),
        ("retired", want.retired, status("retired")),
    ] {
        if want != got {
            c.errors.push(format!(
                "totals line says {want} {what}, inventory has {got}"
            ));
        }
    }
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
    for e in &c.errors {
        writeln!(out, "error: {e}").expect("writing to a String cannot fail");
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
            "# Shell\n\nRows: 2. Parity: 1. Partial: 0. Missing: 0. Retired: 1.\n\n## SHELL (2 rows)\n\n{HEAD}| SHELL-001 | a | m.ts:1 | x | parity | yes | n/a | yes |\n| SHELL-002 | b | m.ts:2 | | `retired` (ADR-R009) | no | no | no |\n"
        );
        let c = parse(&t);
        assert_eq!(c.rows, 2);
        assert_eq!(c.status["parity"], 1);
        assert_eq!(c.status["retired"], 1);
        assert_eq!(c.os[1]["n/a"], 1);
        assert!(c.gate_met);
    }

    #[test]
    fn deferred_rows_need_an_adr_and_stay_out_of_the_gate() {
        let row = |status: &str| {
            parse(&format!(
                "{HEAD}| A-1 | a | m:1 | x | parity | yes | yes | yes |\n| WORLDS-001 | b | m:2 | | {status} | no | no | no |\n"
            ))
        };
        let c = row("deferred (ADR-R004)");
        assert_eq!(c.status["deferred"], 1);
        assert!(c.gate_met);
        for status in [
            "deferred",
            "deferred (later)",
            "deferred (owner 2026-12-22)",
            "deferred (ADR-R pending)",
        ] {
            let c = row(status);
            assert!(!c.gate_met, "{status}");
            assert!(
                report(&c).contains("WORLDS-001: deferred needs a numbered ADR-R reference"),
                "{status}"
            );
        }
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
    fn escaped_pipe_is_text_inside_a_cell() {
        let t = format!("{HEAD}| A-1 | a \\| b | m:1 | x | parity | yes | yes | yes |\n");
        let c = parse(&t);
        assert_eq!(c.rows, 1);
        assert_eq!(c.malformed, 0);
        assert!(c.gate_met);
    }

    #[test]
    fn malformed_row_fails_the_gate() {
        let t = format!(
            "{HEAD}| A-1 | a | m:1 | x | parity | yes | yes | yes |\n| A-2 | a | b | m:1 | | missing | no | no | no |\n"
        );
        let c = parse(&t);
        assert_eq!(c.rows, 1);
        assert_eq!(c.malformed, 1);
        assert!(!c.gate_met);
        assert!(report(&c).contains("malformed rows (not eight cells): 1"));
    }

    const ROW: &str = "| A-1 | a | m:1 | x | parity | yes | yes | yes |\n";

    #[test]
    fn altered_header_under_an_area_fails_loudly() {
        let t = format!(
            "Rows: 1.\n\n## A (1 rows)\n\n| ID | Function | Electron location | Rust | Status | Windows | macOS | Linux |\n| --- | --- | --- | --- | --- | --- | --- | --- |\n{ROW}"
        );
        let c = parse(&t);
        assert!(!c.gate_met);
        assert!(report(&c).contains("A: header row missing or altered"));
    }

    #[test]
    fn duplicate_ids_fail_the_gate() {
        let c = parse(&format!("Rows: 2.\n\n## A (2 rows)\n\n{HEAD}{ROW}{ROW}"));
        assert!(!c.gate_met);
        assert!(report(&c).contains("A-1: duplicate id"));
    }

    #[test]
    fn row_count_below_heading_or_totals_fails_the_gate() {
        let deleted = parse(&format!("Rows: 1.\n\n## A (2 rows)\n\n{HEAD}{ROW}"));
        assert!(!deleted.gate_met);
        assert!(report(&deleted).contains("A: heading says 2 rows, table has 1"));
        let totals = parse(&format!(
            "Rows: 2. Parity: 1. Partial: 0. Missing: 0. Retired: 0.\n\n## A (1 rows)\n\n{HEAD}{ROW}"
        ));
        assert!(!totals.gate_met);
        assert!(report(&totals).contains("totals line says 2 rows, inventory has 1"));
        assert!(parse(&format!(
            "Rows: 1. Parity: 1. Partial: 0. Missing: 0. Retired: 0.\n\n## A (1 rows)\n\n{HEAD}{ROW}"
        ))
        .gate_met);
    }

    #[test]
    fn totals_line_checks_every_number() {
        let wrong = parse(&format!(
            "Rows: 1. Parity: 1. Partial: 0. Missing: 0. Retired: 0.\n\n## A (1 rows)\n\n{HEAD}| A-1 | a | m:1 | | missing | no | no | no |\n"
        ));
        assert!(!wrong.gate_met);
        assert!(report(&wrong).contains("totals line says 1 parity, inventory has 0"));
        let bare = parse(&format!("Rows: 1.\n\n## A (1 rows)\n\n{HEAD}{ROW}"));
        assert!(!bare.gate_met);
        assert!(report(&bare).contains("totals line \"Rows: <N>. Parity: ...\" missing"));
    }

    #[test]
    fn damaged_area_heading_under_a_table_fails_loudly() {
        let damaged = parse(&format!(
            "Rows: 1. Parity: 1. Partial: 0. Missing: 0. Retired: 0.\n\n## A (1 row)\n\n{HEAD}{ROW}"
        ));
        assert!(!damaged.gate_met);
        assert!(report(&damaged).contains(
            "area heading must read \"## <AREA> (<N> rows)\"; the table below it is unchecked"
        ));
        assert!(
            parse(&format!(
                "Rows: 1. Parity: 1. Partial: 0. Missing: 0. Retired: 0.\n\n## Notes\n\n{HEAD}{ROW}"
            ))
            .gate_met
        );
    }

    #[test]
    fn retired_needs_an_adr_and_parity_needs_a_rust_cell() {
        let retired = parse(&format!(
            "{HEAD}| A-1 | a | m:1 | | retired | no | no | no |\n"
        ));
        assert!(!retired.gate_met);
        assert!(report(&retired).contains("A-1: retired needs a numbered ADR-R reference"));
        let pending = parse(&format!(
            "{HEAD}| A-1 | a | m:1 | | `retired` (ADR-R pending) | no | no | no |\n"
        ));
        assert!(!pending.gate_met);
        assert!(report(&pending).contains("A-1: retired needs a numbered ADR-R reference"));
        let numbered = parse(&format!(
            "{HEAD}| A-1 | a | m:1 | | `retired` (ADR-R009) | no | no | no |\n"
        ));
        assert!(numbered.gate_met);
        let parity = parse(&format!(
            "{HEAD}| A-1 | a | m:1 | | parity | yes | yes | yes |\n"
        ));
        assert!(!parity.gate_met);
        assert!(report(&parity).contains("A-1: parity needs a Rust equivalent"));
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
