// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The processes of one run, found by a mark in their environment, so that one that outlived its
//! parent is found too; and what memory they take.

use std::collections::BTreeMap;
use std::path::Path;

/// The variable every process of the run inherits.
pub(crate) const MARK: &str = "CORE_SMOKE_RUN";

/// One process.
#[derive(Debug, Clone)]
pub(crate) struct Proc {
    pub(crate) pid: u32,
    pub(crate) parent: u32,
    pub(crate) what: String,
    /// The program file and its arguments.
    pub(crate) line: String,
}

fn read(pid: u32, file: &str) -> Option<Vec<u8>> {
    std::fs::read(Path::new("/proc").join(pid.to_string()).join(file)).ok()
}

/// Parent pid and state from `/proc/<pid>/stat`; the program name in it may hold anything but the
/// last `)`.
fn stat(pid: u32) -> Option<(u32, char)> {
    let stat = String::from_utf8_lossy(&read(pid, "stat")?).into_owned();
    let mut rest = stat[stat.rfind(')')? + 1..].split_whitespace();
    let state = rest.next()?.chars().next()?;
    Some((rest.next()?.parse().ok()?, state))
}

/// A short name for a process: its program and the script it runs.
fn what(pid: u32) -> String {
    let line = read(pid, "cmdline").unwrap_or_default();
    let words: Vec<String> = line
        .split(|b| *b == 0)
        .map(|w| String::from_utf8_lossy(w).into_owned())
        .filter(|w| !w.is_empty())
        .collect();
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_owned();
    let mut name = words.first().map(|w| base(w)).unwrap_or_default();
    let script = |w: &&String| [".ts", ".js", ".py", "/omp"].iter().any(|e| w.ends_with(e));
    if let Some(s) = words.iter().skip(1).find(script) {
        name = format!("{name} {}", base(s));
    }
    name
}

/// Every live process of the run `mark`: marked itself, or below one that is.
pub(crate) fn of_run(mark: &str) -> Vec<Proc> {
    let want = format!("{MARK}={mark}");
    let mut all = BTreeMap::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if let Some((parent, state)) = stat(pid)
            && state != 'Z'
        {
            let marked = read(pid, "environ")
                .is_some_and(|env| env.split(|b| *b == 0).any(|v| v == want.as_bytes()));
            all.insert(pid, (parent, marked));
        }
    }
    let ours = |mut pid: u32| {
        while let Some((parent, marked)) = all.get(&pid) {
            if *marked {
                return true;
            }
            pid = *parent;
        }
        false
    };
    all.iter()
        .filter(|(pid, _)| ours(**pid))
        .map(|(pid, (parent, _))| Proc {
            pid: *pid,
            parent: *parent,
            what: what(*pid),
            line: command(*pid).unwrap_or_default(),
        })
        .collect()
}

/// Proportional memory of a process in MB: shared pages count for the share of each user.
fn pss_mb(pid: u32) -> Option<f64> {
    let text = String::from_utf8_lossy(&read(pid, "smaps_rollup")?).into_owned();
    let line = text.lines().find(|l| l.starts_with("Pss:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

/// Memory by kind of process, largest first, without the test itself (`me`).
pub(crate) fn memory(mark: &str) -> Vec<(String, f64)> {
    let me = std::process::id();
    let mut by: BTreeMap<String, f64> = BTreeMap::new();
    for p in of_run(mark).into_iter().filter(|p| p.pid != me) {
        *by.entry(p.what).or_default() += pss_mb(p.pid).unwrap_or(0.0);
    }
    let mut v: Vec<_> = by.into_iter().collect();
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v
}

/// Ends every process of the run at once. Only for a fresh start and at the end.
pub(crate) fn end_all(mark: &str) {
    for p in of_run(mark) {
        if p.pid != std::process::id() && p.parent != 0 {
            let _ = std::process::Command::new("kill")
                .args(["-9", &p.pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

/// The program file a process really runs (`/proc/<pid>/exe`), and its arguments.
pub(crate) fn command(pid: u32) -> Option<String> {
    let exe = std::fs::read_link(Path::new("/proc").join(pid.to_string()).join("exe")).ok()?;
    let line = String::from_utf8_lossy(&read(pid, "cmdline")?).into_owned();
    let args: Vec<&str> = line.split('\0').skip(1).filter(|a| !a.is_empty()).collect();
    Some(format!("{} {}", exe.display(), args.join(" ")))
}
