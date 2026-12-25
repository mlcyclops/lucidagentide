// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/loop_preflight.ts` (ADR-0057): the Pre-Flight Audit's readiness score, matured
//! goal, Loop Design report, and the prompt and reply of the optional model interview. No I/O.

use crate::js;
use crate::loop_report::md_cell;
use crate::loop_runlog::LoopRunRecord;
use lucid_base::number::to_fixed;
use lucid_policy::json::Value;
use std::collections::HashSet;
use std::fmt;

/// A loop as the user described it. `Debug` leaves out every text field.
#[derive(Clone, Default, PartialEq)]
pub struct PreflightSpec {
    /// The rough objective.
    pub goal: String,
    /// The verification command (exit 0 = done).
    pub command: Option<String>,
    /// Where the loop runs: a branch, a worktree or `workspace`.
    pub scope: Option<String>,
    /// The dollar cap.
    pub budget_usd: Option<f64>,
    /// The iteration cap.
    pub max_iters: Option<f64>,
    /// The checker is a small, cheap model.
    pub checker_is_cheap: bool,
    /// What done looks like.
    pub done_definition: Option<String>,
    /// What the loop should not do.
    pub non_goals: Option<String>,
    /// Off-limits paths.
    pub risks: Option<String>,
    /// Product-owner feedback.
    pub feedback: Option<String>,
    /// Engineer input.
    pub engineer_notes: Option<String>,
}

impl fmt::Debug for PreflightSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreflightSpec")
            .field("budget_usd", &self.budget_usd)
            .field("max_iters", &self.max_iters)
            .field("checker_is_cheap", &self.checker_is_cheap)
            .finish_non_exhaustive()
    }
}

/// The text of an answer that is not blank, trimmed.
fn said(answer: Option<&str>) -> Option<&str> {
    answer.map(js::trim).filter(|s| !s.is_empty())
}

/// An answer the TS would treat as true: present and not empty.
fn set(answer: Option<&str>) -> Option<&str> {
    answer.filter(|s| !s.is_empty())
}

/// The criteria the checker grades against, or `""` when only the goal was given.
pub fn success_criteria(spec: &PreflightSpec) -> String {
    [
        said(spec.done_definition.as_deref()).map(|v| format!("Done when: {v}")),
        said(spec.command.as_deref()).map(|v| format!("Proven by: `{v}` exits 0")),
        said(spec.non_goals.as_deref()).map(|v| format!("Must NOT: {v}")),
        said(spec.risks.as_deref()).map(|v| format!("Off-limits: {v}")),
        said(spec.feedback.as_deref()).map(|v| format!("Honor (product-owner): {v}")),
        said(spec.engineer_notes.as_deref()).map(|v| format!("Honor (engineer): {v}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n")
}

/// A crisp goal distilled from the spec, used when no model matured it.
pub fn matured_goal_from(spec: &PreflightSpec) -> String {
    let end = |v: &str| v.trim_end_matches('.').to_owned();
    let parts = [
        Some(end(js::trim(&spec.goal))),
        said(spec.done_definition.as_deref()).map(|v| format!("Done when: {}", end(v))),
        said(spec.command.as_deref()).map(|v| format!("Verify by running `{v}` (exit 0 = done)")),
        said(spec.non_goals.as_deref()).map(|v| format!("Do NOT: {}", end(v))),
        said(spec.risks.as_deref()).map(|v| format!("Stay clear of: {}", end(v))),
        said(spec.feedback.as_deref()).map(|v| format!("Per product-owner feedback: {}", end(v))),
        said(spec.engineer_notes.as_deref())
            .map(|v| format!("Per engineering guidance: {}", end(v))),
    ];
    format!(
        "{}.",
        parts.into_iter().flatten().collect::<Vec<_>>().join(". ")
    )
}

/// How far a loop can be trusted to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
pub enum ReadinessLevel {
    /// Intent only.
    L0,
    /// Fine to run and watch.
    L1,
    /// Verifiable.
    L2,
    /// Unattended-capable.
    L3,
}

impl ReadinessLevel {
    /// The TS string literal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::L0 => "L0",
            Self::L1 => "L1",
            Self::L2 => "L2",
            Self::L3 => "L3",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Self::L0 => "intent only - sharpen the objective before running",
            Self::L1 => {
                "report-ready - fine to run and watch, but add a verification command to trust 'done'"
            }
            Self::L2 => {
                "assisted - verifiable; add a budget cap + explicit scope before running it unattended"
            }
            Self::L3 => "unattended-capable - verifiable, budgeted, scoped, and cheaply graded",
        }
    }
}

/// One rubric line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadinessCheck {
    /// Stable key.
    pub key: &'static str,
    /// Shown name.
    pub label: &'static str,
    /// Passed.
    pub ok: bool,
    /// Weight in the score.
    pub weight: u32,
    /// How to pass it, when it did not.
    pub nudge: Option<&'static str>,
}

/// The readiness score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadinessReport {
    /// Gated level.
    pub level: ReadinessLevel,
    /// Weighted, 0 to 100.
    pub score: u32,
    /// The rubric.
    pub checks: Vec<ReadinessCheck>,
    /// Level, score and what it means.
    pub summary: String,
}

/// Score a spec against the ship-readiness rubric. The level is gated: a missing verification
/// command cannot be outweighed.
pub fn assess_readiness(spec: &PreflightSpec) -> ReadinessReport {
    let at_least = |text: &str, units: usize| {
        let text = js::trim(text);
        !text.is_empty() && text.encode_utf16().count() >= units
    };
    let answer = |v: &Option<String>, units| v.as_deref().is_some_and(|v| at_least(v, units));
    let goal_ok = at_least(&spec.goal, 12);
    let done_ok = answer(&spec.done_definition, 6);
    let verify_ok = answer(&spec.command, 2);
    let scope_ok = answer(&spec.scope, 1);
    let budget_ok = spec.budget_usd.is_some_and(|b| b > 0.0);
    let checker_ok = spec.checker_is_cheap;
    let denylist_ok = answer(&spec.risks, 3) || answer(&spec.non_goals, 3);

    let check = |key, label, ok: bool, weight, nudge| ReadinessCheck {
        key,
        label,
        ok,
        weight,
        nudge: (!ok).then_some(nudge),
    };
    let checks = vec![
        check(
            "objective",
            "Clear objective (one concrete end-state)",
            goal_ok,
            18,
            "Describe the finished result in one concrete sentence.",
        ),
        check(
            "done",
            "Definition of done",
            done_ok,
            14,
            "Say exactly what 'done' looks like so the checker can judge it.",
        ),
        check(
            "verify",
            "Verification command (exit 0 = done)",
            verify_ok,
            22,
            "Add a shell command that proves done by exit code - without it the checker only judges the agent's self-report (Verifier Theater).",
        ),
        check(
            "scope",
            "Explicit scope (branch / worktree)",
            scope_ok,
            12,
            "Pick the branch or worktree the loop runs in, so it can't wander.",
        ),
        check(
            "budget",
            "Budget cap (kill switch)",
            budget_ok,
            14,
            "Set a $ ceiling so an unattended run can't burn the budget.",
        ),
        check(
            "checker",
            "Cheap, separate checker model",
            checker_ok,
            10,
            "Grade with a small fast model - it's cheaper to run every round.",
        ),
        check(
            "denylist",
            "Non-goals / risky paths noted",
            denylist_ok,
            10,
            "List off-limits areas (auth, payments, secrets, infra) and what the loop must NOT do.",
        ),
    ];
    let score = checks.iter().filter(|c| c.ok).map(|c| c.weight).sum();
    let level = if goal_ok && done_ok && verify_ok && budget_ok && scope_ok && checker_ok {
        ReadinessLevel::L3
    } else if goal_ok && done_ok && verify_ok {
        ReadinessLevel::L2
    } else if goal_ok && done_ok {
        ReadinessLevel::L1
    } else {
        ReadinessLevel::L0
    };
    ReadinessReport {
        level,
        score,
        checks,
        summary: format!("{} ({score}/100) - {}", level.as_str(), level.blurb()),
    }
}

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "all", "any", "make", "fix", "add", "run", "loop", "this", "that",
    "into", "from", "are", "was",
];

/// The words of a goal that carry meaning.
fn significant(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|t| t.len() >= 3 && !STOPWORDS.contains(t))
        .map(str::to_owned)
        .collect()
}

/// Past runs that share words with `goal`, most shared first, then newest (the TS default `limit`
/// is 3).
pub fn relevant_prior_runs<'a>(
    records: &'a [LoopRunRecord],
    goal: &str,
    limit: usize,
) -> Vec<&'a LoopRunRecord> {
    let want = significant(goal);
    if want.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, &LoopRunRecord)> = records
        .iter()
        .map(|r| (significant(&r.goal).intersection(&want).count(), r))
        .filter(|(overlap, _)| *overlap > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.ts.total_cmp(&a.1.ts)));
    scored.into_iter().take(limit).map(|(_, r)| r).collect()
}

fn prior_line(r: &LoopRunRecord) -> String {
    let outcome = match r.outcome.as_str() {
        "met" => "✅ met",
        "stopped" => "⏹️ stopped",
        "cancelled" => "🛑 cancelled",
        "error" => "❗ error",
        other => other,
    };
    let spend = if r.has_spend {
        format!(" · ${}", to_fixed(r.spend_usd, 2))
    } else {
        String::new()
    };
    format!(
        "{outcome} in {} iter{spend} - {}",
        js::number_to_string(r.iterations),
        js::head(&r.outcome_reason, 90)
    )
}

/// The history digest for the model interview, `""` without runs.
pub fn summarize_prior_runs(runs: &[&LoopRunRecord]) -> String {
    if runs.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = runs
        .iter()
        .map(|r| format!("- \"{}\": {}", js::head(&r.goal, 60), prior_line(r)))
        .collect();
    format!("Prior runs of similar loops:\n{}", lines.join("\n"))
}

/// Text safe inside a table cell, trimmed.
fn cell(s: &str) -> String {
    js::trim(&md_cell(s)).to_owned()
}

/// The `## Prior runs` section of the report.
pub fn render_prior_runs(total_runs: usize, relevant: &[&LoopRunRecord]) -> String {
    let mut out = vec!["## Prior runs".to_owned(), String::new()];
    if total_runs == 0 {
        out.push("_No prior loop runs on record - this is a first run._".to_owned());
        out.push(String::new());
        return out.join("\n");
    }
    out.push(format!(
        "{total_runs} prior loop run{} on record (full After-Action Reports in `.omp/loops/`).",
        if total_runs == 1 { "" } else { "s" }
    ));
    out.push(String::new());
    if relevant.is_empty() {
        out.push(
            "_None match this goal closely - review the reports if this overlaps past work._"
                .to_owned(),
        );
    } else {
        out.push("Most relevant to this goal:".to_owned());
        out.push(String::new());
        out.push("| Goal | Outcome |".to_owned());
        out.push("|---|---|".to_owned());
        out.extend(relevant.iter().map(|r| {
            format!(
                "| {} | {} |",
                js::head(&cell(&r.goal), 50),
                cell(&prior_line(r))
            )
        }));
    }
    out.push(String::new());
    out.join("\n")
}

/// The history a Loop Design carries forward.
#[derive(Clone, Copy, Debug)]
pub struct PriorHistory<'a> {
    /// All past runs.
    pub total: usize,
    /// The related ones.
    pub relevant: &'a [&'a LoopRunRecord],
}

/// The Loop Design report, the same template every time.
pub fn render_loop_design(
    spec: &PreflightSpec,
    report: &ReadinessReport,
    matured_goal: &str,
    history: Option<PriorHistory<'_>>,
) -> String {
    let goal = cell(&spec.goal);
    let title = match js::head(&goal, 80) {
        "" => "(untitled loop)",
        title => title,
    };
    let mut out = vec![
        format!("# Loop Design - {title}"),
        String::new(),
        format!("**Readiness: {}**", report.summary),
        String::new(),
        "## Matured goal".to_owned(),
        String::new(),
        format!("> {}", matured_goal.replace('\n', "\n> ")),
        String::new(),
    ];
    if let Some(history) = history {
        out.push(render_prior_runs(history.total, history.relevant));
    }
    let or = |answer: &Option<String>, fallback: &str| {
        let text = cell(answer.as_deref().unwrap_or_default());
        if text.is_empty() {
            fallback.to_owned()
        } else {
            text
        }
    };
    let rows = [
        (
            "Objective",
            if goal.is_empty() {
                "-".to_owned()
            } else {
                goal.clone()
            },
        ),
        ("Definition of done", or(&spec.done_definition, "_unset_")),
        (
            "Verification",
            set(spec.command.as_deref()).map_or_else(
                || "_none - checker judges self-report_".to_owned(),
                |c| format!("`{}`", cell(c)),
            ),
        ),
        ("Scope", or(&spec.scope, "workspace")),
        (
            "Budget cap",
            spec.budget_usd
                .filter(|&b| b > 0.0)
                .map_or_else(|| "_none_".to_owned(), |b| format!("${}", to_fixed(b, 2))),
        ),
        (
            "Max iterations",
            spec.max_iters
                .map_or_else(|| "-".to_owned(), js::number_to_string),
        ),
        (
            "Checker",
            if spec.checker_is_cheap {
                "cheap/separate ✓"
            } else {
                "_review - flagship is wasteful_"
            }
            .to_owned(),
        ),
        ("Non-goals", or(&spec.non_goals, "_unset_")),
        ("Risky / off-limits", or(&spec.risks, "_unset_")),
        ("User / PO feedback", or(&spec.feedback, "_none provided_")),
        (
            "Engineer notes",
            or(&spec.engineer_notes, "_none provided_"),
        ),
    ];
    out.extend(["## Design", "", "| | |", "|---|---|"].map(str::to_owned));
    out.extend(rows.map(|(name, value)| format!("| {name} | {value} |")));
    out.extend(["", "## Readiness checklist", ""].map(str::to_owned));
    out.extend(
        report
            .checks
            .iter()
            .map(|c| match c.nudge.filter(|_| !c.ok) {
                None => format!("- [x] {}", c.label),
                Some(nudge) => format!("- [ ] {} - _{nudge}_", c.label),
            }),
    );
    out.extend(["", "## Before you run", ""].map(str::to_owned));
    let gaps: Vec<String> = report
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| format!("- **{}** - {}", c.label, c.nudge.unwrap_or_default()))
        .collect();
    if gaps.is_empty() {
        out.push("_Nothing outstanding - this loop is unattended-capable._".to_owned());
    } else {
        out.extend(gaps);
    }
    out.push(String::new());
    out.join("\n")
}

/// The interviewer's system prompt: harden a loose goal and answer in strict JSON.
pub fn preflight_system_prompt() -> &'static str {
    concat!(
        "You are a LOOP-DESIGN interviewer. Turn a loose automation goal into a crisp, verifiable, safely-scoped ",
        "loop the agent can run to a stop condition. Be concrete and conservative. Prefer a shell command that ",
        "exits 0 as the proof of 'done'. Do not invent facts about the repo. Output ONLY strict JSON on one line: ",
        r#"{"maturedGoal": "<one concrete sentence>", "definitionOfDone": "<observable end-state>", "suggestedCommand": "<shell verify cmd or empty>", "nonGoals": "<what it must NOT do>", "risks": "<off-limits paths>"}"#,
    )
}

/// The interview turn: the draft, the answers given and the digest of prior runs.
pub fn preflight_user_prompt(spec: &PreflightSpec, prior_runs_digest: &str) -> String {
    let answers = [
        ("Definition of done (user)", &spec.done_definition),
        ("Verification command (user)", &spec.command),
        ("Scope", &spec.scope),
        ("Non-goals (user)", &spec.non_goals),
        ("Risky areas (user)", &spec.risks),
        ("User / product-owner feedback to honor", &spec.feedback),
        ("Engineer guidance to honor", &spec.engineer_notes),
    ];
    let mut out = vec![format!("Goal draft: {}", spec.goal)];
    out.extend(
        answers
            .into_iter()
            .filter_map(|(label, answer)| Some(format!("{label}: {}", set(answer.as_deref())?))),
    );
    if !prior_runs_digest.is_empty() {
        out.push(format!(
            "\n{prior_runs_digest}\n(Account for these - don't repeat what already failed.)"
        ));
    }
    out.push("Harden this into a verifiable loop and return the JSON.".to_owned());
    out.join("\n")
}

/// What the interviewer filled in. `Debug` leaves out the text.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MaturedFields {
    /// One concrete sentence.
    pub matured_goal: Option<String>,
    /// The observable end state.
    pub definition_of_done: Option<String>,
    /// A verification command.
    pub suggested_command: Option<String>,
    /// What the loop must not do.
    pub non_goals: Option<String>,
    /// Off-limits paths.
    pub risks: Option<String>,
}

impl fmt::Debug for MaturedFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MaturedFields").finish_non_exhaustive()
    }
}

/// The fields of the first `{` to the last `}` of a model reply; all `None` when that is not JSON.
/// Each is trimmed and cut to 600 UTF-16 units.
///
/// A suggested command is model output: run it only through the exec gate.
pub fn parse_preflight_json(out: &str) -> MaturedFields {
    let object = out
        .find('{')
        .zip(out.rfind('}'))
        .and_then(|(start, end)| out.get(start..=end))
        .and_then(|json| Value::parse(json).ok());
    let Some(object) = object else {
        return MaturedFields::default();
    };
    let text = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .map(|v| js::head(js::trim(v), 600).to_owned())
    };
    MaturedFields {
        matured_goal: text("maturedGoal"),
        definition_of_done: text("definitionOfDone"),
        suggested_command: text("suggestedCommand"),
        non_goals: text("nonGoals"),
        risks: text("risks"),
    }
}

/// The spec with the model's answers in the gaps; what the user wrote wins.
pub fn merge_matured(spec: &PreflightSpec, matured: &MaturedFields) -> PreflightSpec {
    let or = |user: &Option<String>, model: &Option<String>| {
        set(user.as_deref()).map_or_else(|| model.clone(), |v| Some(v.to_owned()))
    };
    PreflightSpec {
        done_definition: or(&spec.done_definition, &matured.definition_of_done),
        command: or(&spec.command, &matured.suggested_command).filter(|c| !c.is_empty()),
        non_goals: or(&spec.non_goals, &matured.non_goals),
        risks: or(&spec.risks, &matured.risks),
        ..spec.clone()
    }
}
