// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The metrics of one run (the per-run half of `harness/brief/evals.ts`). Pure.
//!
//! Each metric carries an evidence [`MetricTier`]; a signal that is absent is `None` with
//! [`MetricTier::NeedsSignal`], never zero. Only these measured values go into the ledger. The substitutes in
//! [`Extras::derived`] are for the report alone.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use lucid_session::util::{cmp_utf16, js_num, js_trim};
use regex::Regex;

use super::{ascii, js_round, ktok, round1};

/// How strong the evidence behind a metric is. Stored in the ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MetricTier {
    /// Computed from the signal it is meant to measure.
    Direct,
    /// A stand-in computed from a related signal.
    Proxy,
    /// The signal is absent.
    NeedsSignal,
}

impl MetricTier {
    /// The word in the ledger and the report.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Proxy => "proxy",
            Self::NeedsSignal => "needs_signal",
        }
    }
}

/// Where the number in a report row came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MetricSource {
    /// Its own signal.
    Measured,
    /// A substitute, because the signal is absent.
    Derived,
    /// Nothing to compute it from.
    Absent,
}

/// The metrics of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[expect(missing_docs, reason = "the names are the metrics")]
#[non_exhaustive]
pub enum MetricKey {
    ChurnPct,
    TokensPerNetLoc,
    TokensPerCleanLoc,
    ContextEfficiency,
    ToolFailRate,
    WastedTokensEst,
    TestPassRate,
    SpecConformance,
    PredictedAcceptance,
    TokensPerQualityFeature,
    DodCompletion,
}

/// One metric value.
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    /// `None` when there is nothing to compute it from.
    pub value: Option<f64>,
    /// The value with its unit, or why there is none.
    pub display: String,
    /// The evidence behind it.
    pub tier: MetricTier,
}

fn metric(value: Option<f64>, display: impl Into<String>, tier: MetricTier) -> Metric {
    Metric {
        value,
        display: display.into(),
        tier,
    }
}

/// A rounded percentage of a `0..=1` share: the value to one decimal, the text whole.
fn percent(share: f64, tier: MetricTier) -> Metric {
    metric(
        Some(round1(100.0 * share)),
        format!("{}%", js_num(js_round(100.0 * share))),
        tier,
    )
}

fn gen_per_line(output: f64, lines: f64, tier: MetricTier) -> Metric {
    let v = round1(output / lines);
    metric(Some(v), format!("{} gen/line", js_num(v)), tier)
}

/// Lines a run added to and removed from one file.
#[derive(Debug, Clone, Default, PartialEq)]
#[expect(missing_docs, reason = "path and line counts")]
pub struct FileChange {
    pub path: String,
    pub add: f64,
    pub del: f64,
    /// The AI-written share of `add`; `None` means all of it.
    pub ai_add: Option<f64>,
    /// The AI-written share of `del`; `None` means all of it.
    pub ai_del: Option<f64>,
}

/// One tool call as it was observed. Every field is optional: transports carry different things.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolRecord {
    /// The real tool name.
    pub name: Option<String>,
    /// The coarse class (read, edit, other).
    pub kind: Option<String>,
    /// One already redacted line: a path, a command, a query.
    pub detail: Option<String>,
    /// `None` when the transport carried no status of this call.
    pub ok: Option<bool>,
    /// How long it took.
    pub duration_ms: Option<f64>,
}

/// One entry of the run's failure list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(missing_docs, reason = "tool name, why, and the command if any")]
pub struct ToolFailure {
    pub tool: String,
    pub reason: String,
    pub cmd: Option<String>,
}

/// Token counts of a run.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[expect(missing_docs, reason = "context, generated and total")]
pub struct Tokens {
    pub ctx: f64,
    pub output: f64,
    pub total: f64,
}

/// How many items there are and how many are met: acceptance criteria or a definition of done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(missing_docs, reason = "counts")]
pub struct Checklist {
    pub total: u32,
    pub met: u32,
}

/// A test report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(missing_docs, reason = "counts")]
pub struct TestCounts {
    pub pass: u32,
    pub fail: u32,
}

/// Everything known about one run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunRecord {
    /// The run.
    pub run_id: String,
    /// The model that did it.
    pub model: String,
    /// Its tokens.
    pub tokens: Tokens,
    /// Its cost.
    pub cost_usd: f64,
    /// Calls made, named or not.
    pub tool_calls: u32,
    /// Failed calls.
    pub tool_failures: Vec<ToolFailure>,
    /// Writes to files already written in this run.
    pub re_edits: Option<u32>,
    /// Changed files.
    pub files: Vec<FileChange>,
    /// The test report, if there is one.
    pub tests: Option<TestCounts>,
    /// Acceptance criteria.
    pub ac: Option<Checklist>,
    /// Lines that survived lint and test.
    pub clean_loc: Option<f64>,
    /// Definition of done.
    pub dod: Option<Checklist>,
    /// The calls, when the transport carried them.
    pub tools: Vec<ToolRecord>,
}

/// Net lines a run kept in one file.
#[derive(Debug, Clone, PartialEq)]
#[expect(missing_docs, reason = "path and line counts")]
pub struct Provenance {
    pub path: String,
    pub ai_add: f64,
    pub ai_del: f64,
    pub net_kept: f64,
}

/// One row of the tool table.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolStat {
    /// Tool name, else kind, else `unknown`; `unattributed` for calls that were only counted.
    pub label: String,
    /// The first kind seen.
    pub kind: Option<String>,
    /// Calls.
    pub calls: u32,
    /// Failed calls.
    pub failures: u32,
    /// Mean duration of the calls that had one.
    pub avg_ms: Option<f64>,
    /// The first detail seen.
    pub detail: Option<String>,
    /// False for the calls that could not be named.
    pub attributed: bool,
}

/// One row of the files table.
#[derive(Debug, Clone, PartialEq)]
#[expect(missing_docs, reason = "path and line counts")]
pub struct FileTouch {
    pub path: String,
    pub add: f64,
    pub del: f64,
    pub net: f64,
}

/// What a report shows beside the stored metrics. The ledger holds none of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Extras {
    /// Definition of done as measured.
    pub dod_completion: Metric,
    /// Substitutes for metrics whose signal is absent.
    pub derived: BTreeMap<MetricKey, Metric>,
    /// Where each metric came from.
    pub sources: BTreeMap<MetricKey, MetricSource>,
    /// The tool table.
    pub tool_stats: Vec<ToolStat>,
    /// The files table.
    pub files_touched: Vec<FileTouch>,
}

/// The scored run.
#[derive(Debug, Clone, PartialEq)]
#[expect(missing_docs, reason = "the names are the metrics")]
pub struct EvalMetrics {
    pub run_id: String,
    pub model: String,
    pub gross_add: f64,
    pub gross_del: f64,
    pub net_loc: f64,
    pub churn_pct: Metric,
    pub tokens_per_net_loc: Metric,
    pub tokens_per_clean_loc: Metric,
    pub context_efficiency: Metric,
    pub tool_fail_rate: Metric,
    pub wasted_tokens_est: Metric,
    pub test_pass_rate: Metric,
    pub spec_conformance: Metric,
    pub predicted_acceptance: Metric,
    pub tokens_per_quality_feature: Metric,
    pub provenance: Vec<Provenance>,
    pub extras: Option<Extras>,
}

impl EvalMetrics {
    /// The measured metric of `key`; only the definition of done can be missing.
    #[must_use]
    pub fn measured(&self, key: MetricKey) -> Option<&Metric> {
        Some(match key {
            MetricKey::ChurnPct => &self.churn_pct,
            MetricKey::TokensPerNetLoc => &self.tokens_per_net_loc,
            MetricKey::TokensPerCleanLoc => &self.tokens_per_clean_loc,
            MetricKey::ContextEfficiency => &self.context_efficiency,
            MetricKey::ToolFailRate => &self.tool_fail_rate,
            MetricKey::WastedTokensEst => &self.wasted_tokens_est,
            MetricKey::TestPassRate => &self.test_pass_rate,
            MetricKey::SpecConformance => &self.spec_conformance,
            MetricKey::PredictedAcceptance => &self.predicted_acceptance,
            MetricKey::TokensPerQualityFeature => &self.tokens_per_quality_feature,
            MetricKey::DodCompletion => return self.extras.as_ref().map(|e| &e.dod_completion),
        })
    }
}

/// A test runner named outright: editing a test file is not running it. ASCII matching, as the TS `/i` without `u`.
static TEST_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\b(bun test|deno test|npm (?:run )?test|yarn test|pnpm test|make test|go test|cargo test|pytest|vitest|jest|mocha|unittest)\b")
        .expect("a fixed pattern")
});

/// Anything that checks the work.
static VERIFY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\b(bun test|deno test|npm (?:run )?test|yarn test|pnpm test|make (?:test|check|lint|typecheck)|go test|cargo (?:test|check|clippy)|pytest|vitest|jest|mocha|unittest|tsc|typecheck|type-check|eslint|biome|ruff|mypy|clippy|bun build|npm run build|lint)\b")
        .expect("a fixed pattern")
});

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn clamp01(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

/// JS `Math.max`, which keeps a NaN.
fn js_max(floor: f64, x: f64) -> f64 {
    if x.is_nan() { x } else { x.max(floor) }
}

fn trimmed(text: Option<&str>) -> Option<&str> {
    text.map(js_trim).filter(|t| !t.is_empty())
}

struct Signals {
    test_runs: u32,
    test_fails: u32,
    verified: bool,
    ended_clean: bool,
}

/// What the calls and the failure list say about checking. The only input of the derived test, spec and done
/// substitutes.
fn signals(run: &RunRecord) -> Signals {
    let tool_text = |t: &ToolRecord| {
        format!(
            "{} {} {}",
            t.name.as_deref().unwrap_or_default(),
            t.kind.as_deref().unwrap_or_default(),
            t.detail.as_deref().unwrap_or_default()
        )
    };
    let fail_text =
        |f: &ToolFailure| format!("{} {}", f.tool, f.cmd.as_deref().unwrap_or_default());
    let test_records: Vec<&ToolRecord> = run
        .tools
        .iter()
        .filter(|t| TEST_RE.is_match(&tool_text(t)))
        .collect();
    let listed_fails = count(
        run.tool_failures
            .iter()
            .filter(|f| TEST_RE.is_match(&fail_text(f)))
            .count(),
    );
    // A failed test command on the list proves that many runs, with or without a record of the call.
    let test_runs = count(test_records.len()).max(listed_fails);
    let test_fails = if test_records.iter().any(|t| t.ok.is_some()) {
        count(test_records.iter().filter(|t| t.ok == Some(false)).count())
    } else {
        test_runs.min(listed_fails)
    };
    let verified = run.tools.iter().any(|t| VERIFY_RE.is_match(&tool_text(t)))
        || run
            .tool_failures
            .iter()
            .any(|f| VERIFY_RE.is_match(&fail_text(f)));
    let ended_clean = run
        .tools
        .iter()
        .rev()
        .find_map(|t| t.ok)
        .unwrap_or(run.tool_failures.is_empty());
    Signals {
        test_runs,
        test_fails,
        verified,
        ended_clean,
    }
}

/// The calls grouped by tool name (else kind, else `unknown`), with an `unattributed` row for calls only counted.
/// Named rows come first, then by calls, then by name.
#[must_use]
pub fn tool_breakdown(run: &RunRecord) -> Vec<ToolStat> {
    struct Group<'a> {
        label: &'a str,
        kind: Option<&'a str>,
        calls: u32,
        failures: u32,
        ms: Vec<f64>,
        detail: Option<&'a str>,
        ok_known: bool,
    }
    // ponytail: linear lookup, a run uses few distinct tools.
    fn group<'g, 'a>(groups: &'g mut Vec<Group<'a>>, label: &'a str) -> &'g mut Group<'a> {
        let at = groups
            .iter()
            .position(|g| g.label == label)
            .unwrap_or_else(|| {
                groups.push(Group {
                    label,
                    kind: None,
                    calls: 0,
                    failures: 0,
                    ms: Vec::new(),
                    detail: None,
                    ok_known: false,
                });
                groups.len() - 1
            });
        &mut groups[at]
    }

    let mut groups = Vec::new();
    for t in &run.tools {
        let label = trimmed(t.name.as_deref())
            .or_else(|| trimmed(t.kind.as_deref()))
            .unwrap_or("unknown");
        let g = group(&mut groups, label);
        g.calls += 1;
        g.kind = g.kind.or_else(|| trimmed(t.kind.as_deref()));
        g.detail = g.detail.or_else(|| trimmed(t.detail.as_deref()));
        if let Some(ok) = t.ok {
            g.ok_known = true;
            g.failures += u32::from(!ok);
        }
        g.ms.extend(t.duration_ms.filter(|ms| ms.is_finite() && *ms >= 0.0));
    }
    let mut listed: Vec<(&str, u32)> = Vec::new();
    for f in &run.tool_failures {
        let tool = trimmed(Some(&f.tool)).unwrap_or("unknown");
        match listed.iter_mut().find(|(t, _)| *t == tool) {
            Some((_, n)) => *n += 1,
            None => listed.push((tool, 1)),
        }
    }
    for (tool, n) in listed {
        if groups.iter().any(|g| g.label == tool) {
            let known = group(&mut groups, tool);
            if !known.ok_known {
                known.failures = known.calls.min(n);
            }
        } else {
            // A failure is a call we know of.
            let fresh = group(&mut groups, tool);
            fresh.calls = n;
            fresh.failures = n;
        }
    }

    let mut stats: Vec<ToolStat> = groups
        .into_iter()
        .map(|g| ToolStat {
            label: g.label.to_owned(),
            kind: g.kind.map(str::to_owned),
            calls: g.calls,
            failures: g.failures.min(g.calls),
            avg_ms: (!g.ms.is_empty())
                .then(|| js_round(g.ms.iter().sum::<f64>() / f64::from(count(g.ms.len())))),
            detail: g.detail.map(str::to_owned),
            attributed: true,
        })
        .collect();
    let named = stats.iter().fold(0, |n: u32, s| n.saturating_add(s.calls));
    if run.tool_calls > named {
        stats.push(ToolStat {
            label: "unattributed".to_owned(),
            kind: None,
            calls: run.tool_calls - named,
            failures: 0,
            avg_ms: None,
            detail: None,
            attributed: false,
        });
    }
    stats.sort_by(|a, b| {
        b.attributed
            .cmp(&a.attributed)
            .then_with(|| b.calls.cmp(&a.calls))
            .then_with(|| cmp_utf16(&a.label, &b.label))
    });
    stats
}

/// The one-line summary, e.g. `read x14, edit x6, bash x3 (1 failed)`.
#[must_use]
pub fn tool_summary_line(stats: &[ToolStat]) -> String {
    if stats.is_empty() {
        return "no tool calls observed".to_owned();
    }
    let parts: Vec<String> = stats
        .iter()
        .map(|s| {
            let failed = if s.failures > 0 {
                format!(" ({} failed)", s.failures)
            } else {
                String::new()
            };
            format!("{} x{}{failed}", ascii(&s.label, 32), s.calls)
        })
        .collect();
    parts.join(", ")
}

/// Path, added, removed and net of every file, in the run's order.
#[must_use]
pub fn files_touched(run: &RunRecord) -> Vec<FileTouch> {
    run.files
        .iter()
        .map(|f| FileTouch {
            path: f.path.clone(),
            add: f.add,
            del: f.del,
            net: f.add - f.del,
        })
        .collect()
}

fn share(list: Option<Checklist>) -> Option<f64> {
    list.filter(|l| l.total > 0)
        .map(|l| f64::from(l.met) / f64::from(l.total))
}

/// The blend behind predicted acceptance.
fn acceptance(spec: f64, pass: f64, churn: f64, fail_rate: f64, done: f64) -> Metric {
    let v = js_round(
        100.0
            * (0.35 * spec
                + 0.25 * pass
                + 0.15 * (1.0 - clamp01(churn))
                + 0.1 * (1.0 - fail_rate)
                + 0.15 * done),
    );
    metric(Some(v), format!("{}/100", js_num(v)), MetricTier::Proxy)
}

/// Scores a run: the measured metrics, then the report's substitutes for the signals nothing supplies.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one formula after the other, as the TypeScript"
)]
pub fn compute(run: &RunRecord) -> EvalMetrics {
    use MetricTier::{Direct, NeedsSignal, Proxy};

    let gross_add = run.files.iter().fold(0.0, |s, f| s + f.add);
    let gross_del = run.files.iter().fold(0.0, |s, f| s + f.del);
    let net_loc = gross_add - gross_del;
    let Tokens { ctx, output, total } = run.tokens;
    let fail_rate = if run.tool_calls > 0 {
        f64::from(count(run.tool_failures.len())) / f64::from(run.tool_calls)
    } else {
        0.0
    };
    let churn = if gross_add > 0.0 {
        gross_del / gross_add
    } else {
        0.0
    };

    let per_line = if net_loc > 0.0 { net_loc } else { gross_add };
    let tokens_per_net_loc = if per_line > 0.0 {
        gen_per_line(output, per_line, Proxy)
    } else {
        metric(None, "n/a", Proxy)
    };
    // Per lint-clean line with that signal, else per surviving net line.
    let clean_base = run
        .clean_loc
        .unwrap_or(if net_loc > 0.0 { net_loc } else { 0.0 });
    let tokens_per_clean_loc = if clean_base > 0.0 {
        let tier = if run.clean_loc.is_some() {
            Direct
        } else {
            NeedsSignal
        };
        gen_per_line(output, clean_base, tier)
    } else {
        metric(None, "n/a", NeedsSignal)
    };
    let context_efficiency = if output > 0.0 {
        let v = round1(ctx / output);
        metric(Some(v), format!("{}x", js_num(v)), Direct)
    } else {
        metric(None, "n/a", Direct)
    };

    let churn_ratio = match run.re_edits {
        Some(n) if !run.files.is_empty() => {
            clamp01(f64::from(n) / f64::from(count(run.files.len())))
        }
        _ => clamp01(churn),
    };
    let wasted = js_round(fail_rate * total + churn_ratio * output);

    let test_share = run.tests.and_then(|t| {
        let all = f64::from(t.pass) + f64::from(t.fail);
        (all > 0.0).then(|| f64::from(t.pass) / all)
    });
    let test_pass_rate = match test_share {
        Some(s) => percent(s, Direct),
        None => metric(None, "no tests", NeedsSignal),
    };
    let spec_share = share(run.ac);
    let spec_conformance = match spec_share {
        Some(s) => percent(s, Proxy),
        None => metric(None, "needs AC", NeedsSignal),
    };
    let measured_done = share(run.dod);
    let predicted_acceptance = match (spec_share, test_share) {
        (Some(spec), Some(pass)) => acceptance(
            spec,
            pass,
            churn_ratio,
            fail_rate,
            measured_done.unwrap_or(pass),
        ),
        _ => metric(None, "needs AC + tests", NeedsSignal),
    };
    let tokens_per_quality_feature = match run.ac {
        Some(ac) if ac.total > 0 && ac.met > 0 => {
            let per = js_round(total / f64::from(ac.met));
            metric(Some(per), format!("{}/feature", ktok(per)), Proxy)
        }
        _ => metric(None, "needs AC", NeedsSignal),
    };

    let provenance: Vec<Provenance> = run
        .files
        .iter()
        .map(|f| {
            let ai_add = f.ai_add.unwrap_or(f.add);
            let ai_del = f.ai_del.unwrap_or(f.del);
            Provenance {
                path: f.path.clone(),
                ai_add,
                ai_del,
                net_kept: js_max(0.0, ai_add - ai_del),
            }
        })
        .collect();

    let dod_completion = match measured_done {
        Some(s) => percent(s, Direct),
        None => metric(None, "no DoD checklist", NeedsSignal),
    };

    // The substitutes: each is a proxy, none is ever stored.
    let sig = signals(run);
    let mut derived = BTreeMap::new();

    if run.clean_loc.is_none() && net_loc > 0.0 {
        // Net lines less the churned share, at least one.
        let surviving = js_max(1.0, js_round(net_loc * (1.0 - clamp01(churn))));
        derived.insert(
            MetricKey::TokensPerCleanLoc,
            gen_per_line(output, surviving, Proxy),
        );
    }
    if test_share.is_none() && sig.test_runs > 0 {
        // Per test invocation, not per assertion, and the text says so.
        let r = (f64::from(sig.test_runs) - f64::from(sig.test_fails)) / f64::from(sig.test_runs);
        let plural = if sig.test_runs == 1 { "" } else { "s" };
        derived.insert(
            MetricKey::TestPassRate,
            metric(
                Some(round1(100.0 * r)),
                format!(
                    "{}% of {} test run{plural}",
                    js_num(js_round(100.0 * r)),
                    sig.test_runs
                ),
                Proxy,
            ),
        );
    }
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let attempted = run.tool_calls > 0 || !run.files.is_empty();
    let spec_proxy = attempted.then(|| {
        clamp01(0.6 * (1.0 - fail_rate) + 0.25 * flag(sig.verified) + 0.15 * flag(sig.ended_clean))
    });
    let done_proxy = attempted.then(|| {
        clamp01(0.4 * flag(sig.verified) + 0.3 * flag(sig.ended_clean) + 0.3 * (1.0 - fail_rate))
    });
    if spec_share.is_none()
        && let Some(s) = spec_proxy
    {
        derived.insert(MetricKey::SpecConformance, percent(s, Proxy));
    }
    if measured_done.is_none()
        && let Some(s) = done_proxy
    {
        derived.insert(MetricKey::DodCompletion, percent(s, Proxy));
    }
    if predicted_acceptance.value.is_none() {
        let spec = spec_share.or(spec_proxy);
        let done = measured_done.or(done_proxy);
        let pass = test_share
            .or_else(|| {
                derived
                    .get(&MetricKey::TestPassRate)
                    .and_then(|m| m.value)
                    .map(|v| v / 100.0)
            })
            .or(done);
        if let (Some(spec), Some(pass), Some(done)) = (spec, pass, done) {
            derived.insert(
                MetricKey::PredictedAcceptance,
                acceptance(spec, pass, churn_ratio, fail_rate, done),
            );
        }
    }
    // The nearest thing to a delivered feature is a file that kept lines.
    let delivered = provenance.iter().filter(|p| p.net_kept > 0.0).count();
    if tokens_per_quality_feature.value.is_none() && delivered > 0 {
        let per = js_round(total / f64::from(count(delivered)));
        derived.insert(
            MetricKey::TokensPerQualityFeature,
            metric(Some(per), format!("{}/file delivered", ktok(per)), Proxy),
        );
    }

    let churn_pct = metric(
        Some(round1(100.0 * churn)),
        format!("{}%", js_num(round1(100.0 * churn))),
        Proxy,
    );
    let tool_fail_rate = percent(fail_rate, Direct);
    let wasted_tokens_est = metric(Some(wasted), format!("~{}", ktok(wasted)), Proxy);

    let own = [
        (MetricKey::ChurnPct, &churn_pct),
        (MetricKey::TokensPerNetLoc, &tokens_per_net_loc),
        (MetricKey::TokensPerCleanLoc, &tokens_per_clean_loc),
        (MetricKey::ContextEfficiency, &context_efficiency),
        (MetricKey::ToolFailRate, &tool_fail_rate),
        (MetricKey::WastedTokensEst, &wasted_tokens_est),
        (MetricKey::TestPassRate, &test_pass_rate),
        (MetricKey::SpecConformance, &spec_conformance),
        (MetricKey::PredictedAcceptance, &predicted_acceptance),
        (
            MetricKey::TokensPerQualityFeature,
            &tokens_per_quality_feature,
        ),
        (MetricKey::DodCompletion, &dod_completion),
    ];
    let sources = own
        .iter()
        .map(|&(key, m)| {
            let source = if m.tier != NeedsSignal && m.value.is_some() {
                MetricSource::Measured
            } else if derived.contains_key(&key) {
                MetricSource::Derived
            } else {
                MetricSource::Absent
            };
            (key, source)
        })
        .collect();

    EvalMetrics {
        run_id: run.run_id.clone(),
        model: run.model.clone(),
        gross_add,
        gross_del,
        net_loc,
        churn_pct,
        tokens_per_net_loc,
        tokens_per_clean_loc,
        context_efficiency,
        tool_fail_rate,
        wasted_tokens_est,
        test_pass_rate,
        spec_conformance,
        predicted_acceptance,
        tokens_per_quality_feature,
        provenance,
        extras: Some(Extras {
            dod_completion,
            derived,
            sources,
            tool_stats: tool_breakdown(run),
            files_touched: files_touched(run),
        }),
    }
}
