// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Delegation-card run scoping, settling and ETA (`subagent_filter.ts`, P-TASK.5/6, P-PROGRESS.2). Pure.
//! Times are epoch milliseconds as `f64`, like the TS numbers.

use std::borrow::Cow;
use std::collections::HashSet;

use super::answer::collapse_ws;

/// The fields of a run view the batch filter needs.
pub trait BatchRun {
    /// Task id.
    fn name(&self) -> &str;
    /// Full assignment text.
    fn assignment(&self) -> &str;
}

/// One delegation card's batch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubagentBatch {
    /// Per-task ids from the delegation input; `None` when auto-generated.
    pub names: Option<Vec<String>>,
    /// Assignment texts (capped at 200 chars by the backend).
    pub assignments: Vec<String>,
    /// The only delegation card this turn (enables show-all fallback).
    pub sole_card: bool,
}

/// Quiet this long with no output: the run is not working any more.
pub const RUN_IDLE_MS: f64 = 10.0 * 60_000.0;
/// Runs that never appeared this long after the turn ended are not coming.
pub const NO_RUNS_GRACE_MS: f64 = 15_000.0;
/// Samples kept in persisted history.
pub const RUN_SAMPLE_CAP: usize = 100;
/// What a live run without usable history shows.
pub const ETA_ESTIMATING: &str = "ETA estimating";

fn norm(s: &str) -> String {
    // Counts chars, not UTF-16 units (TS `slice(0, 200)`).
    collapse_ws(s).chars().take(200).collect()
}

/// A run's settle inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunState {
    /// Output exists.
    pub done: bool,
    /// Last transcript activity.
    pub last_at: f64,
}

/// May the delegation card stop animating? Never while the turn runs.
#[must_use]
pub fn delegation_settled(runs: &[RunState], turn_ended_at: Option<f64>, now: f64) -> bool {
    let Some(ended) = turn_ended_at else {
        return false;
    };
    if runs.is_empty() {
        return now - ended >= NO_RUNS_GRACE_MS;
    }
    runs.iter()
        .all(|r| r.done || now - r.last_at >= RUN_IDLE_MS)
}

/// Keep only the runs of `batch`: by name, else by assignment prefix; capped at the batch size; an empty
/// match on the sole card shows all runs.
#[must_use]
pub fn filter_runs_for_batch<'a, R: BatchRun>(runs: &'a [R], batch: &SubagentBatch) -> Vec<&'a R> {
    if runs.is_empty() {
        return Vec::new();
    }
    let matched: Vec<&R> = match batch.names.as_deref() {
        Some(names) if !names.is_empty() => {
            let set: HashSet<&str> = names.iter().map(String::as_str).collect();
            runs.iter().filter(|r| set.contains(r.name())).collect()
        }
        _ => {
            let asg: Vec<String> = batch
                .assignments
                .iter()
                .map(|a| norm(a))
                .filter(|a| !a.is_empty())
                .collect();
            runs.iter()
                .filter(|r| {
                    let ra = norm(r.assignment());
                    !ra.is_empty()
                        && asg
                            .iter()
                            .any(|a| a.starts_with(&ra) || ra.starts_with(a.as_str()))
                })
                .collect()
        }
    };
    if !matched.is_empty() {
        let size = batch
            .assignments
            .len()
            .max(batch.names.as_ref().map_or(0, Vec::len));
        return if size > 0 {
            matched.into_iter().take(size).collect()
        } else {
            matched
        };
    }
    if batch.sole_card {
        runs.iter().collect()
    } else {
        matched
    }
}

/// A run's timing (`startedAt`/`endedAt` are `None` or 0 when unknown).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimedRun {
    /// Task id.
    pub name: String,
    /// Finished.
    pub done: bool,
    /// Last activity.
    pub last_at: f64,
    /// Start time.
    pub started_at: Option<f64>,
    /// End time.
    pub ended_at: Option<f64>,
}

/// One finished run's length, keyed `name@start`.
#[derive(Clone, Debug, PartialEq)]
pub struct RunSample {
    /// Key.
    pub k: String,
    /// Length in ms.
    pub ms: f64,
}

/// A finished run's length when both ends are known and ordered.
#[must_use]
pub fn run_length_ms(r: &TimedRun) -> Option<f64> {
    let s = r.started_at.unwrap_or(0.0);
    let e = r.ended_at.unwrap_or(0.0);
    (r.done && s > 0.0 && e >= s).then_some(e - s)
}

/// Fold newly finished runs into history; borrowed (unchanged) when nothing was added.
#[must_use]
pub fn merge_run_samples<'a>(
    stored: &'a [RunSample],
    runs: &[TimedRun],
    cap: usize,
) -> Cow<'a, [RunSample]> {
    let mut have: HashSet<String> = stored.iter().map(|s| s.k.clone()).collect();
    let mut add = Vec::new();
    for r in runs {
        let Some(ms) = run_length_ms(r) else { continue };
        let k = format!("{}@{}", r.name, r.started_at.unwrap_or(0.0));
        if have.insert(k.clone()) {
            add.push(RunSample { k, ms });
        }
    }
    if add.is_empty() {
        return Cow::Borrowed(stored);
    }
    let mut next = stored.to_vec();
    next.extend(add);
    if next.len() > cap {
        next.drain(..next.len() - cap);
    }
    Cow::Owned(next)
}

/// A run's ETA view.
#[derive(Clone, Debug, PartialEq)]
pub struct RunEta {
    /// Still working.
    pub live: bool,
    /// Ms left; `None` while estimating or past the typical length.
    pub eta_ms: Option<f64>,
    /// Label text.
    pub label: String,
}

fn usable(n: f64) -> bool {
    n.is_finite() && n >= 0.0
}

/// `humanMs` of `turn_progress.ts`.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "usable() bounds it"
)]
pub fn human_ms(ms: f64) -> String {
    if !usable(ms) {
        return "?".into();
    }
    let s = (ms / 1000.0).round() as u64;
    if s < 60 {
        return format!("{s} s");
    }
    let (m, rs) = (s / 60, s % 60);
    if m < 60 {
        return if rs > 0 {
            format!("{m} m {rs} s")
        } else {
            format!("{m} m")
        };
    }
    format!("{} h {} m", m / 60, m % 60)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "small counts"
)]
fn percentile(values: &[f64], p: f64) -> f64 {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let idx = ((p * v.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(v.len() - 1);
    v[idx]
}

/// ETA of a run against finished run lengths (`estimateFromSamples` + `etaPhrase`, min 2 samples).
#[must_use]
pub fn run_eta(r: &TimedRun, samples: &[f64], now: f64) -> RunEta {
    if r.done {
        let label = run_length_ms(r)
            .map_or_else(|| "done".to_owned(), |ms| format!("took {}", human_ms(ms)));
        return RunEta {
            live: false,
            eta_ms: Some(0.0),
            label,
        };
    }
    if now - r.last_at >= RUN_IDLE_MS {
        return RunEta {
            live: false,
            eta_ms: None,
            label: "stopped reporting".into(),
        };
    }
    let start = r.started_at.unwrap_or(0.0);
    let estimating = RunEta {
        live: true,
        eta_ms: None,
        label: ETA_ESTIMATING.into(),
    };
    if start <= 0.0 {
        return estimating;
    }
    let elapsed = (now - start).max(0.0);
    let good: Vec<f64> = samples
        .iter()
        .copied()
        .filter(|&s| usable(s) && s > 0.0)
        .collect();
    if !usable(elapsed) || good.len() < 2 {
        return estimating;
    }
    let typical = percentile(&good, 0.75).max(1.0);
    if elapsed > typical {
        // estimateFromSamples gives etaMs 0 when overrun, so etaPhrase takes the "typically" branch.
        RunEta {
            live: true,
            eta_ms: None,
            label: format!("longer than usual (typically {})", human_ms(typical)),
        }
    } else {
        let left = typical - elapsed;
        RunEta {
            live: true,
            eta_ms: Some(left),
            label: format!("about {} left (est.)", human_ms(left)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Run(&'static str, String);
    impl BatchRun for Run {
        fn name(&self) -> &str {
            self.0
        }
        fn assignment(&self) -> &str {
            &self.1
        }
    }
    fn run(n: &'static str, a: &str) -> Run {
        Run(n, a.to_owned())
    }
    fn batch(names: Option<&[&str]>, asg: &[&str], sole: u8) -> SubagentBatch {
        SubagentBatch {
            names: names.map(|n| n.iter().map(|s| (*s).to_owned()).collect()),
            assignments: asg.iter().map(|s| (*s).to_owned()).collect(),
            sole_card: sole == 1,
        }
    }
    fn names(v: &[&Run]) -> Vec<&'static str> {
        v.iter().map(|r| r.0).collect()
    }

    #[test]
    fn two_named_batches() {
        let union = [
            run("AuthLoader", "Wire the auth loader"),
            run("AuthTester", "Test the auth loader"),
            run("AuthDocs", "Document the auth loader"),
            run("UiPolish", "Polish the settings UI"),
            run("UiTests", "Test the settings UI"),
            run("UiDocs", "Document the settings UI"),
        ];
        let a = batch(
            Some(&["AuthLoader", "AuthTester", "AuthDocs"]),
            &["a1", "a2", "a3"],
            0,
        );
        let b = batch(
            Some(&["UiPolish", "UiTests", "UiDocs"]),
            &["b1", "b2", "b3"],
            0,
        );
        assert_eq!(
            names(&filter_runs_for_batch(&union, &a)),
            ["AuthLoader", "AuthTester", "AuthDocs"]
        );
        assert_eq!(
            names(&filter_runs_for_batch(&union, &b)),
            ["UiPolish", "UiTests", "UiDocs"]
        );
    }

    #[test]
    fn names_win_over_assignment() {
        let union = [
            run("Mine", "Fix the parser"),
            run("Other-1", "Fix the parser"),
        ];
        assert_eq!(
            names(&filter_runs_for_batch(
                &union,
                &batch(Some(&["Mine"]), &["Fix the parser"], 0)
            )),
            ["Mine"]
        );
    }

    #[test]
    fn capped_prefix_matches() {
        let long = format!(
            "Refactor the session store so every lane persists its approval scope {}",
            "x".repeat(300)
        );
        let union = [
            run("agent-1", &long),
            run("agent-2", "Something entirely unrelated"),
        ];
        let capped: String = long.chars().take(200).collect();
        assert_eq!(
            names(&filter_runs_for_batch(&union, &batch(None, &[&capped], 0))),
            ["agent-1"]
        );
    }

    #[test]
    fn whitespace_normalized() {
        let union = [run("agent-1", "  Fix   the\n  parser edge cases  ")];
        assert_eq!(
            names(&filter_runs_for_batch(
                &union,
                &batch(None, &["Fix the parser edge cases"], 0)
            )),
            ["agent-1"]
        );
    }

    #[test]
    fn both_prefix_directions() {
        let union = [run("agent-1", "Build the fleet grid")];
        let b = batch(None, &["Build the fleet grid with approval chips"], 0);
        assert_eq!(names(&filter_runs_for_batch(&union, &b)), ["agent-1"]);
    }

    #[test]
    fn sole_card_fallback_and_multi_card_empty() {
        let union = [run("a", "one thing"), run("b", "another thing")];
        assert_eq!(
            names(&filter_runs_for_batch(
                &union,
                &batch(None, &["totally different text"], 1)
            )),
            ["a", "b"]
        );
        assert!(
            filter_runs_for_batch(&union, &batch(None, &["totally different text"], 0)).is_empty()
        );
    }

    #[test]
    fn capped_at_batch_size() {
        let union = [
            run("agent-1", "Migrate module A to the new API"),
            run("agent-2", "Migrate module B to the new API"),
            run("agent-3", "Migrate module C to the new API"),
        ];
        assert_eq!(
            filter_runs_for_batch(
                &union,
                &batch(None, &["Migrate module", "Migrate module"], 0)
            )
            .len(),
            2
        );
    }

    #[test]
    fn empty_runs() {
        assert!(filter_runs_for_batch::<Run>(&[], &batch(None, &["x"], 1)).is_empty());
    }

    const T: f64 = 1_000_000.0;
    fn fin(last_at: f64) -> RunState {
        RunState {
            done: true,
            last_at,
        }
    }
    fn busy(last_at: f64) -> RunState {
        RunState {
            done: false,
            last_at,
        }
    }

    #[test]
    fn settled_live_while_working() {
        assert!(!delegation_settled(&[fin(T)], None, T + RUN_IDLE_MS * 2.0));
        assert!(!delegation_settled(
            &[fin(T), busy(T + 50_000.0)],
            Some(T),
            T + 60_000.0
        ));
    }

    #[test]
    fn settled_when_done_or_quiet() {
        assert!(delegation_settled(&[fin(T), fin(T)], Some(T), T + 1.0));
        assert!(delegation_settled(
            &[fin(T), busy(T)],
            Some(T),
            T + RUN_IDLE_MS
        ));
    }

    #[test]
    fn settled_no_runs_grace() {
        assert!(!delegation_settled(
            &[],
            Some(T),
            T + NO_RUNS_GRACE_MS - 1.0
        ));
        assert!(delegation_settled(&[], Some(T), T + NO_RUNS_GRACE_MS));
    }

    const T2: f64 = 5_000_000.0;
    fn live() -> TimedRun {
        TimedRun {
            name: "a".into(),
            done: false,
            last_at: T2,
            started_at: Some(T2 - 30_000.0),
            ended_at: None,
        }
    }

    #[test]
    fn eta_with_history_or_estimating() {
        assert_eq!(
            run_eta(&live(), &[60_000.0, 60_000.0], T2),
            RunEta {
                live: true,
                eta_ms: Some(30_000.0),
                label: "about 30 s left (est.)".into()
            }
        );
        assert_eq!(
            run_eta(&live(), &[60_000.0], T2),
            RunEta {
                live: true,
                eta_ms: None,
                label: ETA_ESTIMATING.into()
            }
        );
        let r = TimedRun {
            started_at: Some(0.0),
            ..live()
        };
        assert_eq!(run_eta(&r, &[60_000.0, 60_000.0], T2).label, ETA_ESTIMATING);
    }

    #[test]
    fn eta_overrun_unknown() {
        let e = run_eta(
            &TimedRun {
                started_at: Some(T2 - 90_000.0),
                ..live()
            },
            &[60_000.0, 60_000.0],
            T2,
        );
        assert_eq!(e.eta_ms, None);
        assert_eq!(e.label, "longer than usual (typically 1 m)");
    }

    #[test]
    fn eta_finished_and_silent() {
        let done = TimedRun {
            done: true,
            ended_at: Some(T2),
            ..live()
        };
        assert_eq!(
            run_eta(&done, &[], T2),
            RunEta {
                live: false,
                eta_ms: Some(0.0),
                label: "took 30 s".into()
            }
        );
        assert!(
            !run_eta(
                &TimedRun {
                    last_at: T2 - RUN_IDLE_MS,
                    ..live()
                },
                &[60_000.0, 60_000.0],
                T2
            )
            .live
        );
    }

    fn done(name: &str, s: f64, ms: f64) -> TimedRun {
        TimedRun {
            name: name.into(),
            done: true,
            last_at: s + ms,
            started_at: Some(s),
            ended_at: Some(s + ms),
        }
    }

    #[test]
    fn merge_counts_once() {
        let running = TimedRun {
            name: "b".into(),
            done: false,
            last_at: 1.0,
            started_at: Some(1.0),
            ended_at: None,
        };
        let once = merge_run_samples(
            &[],
            &[done("a", 100.0, 5_000.0), running, done("c", 0.0, 7_000.0)],
            RUN_SAMPLE_CAP,
        )
        .into_owned();
        assert_eq!(once.iter().map(|s| s.ms).collect::<Vec<_>>(), [5_000.0]);
        assert!(matches!(
            merge_run_samples(&once, &[done("a", 100.0, 5_000.0)], RUN_SAMPLE_CAP),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn merge_keeps_newest() {
        let s = merge_run_samples(
            &[],
            &[
                done("a", 1.0, 10.0),
                done("b", 2.0, 20.0),
                done("c", 3.0, 30.0),
            ],
            2,
        );
        assert_eq!(s.iter().map(|x| x.ms).collect::<Vec<_>>(), [20.0, 30.0]);
    }

    #[test]
    fn golden_matches_ts() {
        use serde_json::Value as Json;
        let g: Json = serde_json::from_str(include_str!(
            "../../../../../fixtures/lucid-ui/chat/subagent.json"
        ))
        .expect("golden parses");
        let arr = |j: &Json, k: &str| j.get(k).and_then(Json::as_array).expect(k).clone();
        let num = |j: &Json, k: &str| j.get(k).and_then(Json::as_f64);
        let st = |j: &Json, k: &str| j.get(k).and_then(Json::as_str).expect(k).to_owned();
        let parse = |s: &str| s.parse::<f64>().expect("number");
        let timed = |j: &Json| TimedRun {
            name: st(j, "name"),
            done: j.get("done").and_then(Json::as_bool).expect("done"),
            last_at: num(j, "lastAt").expect("lastAt"),
            started_at: num(j, "startedAt"),
            ended_at: num(j, "endedAt"),
        };
        let samples = |j: &Json, k: &str| -> Vec<RunSample> {
            arr(j, k)
                .iter()
                .map(|s| RunSample {
                    k: st(s, "k"),
                    ms: num(s, "ms").expect("ms"),
                })
                .collect()
        };
        for c in arr(&g, "humanMs") {
            assert_eq!(human_ms(parse(&st(&c, "ms"))), st(&c, "out"));
        }
        for c in arr(&g, "runEta") {
            let r = timed(c.get("run").expect("run"));
            let s: Vec<f64> = arr(&c, "samples")
                .iter()
                .map(|v| parse(v.as_str().expect("sample")))
                .collect();
            let o = c.get("out").expect("out");
            let want = RunEta {
                live: o.get("live").and_then(Json::as_bool).expect("live"),
                eta_ms: num(o, "etaMs"),
                label: st(o, "label"),
            };
            assert_eq!(run_eta(&r, &s, num(&c, "now").expect("now")), want, "{c}");
        }
        for c in arr(&g, "merge") {
            let stored = samples(&c, "stored");
            let runs: Vec<TimedRun> = arr(&c, "runs").iter().map(timed).collect();
            let cap = c.get("cap").and_then(Json::as_u64).expect("cap");
            let got = merge_run_samples(&stored, &runs, usize::try_from(cap).expect("cap"));
            let same = c.get("same").and_then(Json::as_bool).expect("same");
            assert_eq!(matches!(got, Cow::Borrowed(_)), same, "{c}");
            assert_eq!(got.as_ref(), samples(&c, "out").as_slice(), "{c}");
        }
    }
}
