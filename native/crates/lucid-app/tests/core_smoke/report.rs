// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What a run says: the steps, the times, the memory, and what the app asked its engine.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::desk::Res;
use crate::procs;
use crate::world::Start;

/// How long the app is left alone for its numbers at rest.
const IDLE: Duration = Duration::from_secs(60);

/// A span of time, in ms since 1970, as the engine's record has it.
type Span = (u128, u128);
/// Memory by process, MB.
type Memory = Vec<(String, f64)>;

/// The numbers of a run, filled in by the steps.
#[derive(Debug)]
pub(crate) struct Numbers {
    /// Enter to the first word on the screen, and of it Enter to the model's request.
    pub(crate) first_letter: Option<(Duration, Duration)>,
    pub(crate) close: Option<Duration>,
    /// What outlived the app, and when the last of it was gone.
    pub(crate) left: Vec<String>,
    pub(crate) all_gone: Option<Duration>,
    /// Fields that lost typed text ([`crate::world::World::lost`]).
    pub(crate) lost: Vec<String>,
    pub(crate) memory_idle: Memory,
    pub(crate) memory_turn: Memory,
    pub(crate) start: Option<Span>,
    pub(crate) idle: Option<Span>,
    pub(crate) chat: Option<Span>,
    /// Program files that ran, and what they ran.
    pub(crate) programs: BTreeSet<String>,
    /// The version the running omp reports.
    pub(crate) omp: Res<String>,
}

/// The result of one step.
#[derive(Debug)]
pub(crate) struct Outcome {
    pub(crate) number: usize,
    pub(crate) name: &'static str,
    pub(crate) why: Option<String>,
    pub(crate) took: Duration,
}

impl Default for Numbers {
    fn default() -> Self {
        Self {
            first_letter: None,
            close: None,
            left: Vec::new(),
            all_gone: None,
            lost: Vec::new(),
            memory_idle: Memory::new(),
            memory_turn: Memory::new(),
            start: None,
            idle: None,
            chat: None,
            programs: BTreeSet::new(),
            omp: Err("omp did not start".to_owned()),
        }
    }
}

impl Numbers {
    pub(crate) fn now() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    }

    /// Leaves the app alone for a minute, then reads its memory.
    pub(crate) fn watch_idle(&mut self, mark: &str) {
        let from = Self::now();
        sleep(IDLE);
        self.idle = Some((from, Self::now()));
        self.memory_idle = procs::memory(mark);
    }
}

/// How often each route was asked in `span`, most first.
fn routes(log: &str, span: Option<Span>) -> Vec<(String, usize)> {
    let Some((from, to)) = span else {
        return Vec::new();
    };
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for line in log.lines() {
        if let Some((at, what)) = line.split_once(' ')
            && at.parse().is_ok_and(|at| (from..=to).contains(&at))
        {
            *by.entry(what).or_default() += 1;
        }
    }
    let mut v: Vec<_> = by.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
    v.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    v
}

fn ms(d: Duration) -> String {
    format!("{} ms", d.as_millis())
}

/// The head of the report: every step and how it went.
fn steps_table(program: &Path, steps: &[Outcome]) -> String {
    let mut t = String::new();
    let passed = steps.iter().filter(|s| s.why.is_none()).count();
    let _ = writeln!(
        t,
        "# Core smoke: {passed} of {} steps\n\n`{}`\n",
        steps.len(),
        program.display()
    );
    let _ = writeln!(t, "| # | Step | Result | Seconds |\n|---|---|---|---|");
    for s in steps {
        let r = s.why.as_ref().map_or_else(
            || "ok".to_owned(),
            |w| format!("**FAILED**: {}", w.replace('|', "/")),
        );
        let _ = writeln!(
            t,
            "| {} | {} | {r} | {:.1} |",
            s.number,
            s.name,
            s.took.as_secs_f32()
        );
    }
    t
}

/// Writes `report.md` and `report.json` into `dir`, and returns the text.
pub(crate) fn write(
    dir: &Path,
    program: &Path,
    steps: &[Outcome],
    starts: &[Start],
    n: &Numbers,
    routes_log: &Path,
) -> std::io::Result<String> {
    let mut t = steps_table(program, steps);
    let _ = writeln!(t, "\n| Time | |\n|---|---|");
    for (what, s) in ["first start", "second start", "third start"]
        .iter()
        .zip(starts)
    {
        let ready = s.ready.map_or_else(|| "never".to_owned(), ms);
        let _ = writeln!(
            t,
            "| {what}: to the window, to the message box | {}, {ready} |",
            ms(s.window)
        );
    }
    if let Some((all, asked)) = n.first_letter {
        let _ = writeln!(
            t,
            "| Enter to the first word of the first answer (of it: until the model was asked) | {} ({}) |",
            ms(all),
            ms(asked)
        );
    }
    if !n.programs.is_empty() {
        let _ = writeln!(
            t,
            "| omp says it is | {} |",
            n.omp.as_deref().unwrap_or("nothing")
        );
    }
    if let Some(d) = n.close {
        let _ = writeln!(t, "| close pressed to the app's end | {} |", ms(d));
    }
    for f in &n.lost {
        let _ = writeln!(t, "| a field lost typed text | {f} |");
    }
    if let Some(d) = n.all_gone {
        let _ = writeln!(t, "| the app's end to its last process gone | {} |", ms(d));
    }
    for l in &n.left {
        let _ = writeln!(t, "| outlived the app | {} |", l.replace('|', "/"));
    }
    for (what, m) in [
        ("at rest for 60 s", &n.memory_idle),
        ("during a turn", &n.memory_turn),
    ] {
        let sum: f64 = m.iter().map(|(_, mb)| mb).sum();
        let _ = writeln!(
            t,
            "\n| Memory {what} (PSS) | MB |\n|---|---|\n| all | {sum:.0} |"
        );
        for (p, mb) in m {
            let _ = writeln!(t, "| {p} | {mb:.0} |");
        }
    }
    let log = std::fs::read_to_string(routes_log).unwrap_or_default();
    let spans = [
        ("at the second start", n.start),
        ("at rest for 60 s", n.idle),
        ("during one chat turn", n.chat),
    ];
    let mut by_span = serde_json::Map::new();
    for (what, span) in spans {
        let r = routes(&log, span);
        let sum: usize = r.iter().map(|(_, n)| n).sum();
        let _ = writeln!(t, "\n| Engine requests {what} | {sum} |\n|---|---|");
        for (route, n) in &r {
            let _ = writeln!(t, "| `{route}` | {n} |");
        }
        by_span.insert(what.to_owned(), r.into_iter().collect());
    }
    let millis = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
    let all = json!({
        "program": program,
        "steps": steps.iter().map(|s| json!({ "name": s.name, "ok": s.why.is_none(), "why": s.why, "ms": millis(s.took) })).collect::<Vec<_>>(),
        "starts": starts.iter().map(|s| json!({ "windowMs": millis(s.window), "readyMs": s.ready.map(millis) })).collect::<Vec<_>>(),
        "firstWordMs": n.first_letter.map(|f| millis(f.0)),
        "closeMs": n.close.map(millis),
        "allGoneMs": n.all_gone.map(millis),
        "outlived": n.left,
        "lostText": n.lost,
        "memoryIdleMb": n.memory_idle.iter().cloned().collect::<BTreeMap<_, _>>(),
        "memoryTurnMb": n.memory_turn.iter().cloned().collect::<BTreeMap<_, _>>(),
        "programs": n.programs,
        "omp": n.omp.as_ref().ok(),
        "routes": by_span,
    });
    std::fs::write(dir.join("report.json"), format!("{all:#}\n"))?;
    std::fs::write(dir.join("report.md"), &t)?;
    Ok(t)
}
